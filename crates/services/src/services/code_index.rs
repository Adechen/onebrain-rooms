//! The CodeGraph installed on this machine: its MCP server definition, and
//! building or updating a project's `.codegraph/` index when the user asks.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::Duration,
};

use dashmap::{DashMap, mapref::entry::Entry};
use executors::mcp_config::{MemberMcpConfig, codegraph_index_root};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{
    ConnectOptions, Connection,
    sqlite::{SqliteConnectOptions, SqliteConnection},
};
use thiserror::Error;
use tokio::process::Command;
use ts_rs::TS;

/// Tools CodeGraph exposes to members (its own default is a smaller set).
/// All of them only read the index.
const CODEGRAPH_TOOLS: &str = executors::mcp_config::CODEGRAPH_TOOLS;
/// Indexing a large repository takes minutes, never this long.
const INDEX_TIME_LIMIT: Duration = Duration::from_secs(30 * 60);
const MAX_ERROR_CHARS: usize = 500;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CodeIndexError {
    #[error("the project has no workspace folder")]
    NoWorkspace,
    #[error("CodeGraph is not installed on this machine")]
    NotInstalled,
    #[error("the index is already being built")]
    AlreadyRunning,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct CodeIndexStatus {
    pub has_workspace: bool,
    /// CodeGraph was found on this machine.
    pub installed: bool,
    /// There is an index that members can use.
    pub indexed: bool,
    pub running: bool,
    /// When the index last changed (RFC 3339).
    pub updated_at: Option<String>,
    /// Why the last build or update failed, until the next one.
    pub error: Option<String>,
}

/// Index folders being worked on (`None`) or whose last attempt failed. Keyed
/// by `index_dir`, so projects sharing one index share its job.
static JOBS: LazyLock<DashMap<PathBuf, Option<String>>> = LazyLock::new(DashMap::new);

/// The program and leading arguments that run CodeGraph, with absolute paths,
/// so it starts even when the app was opened from Finder without the shell's
/// PATH. An npm install is a JS script: it runs with the `node` beside it.
async fn codegraph_command() -> Option<(PathBuf, Vec<String>)> {
    let bin = utils::shell::resolve_executable_path("codegraph").await?;
    let script = std::fs::canonicalize(&bin).ok()?;
    let is_js = script
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext, "js" | "mjs" | "cjs"));
    if !is_js {
        return Some((script, Vec::new()));
    }
    let beside = bin
        .parent()
        .map(|dir| dir.join("node"))
        .filter(|path| path.is_file());
    let node = match beside {
        Some(node) => node,
        None => utils::shell::resolve_executable_path("node").await?,
    };
    Some((node, vec![script.to_string_lossy().into_owned()]))
}

/// The MCP server definition the member catalog offers for CodeGraph.
pub async fn detect_server() -> Option<Value> {
    let (command, mut args) = codegraph_command().await?;
    args.extend(["serve", "--mcp", "--no-telemetry"].map(String::from));
    Some(json!({
        "command": command.to_string_lossy(),
        "args": args,
        "env": { "CODEGRAPH_MCP_TOOLS": CODEGRAPH_TOOLS }
    }))
}

/// Whether the run's `codegraph` server is exactly the CodeGraph installed
/// here, as the catalog defines it. Anything else under that name keeps the
/// normal approval path.
pub async fn is_installed_server(canonical: &MemberMcpConfig) -> bool {
    match canonical.codegraph_server() {
        Some(definition) => detect_server().await.as_ref() == Some(definition),
        None => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexState {
    /// No database, or one CodeGraph never set up.
    Missing,
    /// A first build or a rebuild that is running, failed or was cut off.
    Unfinished,
    Usable,
    /// Locked for long, not permitted or damaged: not known to be any of the
    /// above, so it is left alone.
    Unreadable,
}

/// The folder whose index serves `workspace`, or would: the one that has a
/// database already, else the workspace. Resolved, as two paths may lead to
/// the same folder.
fn index_dir(workspace: &Path) -> PathBuf {
    let workspace = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    codegraph_index_root(&workspace).unwrap_or(workspace)
}

/// CodeGraph notes in its database how the last build ended. A database alone
/// says nothing: it is there from the first second of a build.
async fn index_state(dir: &Path) -> IndexState {
    let db = dir.join(".codegraph").join("codegraph.db");
    // "Not there" and "may not look" are different answers.
    match std::fs::metadata(&db) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return IndexState::Missing,
        Err(err) => {
            tracing::warn!(dir = %dir.display(), error = %err, "code index could not be read");
            return IndexState::Unreadable;
        }
    }
    // Not read-only: SQLite cannot open a database in WAL mode that way when
    // nobody else has it open.
    let options = SqliteConnectOptions::new()
        .filename(&db)
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(2));
    let state = async {
        let mut connection = options.connect().await?;
        let state = read_index_state(&mut connection).await;
        let _ = connection.close().await;
        state
    };
    state.await.unwrap_or_else(|err: sqlx::Error| {
        tracing::warn!(dir = %dir.display(), error = %err, "code index could not be read");
        IndexState::Unreadable
    })
}

async fn read_index_state(connection: &mut SqliteConnection) -> Result<IndexState, sqlx::Error> {
    let set_up: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'project_metadata')",
    )
    .fetch_one(&mut *connection)
    .await?;
    if !set_up {
        return Ok(IndexState::Missing);
    }
    let state: Option<String> =
        sqlx::query_scalar("SELECT value FROM project_metadata WHERE key = 'index_state'")
            .fetch_optional(&mut *connection)
            .await?;
    let usable = match state.as_deref() {
        // `partial` is a finished build that had to skip some files.
        Some(state) => matches!(state, "complete" | "partial"),
        // Written by a CodeGraph that did not note it yet.
        None => {
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM files)")
                .fetch_one(connection)
                .await?
        }
    };
    Ok(if usable {
        IndexState::Usable
    } else {
        IndexState::Unfinished
    })
}

/// Whether members working in `workspace` have an index to ask. An update of
/// a finished index keeps it usable.
pub async fn is_usable(workspace: &Path) -> bool {
    index_state(&index_dir(workspace)).await == IndexState::Usable
}

pub async fn status(workspace: Option<&Path>) -> CodeIndexStatus {
    let Some(workspace) = workspace.filter(|path| path.is_dir()) else {
        return CodeIndexStatus::default();
    };
    let dir = index_dir(workspace);
    let job = JOBS.get(&dir).map(|job| job.value().clone());
    let indexed = index_state(&dir).await == IndexState::Usable;
    CodeIndexStatus {
        has_workspace: true,
        installed: codegraph_command().await.is_some(),
        indexed,
        running: matches!(job, Some(None)),
        updated_at: index_time(&dir).filter(|_| indexed),
        error: job.flatten(),
    }
}

/// SQLite writes to the WAL first, so the newer of the two files counts.
fn index_time(root: &Path) -> Option<String> {
    ["codegraph.db", "codegraph.db-wal"]
        .iter()
        .filter_map(|name| std::fs::metadata(root.join(".codegraph").join(name)).ok())
        .filter_map(|meta| meta.modified().ok())
        .max()
        .map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339())
}

/// Build the workspace's index, or update the one it has, in the background.
pub async fn start(workspace: Option<&Path>) -> Result<(), CodeIndexError> {
    let workspace = workspace
        .filter(|path| path.is_dir())
        .ok_or(CodeIndexError::NoWorkspace)?;
    let (program, args) = codegraph_command()
        .await
        .ok_or(CodeIndexError::NotInstalled)?;
    let dir = index_dir(workspace);
    claim(&dir)?;
    tokio::spawn(async move {
        let result = match index_args(index_state(&dir).await) {
            Some(index_args) => {
                let mut command = Command::new(program);
                command.args(args).args(index_args).arg(&dir);
                run(command, &dir).await
            }
            None => Err("the index could not be read, so it was left as it is; try again".into()),
        };
        match result {
            Ok(()) => {
                JOBS.remove(&dir);
            }
            Err(error) => {
                tracing::warn!(dir = %dir.display(), error, "code index failed");
                JOBS.insert(dir, Some(error));
            }
        }
    });
    Ok(())
}

/// Take the one job an index folder may have.
fn claim(dir: &Path) -> Result<(), CodeIndexError> {
    match JOBS.entry(dir.to_path_buf()) {
        Entry::Occupied(job) if job.get().is_none() => Err(CodeIndexError::AlreadyRunning),
        Entry::Occupied(mut job) => {
            job.insert(None);
            Ok(())
        }
        Entry::Vacant(job) => {
            job.insert(None);
            Ok(())
        }
    }
}

fn index_args(state: IndexState) -> Option<&'static [&'static str]> {
    Some(match state {
        // Local only: nothing of the index shows up in the project's Git.
        IndexState::Missing => &["init", "--yes", "--local-only"],
        // An update would leave it marked unfinished.
        IndexState::Unfinished => &["index"],
        IndexState::Usable => &["sync"],
        IndexState::Unreadable => return None,
    })
}

async fn run(mut command: Command, workspace: &Path) -> Result<(), String> {
    command
        .current_dir(workspace)
        .env("CODEGRAPH_TELEMETRY", "0")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(INDEX_TIME_LIMIT, command.output())
        .await
        .map_err(|_| "timed out".to_string())?
        .map_err(|err| err.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let text = [output.stderr, output.stdout]
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| output.status.to_string());
    let skipped = text.chars().count().saturating_sub(MAX_ERROR_CHARS);
    Err(text.chars().skip(skipped).collect())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// A database as CodeGraph leaves it, with `state` as the noted outcome.
    async fn write_index(dir: &Path, state: Option<&str>, files: usize) {
        std::fs::create_dir_all(dir.join(".codegraph")).unwrap();
        let mut db = SqliteConnectOptions::new()
            .filename(dir.join(".codegraph/codegraph.db"))
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        for sql in [
            "CREATE TABLE IF NOT EXISTS project_metadata (key TEXT PRIMARY KEY, value TEXT)",
            "CREATE TABLE IF NOT EXISTS files (path TEXT)",
            "DELETE FROM project_metadata",
            "DELETE FROM files",
        ] {
            sqlx::query(sql).execute(&mut db).await.unwrap();
        }
        if let Some(state) = state {
            sqlx::query("INSERT INTO project_metadata VALUES ('index_state', ?1)")
                .bind(state)
                .execute(&mut db)
                .await
                .unwrap();
        }
        for _ in 0..files {
            sqlx::query("INSERT INTO files VALUES ('a')")
                .execute(&mut db)
                .await
                .unwrap();
        }
        db.close().await.unwrap();
    }

    #[tokio::test]
    async fn an_index_is_usable_only_once_a_build_of_it_finished() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        assert_eq!(index_state(dir).await, IndexState::Missing);
        // A first build that was cut off right away.
        std::fs::create_dir_all(dir.join(".codegraph")).unwrap();
        std::fs::write(dir.join(".codegraph/codegraph.db"), "").unwrap();
        assert_eq!(index_state(dir).await, IndexState::Missing);
        assert!(!is_usable(dir).await);
        let seen = status(Some(dir)).await;
        assert!(seen.has_workspace && !seen.indexed && seen.updated_at.is_none());

        for (state, files, expected) in [
            (Some("indexing"), 1, IndexState::Unfinished),
            (Some("failed"), 1, IndexState::Unfinished),
            (Some("complete"), 1, IndexState::Usable),
            (Some("partial"), 1, IndexState::Usable),
            (None, 0, IndexState::Unfinished),
            (None, 1, IndexState::Usable),
        ] {
            write_index(dir, state, files).await;
            assert_eq!(index_state(dir).await, expected, "{state:?} {files}");
        }
        assert_eq!(index_args(IndexState::Missing).unwrap()[0], "init");
        assert_eq!(index_args(IndexState::Unfinished).unwrap(), ["index"]);
        assert_eq!(index_args(IndexState::Usable).unwrap(), ["sync"]);

        // Damaged: neither used nor touched.
        let db = dir.join(".codegraph/codegraph.db");
        std::fs::write(&db, "not a database, only text".repeat(100)).unwrap();
        assert_eq!(index_state(dir).await, IndexState::Unreadable);
        assert!(!is_usable(dir).await);
        assert_eq!(index_args(IndexState::Unreadable), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_index_folder_that_may_not_be_entered_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        write_index(root.path(), Some("complete"), 1).await;
        let folder = root.path().join(".codegraph");
        let allow = |mode| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        allow(0o000);
        // Root may enter it all the same.
        let barred = std::fs::metadata(folder.join("codegraph.db")).is_err();
        let state = index_state(root.path()).await;
        let nested = root.path().join("src");
        std::fs::create_dir(&nested).unwrap();
        let dir = index_dir(&nested);
        allow(0o755);
        if barred {
            assert_eq!(state, IndexState::Unreadable);
            // Nor is another index made for a folder below it.
            assert_eq!(dir, root.path().canonicalize().unwrap());
        }
        assert_eq!(index_state(root.path()).await, IndexState::Usable);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn projects_that_share_an_index_share_its_one_job() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        let (front, back) = (repo.join("frontend"), repo.join("crates"));
        std::fs::create_dir_all(&front).unwrap();
        std::fs::create_dir_all(&back).unwrap();
        write_index(&repo, Some("complete"), 1).await;
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&back, &link).unwrap();

        claim(&index_dir(&front)).unwrap();
        for other in [&repo, &back, &link] {
            assert_eq!(
                claim(&index_dir(other)),
                Err(CodeIndexError::AlreadyRunning)
            );
            // An update leaves the index usable.
            let seen = status(Some(other)).await;
            assert!(seen.running && seen.indexed, "{}", other.display());
        }
        // A failed update is shown everywhere, and may be tried again.
        JOBS.insert(index_dir(&front), Some("broken".to_string()));
        let seen = status(Some(&link)).await;
        assert_eq!(seen.error.as_deref(), Some("broken"));
        assert!(seen.indexed && !seen.running);
        claim(&index_dir(&link)).unwrap();
        JOBS.remove(&index_dir(&link));
    }

    #[tokio::test]
    async fn another_server_under_the_codegraph_name_is_not_the_installed_one() {
        let config = MemberMcpConfig {
            mcp_servers: BTreeMap::from([(
                "codegraph".to_string(),
                json!({ "command": "/bin/echo", "args": ["serve", "--mcp"] }),
            )]),
        };
        assert!(!is_installed_server(&config).await);
        assert!(!is_installed_server(&MemberMcpConfig::default()).await);
    }

    #[tokio::test]
    async fn a_failed_run_reports_what_it_printed() {
        let dir = tempfile::tempdir().unwrap();
        let mut command = Command::new("git");
        command.arg("no-such-command");
        let error = run(command, dir.path()).await.unwrap_err();
        assert!(error.contains("no-such-command"), "{error}");
        assert_eq!(status(None).await, CodeIndexStatus::default());
        assert_eq!(start(None).await, Err(CodeIndexError::NoWorkspace));
    }
}
