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
    pub indexed: bool,
    pub running: bool,
    /// When the index last changed (RFC 3339).
    pub updated_at: Option<String>,
    /// Why the last build or update failed, until the next one.
    pub error: Option<String>,
}

/// Workspaces being indexed (`None`) or whose last attempt failed.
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

pub async fn status(workspace: Option<&Path>) -> CodeIndexStatus {
    let Some(workspace) = workspace.filter(|path| path.is_dir()) else {
        return CodeIndexStatus::default();
    };
    let job = JOBS.get(workspace).map(|job| job.value().clone());
    let root = codegraph_index_root(workspace);
    CodeIndexStatus {
        has_workspace: true,
        installed: codegraph_command().await.is_some(),
        indexed: root.is_some(),
        running: matches!(job, Some(None)),
        updated_at: root.and_then(|root| index_time(&root)),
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
        .ok_or(CodeIndexError::NoWorkspace)?
        .to_path_buf();
    let (program, args) = codegraph_command()
        .await
        .ok_or(CodeIndexError::NotInstalled)?;
    match JOBS.entry(workspace.clone()) {
        Entry::Occupied(job) if job.get().is_none() => return Err(CodeIndexError::AlreadyRunning),
        Entry::Occupied(mut job) => {
            job.insert(None);
        }
        Entry::Vacant(job) => {
            job.insert(None);
        }
    }
    let mut command = Command::new(program);
    command.args(args).args(index_args(&workspace));
    tokio::spawn(async move {
        match run(command, &workspace).await {
            Ok(()) => {
                JOBS.remove(&workspace);
            }
            Err(error) => {
                tracing::warn!(workspace = %workspace.display(), error, "code index failed");
                JOBS.insert(workspace, Some(error));
            }
        }
    });
    Ok(())
}

fn index_args(workspace: &Path) -> Vec<String> {
    match codegraph_index_root(workspace) {
        Some(root) => vec!["sync".to_string(), root.to_string_lossy().into_owned()],
        // Local only: nothing of the index shows up in the project's Git.
        None => ["init", "--yes", "--local-only"]
            .map(String::from)
            .into_iter()
            .chain([workspace.to_string_lossy().into_owned()])
            .collect(),
    }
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

    #[test]
    fn a_workspace_is_initialized_once_and_then_updated_from_its_index_root() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("app");
        std::fs::create_dir_all(dir.path().join(".codegraph")).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        // A `.codegraph` folder without a database is not an index.
        assert_eq!(index_args(&nested)[..3], ["init", "--yes", "--local-only"]);
        std::fs::write(dir.path().join(".codegraph/codegraph.db"), "").unwrap();
        assert_eq!(
            index_args(&nested),
            [
                "sync".to_string(),
                dir.path().to_string_lossy().into_owned()
            ]
        );
        assert!(index_time(dir.path()).is_some());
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
