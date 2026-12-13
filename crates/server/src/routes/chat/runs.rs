use std::path::{Path as StdPath, PathBuf};

use axum::{
    Extension,
    extract::{Path, Query, State},
    http::{
        HeaderValue, StatusCode,
        header::{CONTENT_TYPE, HeaderName},
    },
    response::{IntoResponse, Json as ResponseJson, Response},
};
use db::models::{
    chat_run::{ChatRun, ChatRunLogState, ChatRunRetentionInfo, DailyRunCount},
    chat_run_checkpoint::ChatRunCheckpoint,
    chat_session::ChatSession,
    chat_session_agent::{ChatSessionAgent, ChatSessionAgentState},
};
use deployment::Deployment;
use serde::{Deserialize, Serialize};
use services::services::chat_runner::ChatRunActivityLine;
use tokio::{
    fs::File,
    io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, BufReader, SeekFrom},
};
use ts_rs::TS;
use utils::response::ApiResponse;
use uuid::Uuid;

use super::sessions::{
    WorkspaceChanges, collect_run_files, resolve_session_workspace_path_for_request,
};
use crate::{DeploymentImpl, error::ApiError};

const DEFAULT_LOG_CHUNK_BYTES: u64 = 256 * 1024;
const MAX_LOG_CHUNK_BYTES: u64 = 2 * 1024 * 1024;
const RUN_ACTIVITY_FILE_NAME: &str = "activity.jsonl";
const DEFAULT_ACTIVITY_LIMIT: u64 = 1000;
const MAX_ACTIVITY_LIMIT: u64 = 1000;
const MAX_ACTIVITY_PAGE_BYTES: usize = 512 * 1024;
const DEFAULT_RETENTION_LIST_LIMIT: u32 = 100;
const MAX_RETENTION_LIST_LIMIT: u32 = 500;

#[derive(Debug, Deserialize)]
pub struct RunLogQuery {
    offset: Option<u64>,
    limit: Option<u64>,
    tail: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct RunActivityQuery {
    cursor: Option<String>,
    limit: Option<u64>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ChatRunActivityResponse {
    pub run_id: Uuid,
    pub lines: Vec<ChatRunActivityLine>,
    pub next_cursor: String,
    pub has_more: bool,
    pub log_state: ChatRunLogState,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ChatRunRetentionListQuery {
    pub run_ids: Option<String>,
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ChatRunRetentionListResponse {
    pub runs: Vec<ChatRunRetentionInfo>,
}

fn parse_run_ids(raw: Option<&str>) -> Result<Option<Vec<Uuid>>, ApiError> {
    let Some(raw) = raw.map(str::trim) else {
        return Ok(None);
    };

    if raw.is_empty() {
        return Ok(Some(Vec::new()));
    }

    raw.split(',')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            Uuid::parse_str(segment)
                .map_err(|_| ApiError::BadRequest("Invalid run_ids query parameter".to_string()))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

pub async fn get_session_runs_retention(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Query(query): Query<ChatRunRetentionListQuery>,
) -> Result<ResponseJson<ApiResponse<ChatRunRetentionListResponse>>, ApiError> {
    let run_ids = parse_run_ids(query.run_ids.as_deref())?;
    let limit = query
        .limit
        .unwrap_or(DEFAULT_RETENTION_LIST_LIMIT)
        .clamp(1, MAX_RETENTION_LIST_LIMIT);
    let runs = ChatRun::list_retention_for_session(
        &deployment.db().pool,
        session.id,
        run_ids.as_deref(),
        limit,
    )
    .await?;

    Ok(ResponseJson(ApiResponse::success(
        ChatRunRetentionListResponse { runs },
    )))
}

async fn read_activity_file_page(
    activity_path: &StdPath,
    cursor: u64,
    limit: u64,
) -> Result<(Vec<ChatRunActivityLine>, u64, bool), std::io::Error> {
    let file = File::open(activity_path).await?;
    let file_size = file.metadata().await?.len();
    if cursor > file_size {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "activity cursor exceeds file size",
        ));
    }

    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(cursor)).await?;
    let mut lines = Vec::new();
    let mut next_cursor = cursor;
    let mut page_bytes = 0_usize;
    let mut records_read = 0_u64;
    let mut buffer = Vec::new();

    while records_read < limit && page_bytes < MAX_ACTIVITY_PAGE_BYTES {
        let line_start = reader.stream_position().await?;
        buffer.clear();
        let bytes_read = reader.read_until(b'\n', &mut buffer).await?;
        if bytes_read == 0 {
            break;
        }
        if !buffer.ends_with(b"\n") {
            reader.seek(SeekFrom::Start(line_start)).await?;
            break;
        }

        records_read = records_read.saturating_add(1);
        page_bytes = page_bytes.saturating_add(bytes_read);
        next_cursor = line_start.saturating_add(bytes_read as u64);
        let raw = &buffer[..buffer.len().saturating_sub(1)];
        match serde_json::from_slice::<ChatRunActivityLine>(raw) {
            Ok(line) => lines.push(line),
            Err(error) => tracing::warn!(
                activity_path = %activity_path.display(),
                %error,
                "skipping malformed chat run activity line"
            ),
        }
    }

    let stopped_at_limit = records_read >= limit || page_bytes >= MAX_ACTIVITY_PAGE_BYTES;
    let has_more = stopped_at_limit && next_cursor < file_size;
    Ok((lines, next_cursor, has_more))
}

pub async fn get_run_activity(
    State(deployment): State<DeploymentImpl>,
    Path(run_id): Path<Uuid>,
    Query(query): Query<RunActivityQuery>,
) -> Result<Response, ApiError> {
    let Some(run) = ChatRun::find_by_id(&deployment.db().pool, run_id).await? else {
        return Err(ApiError::BadRequest("Chat run not found".to_string()));
    };

    if run.log_state == ChatRunLogState::Pruned {
        return Ok((
            StatusCode::GONE,
            ResponseJson(ApiResponse::<()>::error("Chat run activity expired")),
        )
            .into_response());
    }

    let activity_path = PathBuf::from(&run.run_dir).join(RUN_ACTIVITY_FILE_NAME);
    let cursor = match query.cursor.as_deref().map(str::trim) {
        None | Some("") => 0,
        Some(value) => value
            .parse::<u64>()
            .map_err(|_| ApiError::BadRequest("Invalid activity cursor".to_string()))?,
    };
    let limit = query
        .limit
        .unwrap_or(DEFAULT_ACTIVITY_LIMIT)
        .clamp(1, MAX_ACTIVITY_LIMIT);

    let (lines, next_cursor, has_more) =
        match read_activity_file_page(&activity_path, cursor, limit).await {
            Ok(page) => page,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if run.log_state == ChatRunLogState::Live {
                    return Ok(
                        ResponseJson(ApiResponse::<ChatRunActivityResponse>::success(
                            ChatRunActivityResponse {
                                run_id,
                                lines: Vec::new(),
                                next_cursor: cursor.to_string(),
                                has_more: false,
                                log_state: run.log_state.clone(),
                            },
                        ))
                        .into_response(),
                    );
                }
                return Ok((
                    StatusCode::GONE,
                    ResponseJson(ApiResponse::<()>::error("Chat run activity expired")),
                )
                    .into_response());
            }
            Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {
                return Ok((
                    StatusCode::CONFLICT,
                    ResponseJson(ApiResponse::<()>::error("cursor_invalid")),
                )
                    .into_response());
            }
            Err(_) => {
                return Err(ApiError::BadRequest(
                    "Chat run activity file not found".to_string(),
                ));
            }
        };

    Ok(
        ResponseJson(ApiResponse::<ChatRunActivityResponse>::success(
            ChatRunActivityResponse {
                run_id,
                lines,
                next_cursor: next_cursor.to_string(),
                has_more,
                log_state: run.log_state,
            },
        ))
        .into_response(),
    )
}

pub async fn get_run_log(
    State(deployment): State<DeploymentImpl>,
    Path(run_id): Path<Uuid>,
    Query(query): Query<RunLogQuery>,
) -> Result<Response, ApiError> {
    let Some(run) = ChatRun::find_by_id(&deployment.db().pool, run_id).await? else {
        return Err(ApiError::BadRequest("Chat run not found".to_string()));
    };

    if run.log_state == ChatRunLogState::Pruned || run.raw_log_path.is_none() {
        return Ok((
            StatusCode::GONE,
            ResponseJson(ApiResponse::<()>::error("Chat run log expired")),
        )
            .into_response());
    }

    let log_path = run.raw_log_path.expect("checked above");

    let mut file = match File::open(&log_path).await {
        Ok(file) => file,
        Err(_) => {
            if run.log_state == ChatRunLogState::Pruned {
                return Ok((
                    StatusCode::GONE,
                    ResponseJson(ApiResponse::<()>::error("Chat run log expired")),
                )
                    .into_response());
            }
            return Err(ApiError::BadRequest(
                "Chat run log file not found".to_string(),
            ));
        }
    };

    let file_size = match file.metadata().await {
        Ok(metadata) => metadata.len(),
        Err(_) => {
            return Err(ApiError::BadRequest(
                "Chat run log file not found".to_string(),
            ));
        }
    };

    let limit = query
        .limit
        .unwrap_or(DEFAULT_LOG_CHUNK_BYTES)
        .clamp(1, MAX_LOG_CHUNK_BYTES);
    let start = match query.offset {
        Some(offset) => offset.min(file_size),
        None => {
            if query.tail.unwrap_or(true) {
                file_size.saturating_sub(limit)
            } else {
                0
            }
        }
    };
    let read_len = file_size.saturating_sub(start).min(limit);

    if file.seek(SeekFrom::Start(start)).await.is_err() {
        return Err(ApiError::BadRequest(
            "Chat run log file not found".to_string(),
        ));
    }

    let mut buffer = Vec::with_capacity(read_len as usize);
    {
        let mut reader = file.take(read_len);
        if reader.read_to_end(&mut buffer).await.is_err() {
            return Err(ApiError::BadRequest(
                "Chat run log file not found".to_string(),
            ));
        }
    }
    let content = String::from_utf8_lossy(&buffer).into_owned();

    let mut response = ([(CONTENT_TYPE, "text/plain; charset=utf-8")], content).into_response();
    response.headers_mut().insert(
        HeaderName::from_static("x-openteams-log-state"),
        HeaderValue::from_static(match run.log_state {
            ChatRunLogState::Live => "live",
            ChatRunLogState::Tail => "tail",
            ChatRunLogState::Pruned => "pruned",
        }),
    );
    response.headers_mut().insert(
        HeaderName::from_static("x-openteams-log-truncated"),
        HeaderValue::from_static(if run.log_truncated { "true" } else { "false" }),
    );
    Ok(response)
}

pub async fn get_run_diff(
    State(deployment): State<DeploymentImpl>,
    Path(run_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    let Some(run) = ChatRun::find_by_id(&deployment.db().pool, run_id).await? else {
        return Err(ApiError::BadRequest("Chat run not found".to_string()));
    };

    let scoped_diff_path = PathBuf::from(&run.run_dir).join(format!(
        "session_agent_{}_run_{:04}_diff.patch",
        run.session_agent_id, run.run_index
    ));
    let prefixed_diff_path =
        PathBuf::from(&run.run_dir).join(format!("run_{:04}_diff.patch", run.run_index));
    let legacy_diff_path = PathBuf::from(&run.run_dir).join("diff.patch");
    let content = match tokio::fs::read_to_string(&scoped_diff_path).await {
        Ok(content) => content,
        Err(_) => match tokio::fs::read_to_string(&prefixed_diff_path).await {
            Ok(content) => content,
            Err(_) => match tokio::fs::read_to_string(&legacy_diff_path).await {
                Ok(content) => content,
                Err(_) => {
                    return Err(ApiError::BadRequest(
                        "Chat run diff file not found".to_string(),
                    ));
                }
            },
        },
    };

    Ok(([(CONTENT_TYPE, "text/plain; charset=utf-8")], content).into_response())
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ChatRunFilesQuery {
    /// When true, include the per-file unified diff text for each changed file.
    /// Defaults to false (paths + counts only) to keep the response light.
    pub include_diff: Option<bool>,
}

/// Structured per-run changed-file list. Mirrors the session-level
/// `WorkspaceChangesResponse` shape but scoped to a single chat run, so the
/// frontend can reuse `WorkspaceChangedFile` / `flattenWorkspaceChanges`.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ChatRunFilesResponse {
    pub run_id: Uuid,
    pub workspace_path: Option<String>,
    pub is_git_repo: bool,
    pub changes: WorkspaceChanges,
    pub error: Option<String>,
}

/// Returns the structured changed-file list for a single chat run (the per-run
/// counterpart of `GET /chat/sessions/{id}/workspace-changes`). Each file
/// carries its path, `+`/`-` counts and (optionally) inline unified diff,
/// classified into modified / added / deleted / untracked.
pub async fn get_run_files(
    State(deployment): State<DeploymentImpl>,
    Path(run_id): Path<Uuid>,
    Query(query): Query<ChatRunFilesQuery>,
) -> Result<ResponseJson<ApiResponse<ChatRunFilesResponse>>, ApiError> {
    let pool = &deployment.db().pool;
    let Some(run) = ChatRun::find_by_id(pool, run_id).await? else {
        return Err(ApiError::BadRequest("Chat run not found".to_string()));
    };
    let include_diff = query.include_diff.unwrap_or(false);
    let session = ChatSession::find_by_id(pool, run.session_id).await?;
    let workspace_path = request_workspace_path(pool, session.as_ref(), &run).await?;
    let is_git_repo = is_git_repo(workspace_path.as_deref());
    Ok(ResponseJson(ApiResponse::success(run_files_response(
        run,
        workspace_path,
        is_git_repo,
        include_diff,
    ))))
}

/// The run's workspace path resolved the way requests see it (a session's
/// worktree, for example), so its files are read from there.
async fn request_workspace_path(
    pool: &sqlx::SqlitePool,
    session: Option<&ChatSession>,
    run: &ChatRun,
) -> Result<Option<String>, ApiError> {
    Ok(match (session, run.workspace_path.as_deref()) {
        (Some(session), Some(path)) => {
            resolve_session_workspace_path_for_request(pool, session, path)
                .await?
                .or_else(|| run.workspace_path.clone())
        }
        _ => run.workspace_path.clone(),
    })
}

fn is_git_repo(workspace_path: Option<&str>) -> bool {
    workspace_path
        .map(|path| git2::Repository::open(path).is_ok())
        .unwrap_or(false)
}

/// Reads the run's captured files from disk (blocking).
fn run_files_response(
    mut run: ChatRun,
    workspace_path: Option<String>,
    is_git_repo: bool,
    include_diff: bool,
) -> ChatRunFilesResponse {
    run.workspace_path = workspace_path.clone();
    let changes = collect_run_files(&run, include_diff);
    tracing::debug!(
        run_id = %run.id,
        session_id = %run.session_id,
        session_agent_id = %run.session_agent_id,
        run_index = run.run_index,
        workspace_path = ?workspace_path,
        include_diff,
        is_git_repo,
        modified_count = changes.modified.len(),
        added_count = changes.added.len(),
        deleted_count = changes.deleted.len(),
        untracked_count = changes.untracked.len(),
        "[chat_runs] Returning structured run file changes"
    );
    ChatRunFilesResponse {
        run_id: run.id,
        workspace_path,
        is_git_repo,
        changes,
        error: None,
    }
}

/// At most this many runs per batch request.
pub const RUN_FILES_BATCH_MAX: usize = 100;

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ChatRunFilesBatchRequest {
    pub run_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ChatRunFilesBatchResponse {
    /// One entry per run found (in the order asked), without diffs; unknown
    /// runs are left out.
    pub runs: Vec<ChatRunFilesResponse>,
}

/// The requested run ids without repeats, in the order asked; too many is an
/// error (the limit counts distinct runs).
fn batch_run_ids(run_ids: Vec<Uuid>) -> Result<Vec<Uuid>, ApiError> {
    let mut seen = std::collections::HashSet::new();
    let ids: Vec<Uuid> = run_ids.into_iter().filter(|id| seen.insert(*id)).collect();
    if ids.len() > RUN_FILES_BATCH_MAX {
        return Err(ApiError::BadRequest(format!(
            "At most {RUN_FILES_BATCH_MAX} runs per request"
        )));
    }
    Ok(ids)
}

/// The changed-file lists (paths and counts) of several runs in one request,
/// so a chat showing many replies does not send one request per reply. Runs
/// are read in one query; each session and workspace is looked up once.
pub async fn get_run_files_batch(
    State(deployment): State<DeploymentImpl>,
    axum::Json(body): axum::Json<ChatRunFilesBatchRequest>,
) -> Result<ResponseJson<ApiResponse<ChatRunFilesBatchResponse>>, ApiError> {
    let ids = batch_run_ids(body.run_ids)?;
    let pool = &deployment.db().pool;
    let mut found: std::collections::HashMap<Uuid, ChatRun> = ChatRun::find_by_ids(pool, &ids)
        .await?
        .into_iter()
        .map(|run| (run.id, run))
        .collect();

    let mut sessions: std::collections::HashMap<Uuid, Option<ChatSession>> =
        std::collections::HashMap::new();
    let mut resolved: std::collections::HashMap<(Uuid, String), Option<String>> =
        std::collections::HashMap::new();
    let mut runs = Vec::with_capacity(found.len());
    for id in &ids {
        let Some(run) = found.remove(id) else {
            continue;
        };
        let workspace_path = match run.workspace_path.clone() {
            None => None,
            Some(path) => {
                let key = (run.session_id, path);
                if let Some(cached) = resolved.get(&key) {
                    cached.clone()
                } else {
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        sessions.entry(run.session_id)
                    {
                        entry.insert(ChatSession::find_by_id(pool, run.session_id).await?);
                    }
                    let session = sessions.get(&run.session_id).and_then(Option::as_ref);
                    let workspace_path = request_workspace_path(pool, session, &run).await?;
                    resolved.insert(key, workspace_path.clone());
                    workspace_path
                }
            }
        };
        runs.push((run, workspace_path));
    }

    let responses = tokio::task::spawn_blocking(move || {
        let mut git_repos: std::collections::HashMap<Option<String>, bool> =
            std::collections::HashMap::new();
        runs.into_iter()
            .map(|(run, workspace_path)| {
                let is_git_repo = *git_repos
                    .entry(workspace_path.clone())
                    .or_insert_with(|| is_git_repo(workspace_path.as_deref()));
                run_files_response(run, workspace_path, is_git_repo, false)
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|err| ApiError::Io(std::io::Error::other(err)))?;
    Ok(ResponseJson(ApiResponse::success(
        ChatRunFilesBatchResponse { runs: responses },
    )))
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    #[test]
    fn batch_run_ids_drops_repeats_and_keeps_order() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(batch_run_ids(vec![a, b, a, b]).unwrap(), vec![a, b]);
        assert!(batch_run_ids(Vec::new()).unwrap().is_empty());
    }

    #[test]
    fn batch_run_ids_allows_up_to_the_limit_of_distinct_runs() {
        let at_limit: Vec<Uuid> = (0..RUN_FILES_BATCH_MAX).map(|_| Uuid::new_v4()).collect();
        assert_eq!(batch_run_ids(at_limit).unwrap().len(), RUN_FILES_BATCH_MAX);

        let over: Vec<Uuid> = (0..=RUN_FILES_BATCH_MAX).map(|_| Uuid::new_v4()).collect();
        assert!(matches!(batch_run_ids(over), Err(ApiError::BadRequest(_))));

        // Repeats do not count toward the limit.
        let mut repeated: Vec<Uuid> = (0..RUN_FILES_BATCH_MAX).map(|_| Uuid::new_v4()).collect();
        repeated.extend(repeated.clone());
        assert_eq!(batch_run_ids(repeated).unwrap().len(), RUN_FILES_BATCH_MAX);
    }
}

#[derive(Debug, Deserialize)]
pub struct UntrackedFileQuery {
    path: String,
}

fn run_untracked_candidate_paths(run: &ChatRun, rel_path: &StdPath) -> Vec<PathBuf> {
    let run_dir = PathBuf::from(&run.run_dir);
    let mut candidates = vec![
        run_dir
            .join(format!(
                "session_agent_{}_run_{:04}_untracked",
                run.session_agent_id, run.run_index
            ))
            .join(rel_path),
        run_dir
            .join(format!("run_{:04}_untracked", run.run_index))
            .join(rel_path),
        run_dir.join("untracked").join(rel_path),
    ];

    if let Some(workspace_path) = run.workspace_path.as_deref() {
        candidates.push(PathBuf::from(workspace_path).join(rel_path));
    }

    candidates
}

async fn read_run_untracked_file_content(
    run: &ChatRun,
    rel_path: &StdPath,
) -> Result<String, ApiError> {
    for candidate in run_untracked_candidate_paths(run, rel_path) {
        match tokio::fs::read_to_string(&candidate).await {
            Ok(content) => return Ok(content),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => continue,
        }
    }

    Err(ApiError::BadRequest(
        "Untracked file content not found".to_string(),
    ))
}

pub async fn get_run_untracked_file(
    State(deployment): State<DeploymentImpl>,
    Path(run_id): Path<Uuid>,
    Query(query): Query<UntrackedFileQuery>,
) -> Result<Response, ApiError> {
    let Some(run) = ChatRun::find_by_id(&deployment.db().pool, run_id).await? else {
        return Err(ApiError::BadRequest("Chat run not found".to_string()));
    };

    let rel_path = PathBuf::from(&query.path);
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(ApiError::BadRequest("Invalid untracked path".to_string()));
    }

    let content = read_run_untracked_file_content(&run, &rel_path).await?;

    Ok(([(CONTENT_TYPE, "text/plain; charset=utf-8")], content).into_response())
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use db::models::chat_run::ChatRunArtifactState;
    use services::services::chat_runner::{ChatRunActivityLineType, ChatStreamDeltaType};
    use uuid::Uuid;

    use super::*;

    fn test_run(run_dir: &StdPath, workspace_path: Option<&StdPath>) -> ChatRun {
        ChatRun {
            id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            session_agent_id: Uuid::new_v4(),
            workspace_path: workspace_path.map(|path| path.to_string_lossy().to_string()),
            run_index: 2,
            run_dir: run_dir.to_string_lossy().to_string(),
            input_path: None,
            output_path: None,
            raw_log_path: None,
            meta_path: None,
            log_state: ChatRunLogState::Live,
            artifact_state: ChatRunArtifactState::Full,
            log_truncated: false,
            log_capture_degraded: false,
            pruned_at: None,
            prune_reason: None,
            retention_summary_json: None,
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn read_run_untracked_file_content_falls_back_to_workspace_file() {
        let tempdir = tempfile::tempdir().expect("create tempdir");
        let run_dir = tempdir.path().join("run-record");
        let workspace_path = tempdir.path().join("workspace");
        tokio::fs::create_dir_all(&run_dir)
            .await
            .expect("create run dir");
        tokio::fs::create_dir_all(workspace_path.join("docs"))
            .await
            .expect("create workspace dir");
        tokio::fs::write(
            workspace_path.join("docs").join("note.md"),
            "live content\n",
        )
        .await
        .expect("write workspace file");

        let run = test_run(&run_dir, Some(&workspace_path));
        let content = read_run_untracked_file_content(&run, StdPath::new("docs/note.md"))
            .await
            .expect("read fallback content");

        assert_eq!(content, "live content\n");
    }

    fn activity_line(run_id: Uuid, sequence: u64, content: &str) -> ChatRunActivityLine {
        ChatRunActivityLine {
            line_id: Uuid::new_v4(),
            run_id,
            session_id: Uuid::new_v4(),
            session_agent_id: Uuid::new_v4(),
            agent_id: Uuid::new_v4(),
            agent_name: "codex".to_string(),
            sequence,
            line_type: ChatRunActivityLineType::Thinking,
            stream_type: ChatStreamDeltaType::Thinking,
            content: content.to_string(),
            runtime_session_id: None,
            runtime_parent_session_id: None,
            runtime_session_title: None,
            created_at: Utc::now().to_rfc3339(),
        }
    }

    #[tokio::test]
    async fn read_activity_file_page_paginates_from_byte_cursor() {
        let tempdir = tempfile::tempdir().expect("create tempdir");
        let run_id = Uuid::new_v4();
        let path = tempdir.path().join(RUN_ACTIVITY_FILE_NAME);
        let lines = [
            activity_line(run_id, 0, "first"),
            activity_line(run_id, 1, "第二条"),
            activity_line(run_id, 2, "third"),
        ];
        let jsonl = lines
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()
            .expect("serialize activity")
            .join("\n");
        tokio::fs::write(&path, format!("{jsonl}\n"))
            .await
            .expect("write activity");

        let (first_page, next_cursor, has_more) = read_activity_file_page(&path, 0, 2)
            .await
            .expect("read first page");

        assert_eq!(first_page.len(), 2);
        assert_eq!(first_page[0].content, "first");
        assert_eq!(first_page[1].content, "第二条");
        assert!(next_cursor > 0);
        assert!(has_more);

        let (second_page, final_cursor, has_more) = read_activity_file_page(&path, next_cursor, 2)
            .await
            .expect("read second page");

        assert_eq!(second_page.len(), 1);
        assert_eq!(second_page[0].content, "third");
        assert!(final_cursor > next_cursor);
        assert!(!has_more);
    }

    #[tokio::test]
    async fn read_activity_file_page_does_not_advance_past_partial_tail() {
        let tempdir = tempfile::tempdir().expect("create tempdir");
        let run_id = Uuid::new_v4();
        let path = tempdir.path().join(RUN_ACTIVITY_FILE_NAME);
        let complete = serde_json::to_string(&activity_line(run_id, 0, "complete"))
            .expect("serialize complete");
        let partial =
            serde_json::to_string(&activity_line(run_id, 1, "partial")).expect("serialize partial");
        tokio::fs::write(&path, format!("{complete}\n{partial}"))
            .await
            .expect("write activity");

        let (page, next_cursor, has_more) = read_activity_file_page(&path, 0, 10)
            .await
            .expect("read page");

        assert_eq!(page.len(), 1);
        assert_eq!(page[0].content, "complete");
        assert_eq!(next_cursor, complete.len() as u64 + 1);
        assert!(!has_more);
    }

    #[tokio::test]
    async fn read_activity_file_page_rejects_cursor_past_end() {
        let tempdir = tempfile::tempdir().expect("create tempdir");
        let path = tempdir.path().join(RUN_ACTIVITY_FILE_NAME);
        tokio::fs::write(&path, b"{}\n")
            .await
            .expect("write activity");

        let err = read_activity_file_page(&path, 4, 10)
            .await
            .expect_err("cursor past end should fail");

        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn read_activity_file_page_missing_file_is_not_found() {
        let tempdir = tempfile::tempdir().expect("create tempdir");
        let path = tempdir.path().join(RUN_ACTIVITY_FILE_NAME);

        let err = read_activity_file_page(&path, 0, 1000)
            .await
            .expect_err("missing activity should fail");

        assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    }
}

const MEMBER_ACTIVITY_DAYS: u32 = 182;

/// Daily run counts behind a member's contribution heatmap.
pub async fn get_member_activity(
    State(deployment): State<DeploymentImpl>,
    Path(session_agent_id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<Vec<DailyRunCount>>>, ApiError> {
    let days = DailyRunCount::for_session_agent(
        &deployment.db().pool,
        session_agent_id,
        MEMBER_ACTIVITY_DAYS,
    )
    .await?;
    Ok(ResponseJson(ApiResponse::success(days)))
}

#[derive(Debug, Deserialize)]
pub struct UndoRunQuery {
    #[serde(default)]
    pub force: bool,
}

/// Result of undoing one run. When `conflicts` is not empty nothing was
/// written: those files were edited after the run, and the caller may retry
/// with `force=true`.
#[derive(Debug, Serialize, TS)]
pub struct UndoRunResult {
    pub restored: Vec<String>,
    pub conflicts: Vec<String>,
}

/// Undo the file changes of one run: files the run changed go back to how
/// they were before it, everything else is left alone. Refused while any
/// member of the group is still working, so it never races with an agent.
pub async fn restore_run_checkpoint(
    State(deployment): State<DeploymentImpl>,
    Path(run_id): Path<Uuid>,
    Query(query): Query<UndoRunQuery>,
) -> Result<ResponseJson<ApiResponse<UndoRunResult>>, ApiError> {
    let pool = &deployment.db().pool;
    let checkpoint = ChatRunCheckpoint::find_by_run(pool, run_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("This run has no saved snapshot.".to_string()))?;
    let busy = ChatSessionAgent::find_all_for_session(pool, checkpoint.session_id)
        .await?
        .into_iter()
        .any(|member| {
            matches!(
                member.state,
                ChatSessionAgentState::Running | ChatSessionAgentState::Stopping
            )
        });
    if busy {
        return Err(ApiError::Conflict(
            "Wait until every agent has finished, then undo.".to_string(),
        ));
    }
    let repo = PathBuf::from(&checkpoint.workspace_path);
    let before = checkpoint.checkpoint.clone();
    let after = checkpoint.after_checkpoint.clone();
    let force = query.force;
    let outcome = tokio::task::spawn_blocking(move || match after {
        Some(after) => git::undo_run(&repo, &before, &after, force),
        // Runs that ended without a closing snapshot: full restore, only on request.
        None if force => git::restore_checkpoint(&repo, &before).map(|()| Vec::new()),
        None => Err(git::CheckpointError::Conflict(vec![
            "(the end of this run was not recorded; undo puts the whole folder back)".to_string(),
        ])),
    })
    .await
    .map_err(|err| ApiError::BadRequest(err.to_string()))?;
    let result = match outcome {
        Ok(restored) => {
            let _ = db::models::chat_audit_event::ChatAuditEvent::record(
                pool,
                db::models::chat_audit_event::NewChatAuditEvent {
                    session_id: checkpoint.session_id,
                    session_agent_id: None,
                    run_id: Some(run_id),
                    kind: db::models::chat_audit_event::ChatAuditKind::RunUndone,
                    dangerous: false,
                    summary: format!("Undid {} file change(s) of a run", restored.len()),
                    detail: serde_json::json!({ "files": restored, "forced": force }),
                },
            )
            .await;
            UndoRunResult {
                restored,
                conflicts: Vec::new(),
            }
        }
        Err(git::CheckpointError::Conflict(conflicts)) => UndoRunResult {
            restored: Vec::new(),
            conflicts,
        },
        Err(err) => return Err(ApiError::BadRequest(err.to_string())),
    };
    Ok(ResponseJson(ApiResponse::success(result)))
}

#[derive(Debug, Deserialize)]
pub struct AuditLogQuery {
    pub before_at: Option<String>,
    pub before_id: Option<Uuid>,
    #[serde(default)]
    pub dangerous: bool,
    pub limit: Option<i64>,
}

/// A group's activity log: approvals asked and answered, and undone runs.
pub async fn get_session_audit_log(
    State(deployment): State<DeploymentImpl>,
    Path(session_id): Path<Uuid>,
    Query(query): Query<AuditLogQuery>,
) -> Result<ResponseJson<ApiResponse<Vec<db::models::chat_audit_event::ChatAuditEvent>>>, ApiError>
{
    let before = match (query.before_at.as_deref(), query.before_id) {
        (Some(at), Some(id)) => Some((at, id)),
        _ => None,
    };
    let events = db::models::chat_audit_event::ChatAuditEvent::list(
        &deployment.db().pool,
        session_id,
        before,
        query.dangerous,
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(ResponseJson(ApiResponse::success(events)))
}
