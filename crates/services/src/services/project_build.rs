//! One-click packaging: run a project's build command on request, record the
//! commit it built, how it ended, the tail of its output and the products it
//! left, and report the result in the chat it was started from.
//!
//! Builds only ever start from an explicit request; nothing triggers one.

use std::{
    collections::VecDeque,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

use command_group::{AsyncCommandGroup, AsyncGroupChild};
use dashmap::{DashMap, mapref::entry::Entry};
use db::models::{
    chat_message::ChatSenderType,
    chat_session::ChatSession,
    project::Project,
    project_build::{
        NewProjectBuild, ProjectBuild, ProjectBuildArtifact, ProjectBuildSettings,
        ProjectBuildStatus,
    },
};
use serde_json::json;
use sqlx::SqlitePool;
use thiserror::Error;
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::services::{chat, chat_runner::ChatRunner};

/// Builds kept per project; older ones are dropped as new ones finish.
const BUILDS_KEPT: i64 = 20;
/// Lines of output kept for the record.
const LOG_TAIL_LINES: usize = 200;
/// Characters kept from one output line.
const LOG_LINE_CHARS: usize = 2_000;
/// A build still running after this long is stopped.
const BUILD_TIME_LIMIT: Duration = Duration::from_secs(2 * 60 * 60);
/// Products listed per artifact path.
const MAX_ARTIFACTS_PER_PATH: usize = 20;
/// Files counted when sizing one product (an app bundle is a directory).
const MAX_FILES_SIZED: usize = 200_000;

#[derive(Debug, Error)]
pub enum ProjectBuildError {
    #[error("no build command is set for this project")]
    NotConfigured,
    #[error("the project has no workspace to build in")]
    NoWorkspace,
    #[error("a build is already running for this project")]
    AlreadyRunning,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

struct ActiveBuild {
    build_id: Uuid,
    cancel: CancellationToken,
}

/// Builds running in this process, by project. One per project at a time.
static ACTIVE: LazyLock<DashMap<Uuid, ActiveBuild>> = LazyLock::new(DashMap::new);

/// Check a build command and artifact paths before saving them.
pub fn validate_settings(command: &str, artifact_paths: &[String]) -> Result<(), String> {
    if command.trim().is_empty() {
        return Err("Build command cannot be empty".to_string());
    }
    for path in artifact_paths {
        if relative_artifact_path(path).is_none() {
            return Err(format!(
                "Artifact path must be relative to the workspace and stay inside it: {path}"
            ));
        }
    }
    Ok(())
}

fn relative_artifact_path(path: &str) -> Option<PathBuf> {
    let path = Path::new(path.trim());
    if path.as_os_str().is_empty() {
        return None;
    }
    path.components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
        .then(|| path.to_path_buf())
}

/// Builds recorded as running that no longer run here (OneBrain stopped
/// while they ran) are marked interrupted.
pub async fn reconcile_interrupted(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    for build in ProjectBuild::list_running(pool).await? {
        let active = ACTIVE
            .get(&build.project_id)
            .is_some_and(|active| active.build_id == build.id);
        if !active {
            ProjectBuild::finish(
                pool,
                build.id,
                ProjectBuildStatus::Interrupted,
                None,
                &build.log_tail,
                &[],
            )
            .await?;
        }
    }
    Ok(())
}

pub async fn list(pool: &SqlitePool, project_id: Uuid) -> Result<Vec<ProjectBuild>, sqlx::Error> {
    reconcile_interrupted(pool).await?;
    ProjectBuild::list_recent(pool, project_id, BUILDS_KEPT).await
}

/// Ask a running build to stop. Returns whether it was running.
pub fn cancel(project_id: Uuid, build_id: Uuid) -> bool {
    ACTIVE
        .get(&project_id)
        .filter(|active| active.build_id == build_id)
        .map(|active| active.cancel.cancel())
        .is_some()
}

/// The build command a workspace needs no setting for, and where it leaves
/// its products. Only a Tauri app for now: its command follows from the
/// project's own files, with the package manager it names, run through
/// Corepack since a terminal often has no `pnpm` or `yarn` of its own. A
/// project whose dependencies are not installed gets no command.
pub fn detect_build(workspace: &Path) -> Option<(String, Vec<String>)> {
    let tauri = workspace.join("src-tauri");
    if !tauri.join("tauri.conf.json").is_file() && !tauri.join("Tauri.toml").is_file() {
        return None;
    }
    let package: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(workspace.join("package.json")).ok()?)
            .ok()?;
    let manager = package
        .get("packageManager")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    // Only the CLI the project installed: `npx tauri` would fetch whatever
    // package the registry has under that name, not `@tauri-apps/cli`.
    if !workspace.join("node_modules/.bin/tauri").exists() {
        return None;
    }
    let manager = ["pnpm", "yarn"]
        .into_iter()
        .find(|name| manager.starts_with(&format!("{name}@")));
    let (bundles, products) = if cfg!(target_os = "macos") {
        (" --bundles app", "src-tauri/target/release/bundle/macos")
    } else {
        ("", "src-tauri/target/release/bundle")
    };
    let command = match manager {
        // Tauri's `beforeBuildCommand` calls the manager by name, so where
        // the terminal has none, Corepack's own shim for it goes first on
        // PATH, from a folder of the user's. A manager already on PATH is
        // used as it is, which also serves a Node without Corepack. In
        // `sh`, so a fish or tcsh login shell reads it the same way.
        Some(name) if cfg!(unix) => format!(
            "sh -c 'command -v {name} >/dev/null 2>&1 || {{ \
             D=\"$HOME/.cache/onebrain/corepack\" && mkdir -p \"$D\" && \
             corepack enable {name} --install-directory \"$D\" && export PATH=\"$D:$PATH\"; }} && \
             exec {name} tauri build{bundles}'"
        ),
        Some(name) => format!("corepack {name} tauri build{bundles}"),
        None => format!("npx --no tauri build{bundles}"),
    };
    Some((command, vec![products.to_string()]))
}

/// The project's saved build settings, or, when none are saved, the ones
/// `detect_build` finds in `workspace`, marked `detected`.
pub async fn settings_for(
    pool: &SqlitePool,
    project_id: Uuid,
    workspace: Option<&str>,
) -> Result<Option<ProjectBuildSettings>, sqlx::Error> {
    let saved = ProjectBuildSettings::find(pool, project_id)
        .await?
        .filter(|settings| !settings.command.trim().is_empty());
    if saved.is_some() {
        return Ok(saved);
    }
    Ok(workspace
        .and_then(|workspace| detect_build(Path::new(workspace)))
        .map(|(command, artifact_paths)| ProjectBuildSettings {
            project_id,
            command,
            artifact_paths: sqlx::types::Json(artifact_paths),
            updated_at: String::new(),
            detected: true,
        }))
}

/// Where a build started from `session_id` runs: the chat, when it belongs
/// to the project, and the workspace it names, else the project's. The
/// panel shows the command for the same place a build would run in.
pub async fn build_target(
    pool: &SqlitePool,
    project_id: Uuid,
    session_id: Option<Uuid>,
) -> Result<(Option<ChatSession>, Option<String>), sqlx::Error> {
    let project = Project::find_by_id(pool, project_id)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    let session = match session_id {
        Some(id) => ChatSession::find_by_id(pool, id)
            .await?
            .filter(|session| session.project_id == Some(project_id)),
        None => None,
    };
    let workspace = session
        .as_ref()
        .and_then(|session| session.default_workspace_path.clone())
        .or(project.default_workspace_path)
        .filter(|path| !path.trim().is_empty() && Path::new(path).is_dir());
    Ok((session, workspace))
}

/// Start the project's build command. The chat it was started from, when it
/// belongs to the project, gets the result and supplies the workspace.
pub async fn start(
    pool: &SqlitePool,
    runner: ChatRunner,
    project_id: Uuid,
    session_id: Option<Uuid>,
) -> Result<ProjectBuild, ProjectBuildError> {
    let (session, workspace) = build_target(pool, project_id, session_id).await?;
    let workspace = workspace.ok_or(ProjectBuildError::NoWorkspace)?;
    let settings = settings_for(pool, project_id, Some(&workspace))
        .await?
        .ok_or(ProjectBuildError::NotConfigured)?;

    let cancel = CancellationToken::new();
    // Claim the project, under the id the record will have, before anything
    // slow: two clicks start one build, and a reconcile running meanwhile
    // sees the record as active rather than interrupted.
    let build_id = Uuid::new_v4();
    match ACTIVE.entry(project_id) {
        Entry::Occupied(_) => return Err(ProjectBuildError::AlreadyRunning),
        Entry::Vacant(slot) => {
            slot.insert(ActiveBuild {
                build_id,
                cancel: cancel.clone(),
            });
        }
    }

    let (commit_sha, dirty) = git_state(Path::new(&workspace)).await;
    let build = match ProjectBuild::create_running(
        pool,
        NewProjectBuild {
            id: build_id,
            project_id,
            session_id: session.as_ref().map(|session| session.id),
            command: settings.command.trim(),
            workspace_path: &workspace,
            commit_sha: commit_sha.as_deref(),
            dirty,
        },
    )
    .await
    {
        Ok(build) => build,
        Err(err) => {
            ACTIVE.remove_if(&project_id, |_, active| active.build_id == build_id);
            return Err(err.into());
        }
    };

    let pool = pool.clone();
    let started = build.clone();
    let artifact_paths = settings.artifact_paths.0.clone();
    tokio::spawn(async move {
        let outcome = run(&started, cancel).await;
        let artifacts = if outcome.status == ProjectBuildStatus::Succeeded {
            collect_artifacts(&started.workspace_path, &artifact_paths, outcome.started_at).await
        } else {
            Vec::new()
        };
        let finished = ProjectBuild::finish(
            &pool,
            started.id,
            outcome.status,
            outcome.exit_code,
            &outcome.log_tail,
            &artifacts,
        )
        .await;
        ACTIVE.remove_if(&started.project_id, |_, active| {
            active.build_id == started.id
        });
        if let Err(err) = ProjectBuild::prune(&pool, started.project_id, BUILDS_KEPT).await {
            tracing::warn!(build_id = %started.id, "failed to drop old builds: {err}");
        }
        match finished {
            Ok(Some(build)) => report(&pool, &runner, &build, outcome.elapsed).await,
            Ok(None) => {}
            Err(err) => tracing::error!(build_id = %started.id, "failed to record build: {err}"),
        }
    });
    Ok(build)
}

struct RunOutcome {
    status: ProjectBuildStatus,
    exit_code: Option<i32>,
    log_tail: String,
    started_at: SystemTime,
    elapsed: Duration,
}

async fn run(build: &ProjectBuild, cancel: CancellationToken) -> RunOutcome {
    let started_at = SystemTime::now();
    let clock = Instant::now();
    let tail = Arc::new(Mutex::new(VecDeque::with_capacity(LOG_TAIL_LINES)));
    let outcome = |status, exit_code, tail: &Arc<Mutex<VecDeque<String>>>| RunOutcome {
        status,
        exit_code,
        log_tail: tail
            .lock()
            .map(|lines| lines.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default(),
        started_at,
        elapsed: clock.elapsed(),
    };

    let path = utils::shell::user_path().await;
    let mut child = match build_command(&build.command, &build.workspace_path, &path).group_spawn()
    {
        Ok(child) => child,
        Err(err) => {
            push_line(&tail, format!("Could not start the build: {err}"));
            return outcome(ProjectBuildStatus::Failed, None, &tail);
        }
    };
    let readers = [
        child
            .inner()
            .stdout
            .take()
            .map(|out| tokio::spawn(read_lines(out, tail.clone()))),
        child
            .inner()
            .stderr
            .take()
            .map(|err| tokio::spawn(read_lines(err, tail.clone()))),
    ];

    let result = tokio::select! {
        status = child.wait() => Some(status),
        _ = cancel.cancelled() => None,
        _ = tokio::time::sleep(BUILD_TIME_LIMIT) => {
            push_line(&tail, "Stopped: the build ran past its time limit.".to_string());
            stop(&mut child).await;
            for reader in readers.into_iter().flatten() {
                let _ = reader.await;
            }
            return outcome(ProjectBuildStatus::Failed, None, &tail);
        }
    };
    let Some(status) = result else {
        stop(&mut child).await;
        for reader in readers.into_iter().flatten() {
            let _ = reader.await;
        }
        return outcome(ProjectBuildStatus::Cancelled, None, &tail);
    };
    for reader in readers.into_iter().flatten() {
        let _ = reader.await;
    }
    match status {
        Ok(status) if status.success() => {
            outcome(ProjectBuildStatus::Succeeded, status.code(), &tail)
        }
        Ok(status) => outcome(ProjectBuildStatus::Failed, status.code(), &tail),
        Err(err) => {
            push_line(&tail, format!("Could not wait for the build: {err}"));
            outcome(ProjectBuildStatus::Failed, None, &tail)
        }
    }
}

async fn stop(child: &mut AsyncGroupChild) {
    let _ = utils::process::kill_process_group(child).await;
}

/// The build command run by the user's shell with the PATH their terminal
/// would have. Not a login shell: macOS's `path_helper` would reorder that
/// PATH, and `~/.zshrc`, where version managers usually live, is not read
/// by one anyway.
fn build_command(command: &str, workspace: &str, path: &std::ffi::OsStr) -> Command {
    let mut cmd = if cfg!(windows) {
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(command);
        cmd
    } else {
        let shell = utils::shell::UnixShell::current_shell();
        let mut cmd = Command::new(shell.path());
        cmd.arg("-c").arg(command);
        cmd
    };
    if !path.is_empty() {
        cmd.env("PATH", path);
    }
    cmd.current_dir(workspace)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

async fn read_lines(stream: impl AsyncRead + Unpin, tail: Arc<Mutex<VecDeque<String>>>) {
    let mut lines = BufReader::new(stream).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        push_line(&tail, line);
    }
}

fn push_line(tail: &Mutex<VecDeque<String>>, line: String) {
    let line: String = line.chars().take(LOG_LINE_CHARS).collect();
    if let Ok(mut lines) = tail.lock() {
        if lines.len() == LOG_TAIL_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }
}

/// The commit at HEAD and whether the workspace had uncommitted changes.
async fn git_state(workspace: &Path) -> (Option<String>, bool) {
    let git = |args: &'static [&'static str]| {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .current_dir(workspace)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        cmd
    };
    let head = git(&["rev-parse", "HEAD"])
        .output()
        .await
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|sha| !sha.is_empty());
    let dirty = git(&["status", "--porcelain"])
        .output()
        .await
        .ok()
        .filter(|out| out.status.success())
        .is_some_and(|out| !out.stdout.is_empty());
    (head, dirty)
}

/// Products under the artifact paths that the build wrote: a path that is a
/// file counts when it changed during the build; a directory lists the
/// entries in it that changed.
async fn collect_artifacts(
    workspace: &str,
    artifact_paths: &[String],
    since: SystemTime,
) -> Vec<ProjectBuildArtifact> {
    let workspace = PathBuf::from(workspace);
    let artifact_paths = artifact_paths.to_vec();
    tokio::task::spawn_blocking(move || {
        let mut artifacts = Vec::new();
        for configured in &artifact_paths {
            let Some(relative) = relative_artifact_path(configured) else {
                continue;
            };
            let full = workspace.join(&relative);
            // A symlink must not lead the listing outside the workspace.
            let inside = match (full.canonicalize(), workspace.canonicalize()) {
                (Ok(target), Ok(root)) => target.starts_with(root),
                _ => false,
            };
            if !inside {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&full) else {
                continue;
            };
            let candidates: Vec<(PathBuf, PathBuf)> = if meta.is_dir() {
                std::fs::read_dir(&full)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| (entry.path(), relative.join(entry.file_name())))
                    .collect()
            } else {
                vec![(full, relative)]
            };
            let mut found = candidates
                .into_iter()
                .filter_map(|(path, relative)| {
                    let walked = walk(&path);
                    changed_since(walked.newest, since).then(|| ProjectBuildArtifact {
                        path: relative.to_string_lossy().into_owned(),
                        size_bytes: walked.size_bytes,
                    })
                })
                .collect::<Vec<_>>();
            found.sort_by(|a, b| a.path.cmp(&b.path));
            found.truncate(MAX_ARTIFACTS_PER_PATH);
            artifacts.extend(found);
        }
        artifacts
    })
    .await
    .unwrap_or_default()
}

fn changed_since(newest: Option<SystemTime>, since: SystemTime) -> bool {
    // Allow for file systems that round modification times.
    let since = since.checked_sub(Duration::from_secs(2)).unwrap_or(since);
    newest.is_some_and(|modified| modified >= since)
}

struct Walked {
    size_bytes: u64,
    /// The latest change to the path or anything under it: an app bundle
    /// rebuilt in place keeps its own time while its files change.
    newest: Option<SystemTime>,
}

fn walk(path: &Path) -> Walked {
    let mut walked = Walked {
        size_bytes: 0,
        newest: None,
    };
    let mut counted = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&next) else {
            continue;
        };
        if let Ok(modified) = meta.modified() {
            walked.newest = Some(
                walked
                    .newest
                    .map_or(modified, |newest| newest.max(modified)),
            );
        }
        if meta.is_dir() {
            pending.extend(
                std::fs::read_dir(&next)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path()),
            );
        } else {
            walked.size_bytes += meta.len();
            counted += 1;
            if counted >= MAX_FILES_SIZED {
                break;
            }
        }
    }
    walked
}

/// Post the result in the chat the build was started from.
async fn report(pool: &SqlitePool, runner: &ChatRunner, build: &ProjectBuild, elapsed: Duration) {
    let Some(session_id) = build.session_id else {
        return;
    };
    let (key, content) = report_text(build, elapsed);
    let commit = build
        .commit_sha
        .as_deref()
        .map(|sha| sha.chars().take(7).collect::<String>())
        .unwrap_or_else(|| "-".to_string());
    let meta = json!({
        "i18n": {
            "key": key,
            "params": {
                "commit": commit,
                "dirty": if build.dirty { "*" } else { "" },
                "duration": format_duration(elapsed),
                "artifacts": artifact_lines(&build.artifacts.0),
                "exitCode": build.exit_code.map(|code| code.to_string()).unwrap_or_else(|| "-".to_string()),
            }
        },
        "project_build": {
            "build_id": build.id,
            "status": build.status,
        }
    });
    match chat::create_message(
        pool,
        session_id,
        ChatSenderType::System,
        None,
        content,
        Some(meta),
    )
    .await
    {
        Ok(message) => runner.emit_message_new(session_id, message),
        Err(err) => tracing::warn!(build_id = %build.id, "failed to post build result: {err}"),
    }
}

fn report_text(build: &ProjectBuild, elapsed: Duration) -> (&'static str, String) {
    let commit = build
        .commit_sha
        .as_deref()
        .map(|sha| sha.chars().take(7).collect::<String>())
        .unwrap_or_else(|| "-".to_string());
    let dirty = if build.dirty { "*" } else { "" };
    let duration = format_duration(elapsed);
    match build.status {
        ProjectBuildStatus::Succeeded => (
            "build.succeeded",
            format!(
                "Package built from {commit}{dirty} in {duration}.\n{}",
                artifact_lines(&build.artifacts.0)
            ),
        ),
        ProjectBuildStatus::Cancelled => (
            "build.cancelled",
            format!("Package build from {commit}{dirty} was stopped after {duration}."),
        ),
        _ => (
            "build.failed",
            format!(
                "Package build from {commit}{dirty} failed after {duration} (exit code {}).",
                build
                    .exit_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "-".to_string())
            ),
        ),
    }
}

fn artifact_lines(artifacts: &[ProjectBuildArtifact]) -> String {
    if artifacts.is_empty() {
        return "-".to_string();
    }
    artifacts
        .iter()
        .map(|artifact| {
            format!(
                "- `{}` ({})",
                artifact.path,
                format_size(artifact.size_bytes)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds >= 60 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

fn format_size(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tauri_app_is_built_with_the_package_manager_it_names() {
        let root = tempfile::TempDir::new().unwrap();
        assert!(detect_build(root.path()).is_none());

        std::fs::create_dir_all(root.path().join("src-tauri")).unwrap();
        std::fs::write(root.path().join("src-tauri/tauri.conf.json"), "{}").unwrap();
        std::fs::write(
            root.path().join("package.json"),
            r#"{"packageManager": "pnpm@10.13.1"}"#,
        )
        .unwrap();
        // Dependencies not installed: nothing that could fetch a CLI runs.
        assert!(detect_build(root.path()).is_none());
        std::fs::create_dir_all(root.path().join("node_modules/.bin")).unwrap();
        std::fs::write(root.path().join("node_modules/.bin/tauri"), "").unwrap();
        let (command, products) = detect_build(root.path()).unwrap();
        // `pnpm` itself must be on PATH: Tauri's own hooks call it by name.
        if cfg!(unix) {
            assert!(command.starts_with("sh -c 'command -v pnpm "));
            assert!(command.contains("corepack enable pnpm --install-directory"));
            assert!(command.contains("exec pnpm tauri build"));
        } else {
            assert!(command.starts_with("corepack pnpm tauri build"));
        }
        if cfg!(target_os = "macos") {
            assert!(command.contains("pnpm tauri build --bundles app"));
            assert_eq!(products, ["src-tauri/target/release/bundle/macos"]);
        }
        assert!(validate_settings(&command, &products).is_ok());

        std::fs::write(root.path().join("package.json"), "{}").unwrap();
        assert!(
            detect_build(root.path())
                .unwrap()
                .0
                .starts_with("npx --no tauri build")
        );
    }

    /// The detected command, run by any login shell, uses a `pnpm` already
    /// on PATH and needs no Corepack for it.
    #[cfg(unix)]
    #[test]
    fn a_manager_already_on_path_is_used_as_it_is() {
        use std::os::unix::fs::PermissionsExt;

        let root = tauri_workspace("pnpm@10.13.1");
        let bin = tempfile::tempdir().unwrap();
        let log = bin.path().join("args");
        let pnpm = bin.path().join("pnpm");
        std::fs::write(
            &pnpm,
            format!("#!/bin/sh\necho \"$@\" > '{}'\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&pnpm, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (command, _) = detect_build(root.path()).unwrap();

        // No corepack on this PATH: only the fake pnpm and the system. The
        // login shell runs it, whichever that is.
        let shells: Vec<&str> = [
            "/bin/sh",
            "/bin/zsh",
            "/bin/bash",
            "/bin/tcsh",
            "/opt/homebrew/bin/fish",
            "/usr/bin/fish",
        ]
        .into_iter()
        .filter(|shell| Path::new(shell).exists())
        .collect();
        assert!(!shells.is_empty());
        for shell in shells {
            let _ = std::fs::remove_file(&log);
            let status = std::process::Command::new(shell)
                .arg("-c")
                .arg(&command)
                .env_clear()
                .env("PATH", format!("{}:/usr/bin:/bin", bin.path().display()))
                .env("HOME", root.path())
                .status()
                .unwrap();
            assert!(status.success(), "{shell}");
            let args = std::fs::read_to_string(&log).unwrap();
            assert!(args.starts_with("tauri build"), "{shell}: {args}");
        }
        assert!(!root.path().join(".cache/onebrain/corepack").exists());
    }

    #[test]
    fn artifact_paths_must_stay_inside_the_workspace() {
        assert!(validate_settings("make", &["out/app".to_string(), "./dist".to_string()]).is_ok());
        assert!(validate_settings("  ", &[]).is_err());
        assert!(validate_settings("make", &["/tmp/out".to_string()]).is_err());
        assert!(validate_settings("make", &["../out".to_string()]).is_err());
        assert!(validate_settings("make", &["out/../../x".to_string()]).is_err());
        assert!(validate_settings("make", &["".to_string()]).is_err());
    }

    #[test]
    fn the_log_keeps_only_the_last_lines() {
        let tail = Mutex::new(VecDeque::new());
        for n in 0..(LOG_TAIL_LINES + 5) {
            push_line(&tail, format!("line {n}"));
        }
        let lines = tail.lock().unwrap();
        assert_eq!(lines.len(), LOG_TAIL_LINES);
        assert_eq!(lines.front().unwrap(), "line 5");
    }

    #[test]
    fn durations_and_sizes_read_naturally() {
        assert_eq!(format_duration(Duration::from_secs(42)), "42s");
        assert_eq!(format_duration(Duration::from_secs(192)), "3m12s");
        assert_eq!(format_size(2048), "2.0 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[tokio::test]
    async fn only_products_written_during_the_build_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle");
        std::fs::create_dir_all(bundle.join("Old.app")).unwrap();
        std::fs::write(bundle.join("Old.app/binary"), b"old").unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        let old_file = std::fs::File::options()
            .write(true)
            .open(bundle.join("Old.app/binary"))
            .unwrap();
        old_file.set_modified(old).unwrap();
        std::fs::File::open(bundle.join("Old.app"))
            .unwrap()
            .set_modified(old)
            .unwrap();

        // Rebuilt in place: the bundle keeps its old time, a file inside changes.
        std::fs::create_dir_all(bundle.join("Same.app/Contents")).unwrap();
        std::fs::write(bundle.join("Same.app/Contents/binary"), b"v1").unwrap();
        for path in ["Same.app/Contents/binary", "Same.app/Contents", "Same.app"] {
            std::fs::File::open(bundle.join(path))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }

        let since = SystemTime::now();
        std::fs::write(bundle.join("Same.app/Contents/binary"), b"v2!").unwrap();
        for path in ["Same.app/Contents", "Same.app"] {
            std::fs::File::open(bundle.join(path))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        std::fs::create_dir_all(bundle.join("New.app/Contents")).unwrap();
        std::fs::write(bundle.join("New.app/Contents/binary"), vec![0u8; 3000]).unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"hi").unwrap();

        let artifacts = collect_artifacts(
            dir.path().to_str().unwrap(),
            &[
                "bundle".to_string(),
                "notes.txt".to_string(),
                "missing".to_string(),
            ],
            since,
        )
        .await;
        assert_eq!(
            artifacts,
            vec![
                ProjectBuildArtifact {
                    path: "bundle/New.app".to_string(),
                    size_bytes: 3000,
                },
                ProjectBuildArtifact {
                    path: "bundle/Same.app".to_string(),
                    size_bytes: 3,
                },
                ProjectBuildArtifact {
                    path: "notes.txt".to_string(),
                    size_bytes: 2,
                },
            ]
        );
    }

    fn tauri_workspace(manager: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("src-tauri")).unwrap();
        std::fs::write(root.path().join("src-tauri/tauri.conf.json"), "{}").unwrap();
        std::fs::create_dir_all(root.path().join("node_modules/.bin")).unwrap();
        std::fs::write(root.path().join("node_modules/.bin/tauri"), "").unwrap();
        std::fs::write(
            root.path().join("package.json"),
            format!(r#"{{"packageManager": "{manager}"}}"#),
        )
        .unwrap();
        root
    }

    #[tokio::test]
    async fn the_panel_shows_the_command_for_the_workspace_a_build_runs_in() {
        use sqlx::sqlite::SqlitePoolOptions;

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let project_dir = tauri_workspace("pnpm@10.13.1");
        let chat_dir = tauri_workspace("yarn@4.0.0");
        let project_id = Uuid::new_v4();
        sqlx::query("INSERT INTO projects (id, name, default_workspace_path) VALUES (?1, 'P', ?2)")
            .bind(project_id)
            .bind(project_dir.path().to_string_lossy().into_owned())
            .execute(&pool)
            .await
            .unwrap();
        let session_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, status, project_id, default_workspace_path) \
             VALUES (?1, 't', 'active', ?2, ?3)",
        )
        .bind(session_id)
        .bind(project_id)
        .bind(chat_dir.path().to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .unwrap();
        let other_project = Uuid::new_v4();
        let stray_session = Uuid::new_v4();
        sqlx::query("INSERT INTO projects (id, name) VALUES (?1, 'Q')")
            .bind(other_project)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, status, project_id, default_workspace_path) \
             VALUES (?1, 't', 'active', ?2, ?3)",
        )
        .bind(stray_session)
        .bind(other_project)
        .bind(chat_dir.path().to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .unwrap();

        let command_for = |session: Option<Uuid>| {
            let pool = pool.clone();
            async move {
                let (_, workspace) = build_target(&pool, project_id, session).await.unwrap();
                settings_for(&pool, project_id, workspace.as_deref())
                    .await
                    .unwrap()
                    .unwrap()
                    .command
            }
        };
        assert!(command_for(None).await.contains("pnpm tauri build"));
        assert!(
            command_for(Some(session_id))
                .await
                .contains("yarn tauri build")
        );
        // A chat of another project does not lend its workspace.
        assert!(
            command_for(Some(stray_session))
                .await
                .contains("pnpm tauri build")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn starting_a_build_records_it_and_reports_in_the_chat() {
        use db::{DBService, models::chat_message::ChatMessage};
        use sqlx::sqlite::SqlitePoolOptions;

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let runner = ChatRunner::new(DBService { pool: pool.clone() });
        let workspace = tempfile::tempdir().unwrap();
        let project_id = Uuid::new_v4();
        sqlx::query("INSERT INTO projects (id, name, default_workspace_path) VALUES (?1, 'P', ?2)")
            .bind(project_id)
            .bind(workspace.path().to_string_lossy().into_owned())
            .execute(&pool)
            .await
            .unwrap();
        let session_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, status, project_id) VALUES (?1, 't', 'active', ?2)",
        )
        .bind(session_id)
        .bind(project_id)
        .execute(&pool)
        .await
        .unwrap();

        // Nothing to run yet.
        assert!(matches!(
            start(&pool, runner.clone(), project_id, Some(session_id)).await,
            Err(ProjectBuildError::NotConfigured)
        ));

        ProjectBuildSettings::upsert(
            &pool,
            project_id,
            "sleep 0.3; mkdir -p out; echo bin > out/app.bin; echo done",
            &["out".to_string()],
        )
        .await
        .unwrap();
        let build = start(&pool, runner.clone(), project_id, Some(session_id))
            .await
            .unwrap();
        assert_eq!(build.status, ProjectBuildStatus::Running);
        // A list right after the start must not take it for interrupted.
        reconcile_interrupted(&pool).await.unwrap();
        assert_eq!(
            ProjectBuild::find_by_id(&pool, build.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            ProjectBuildStatus::Running
        );
        assert_eq!(build.session_id, Some(session_id));

        // A second click while it runs starts nothing.
        assert!(matches!(
            start(&pool, runner.clone(), project_id, Some(session_id)).await,
            Err(ProjectBuildError::AlreadyRunning)
        ));

        let finished = loop {
            let current = ProjectBuild::find_by_id(&pool, build.id)
                .await
                .unwrap()
                .unwrap();
            if current.status != ProjectBuildStatus::Running {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(finished.status, ProjectBuildStatus::Succeeded);
        assert!(finished.log_tail.contains("done"));
        assert_eq!(
            finished.artifacts.0,
            vec![ProjectBuildArtifact {
                path: "out/app.bin".to_string(),
                size_bytes: 4,
            }]
        );

        // The chat gets the result once the record is written.
        let report = loop {
            let messages = ChatMessage::find_by_session_id(&pool, session_id, None)
                .await
                .unwrap();
            if let Some(message) = messages
                .into_iter()
                .find(|message| message.sender_type == ChatSenderType::System)
            {
                break message;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(report.meta["i18n"]["key"], "build.succeeded");
        assert_eq!(report.meta["project_build"]["build_id"], json!(build.id));
        assert!(report.content.contains("out/app.bin"));

        // And the project is free for the next build.
        assert!(ACTIVE.get(&project_id).is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_build_reports_its_exit_and_output() {
        let dir = tempfile::tempdir().unwrap();
        let build = |command: &str| ProjectBuild {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            session_id: None,
            command: command.to_string(),
            workspace_path: dir.path().to_string_lossy().into_owned(),
            commit_sha: None,
            dirty: false,
            status: ProjectBuildStatus::Running,
            exit_code: None,
            log_tail: String::new(),
            artifacts: sqlx::types::Json(Vec::new()),
            started_at: String::new(),
            finished_at: None,
        };

        let ok = run(
            &build("echo built; echo warn >&2"),
            CancellationToken::new(),
        )
        .await;
        assert_eq!(ok.status, ProjectBuildStatus::Succeeded);
        assert_eq!(ok.exit_code, Some(0));
        assert!(ok.log_tail.contains("built") && ok.log_tail.contains("warn"));

        let failed = run(&build("echo nope; exit 3"), CancellationToken::new()).await;
        assert_eq!(failed.status, ProjectBuildStatus::Failed);
        assert_eq!(failed.exit_code, Some(3));

        let cancel = CancellationToken::new();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            stopper.cancel();
        });
        let stopped = run(&build("sleep 30"), cancel).await;
        assert_eq!(stopped.status, ProjectBuildStatus::Cancelled);
        assert!(stopped.elapsed < Duration::from_secs(20));
    }
}
