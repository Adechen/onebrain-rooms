use std::path::{Component, PathBuf};

use axum::{
    Extension, Json,
    body::Bytes,
    extract::{Multipart, Path, Query, State},
    http::{StatusCode, header},
    response::{Json as ResponseJson, Response},
};
use db::models::{
    chat_agent::ChatAgent,
    chat_message::{ChatMessage, ChatSenderType, MessagePage},
    chat_session::ChatSession,
    chat_session_agent::ChatSessionAgent,
    workflow_agent_session::WorkflowAgentSession,
    workflow_execution::WorkflowExecution,
    workflow_plan::WorkflowPlan,
    workflow_plan_revision::WorkflowPlanRevision,
    workflow_step::WorkflowStep,
    workflow_step_edge::WorkflowStepEdge,
    workflow_types::{DEFAULT_WORKFLOW_RETRY, WorkflowPlanJson},
};
use deployment::Deployment;
use serde::{Deserialize, Serialize};
use services::services::{
    chat::ChatAttachmentMeta,
    queued_message::QueuedMessage,
    webarchive,
    workflow::{
        workflow_orchestrator::{
            WorkflowOrchestrator, workflow_agent_name_lookup, workflow_plan_agent_id,
        },
        workflow_runtime::{
            WorkflowCardProjection, WorkflowCardState, WorkflowCardStep,
            build_workflow_card_projection, build_workflow_card_projection_lightweight,
        },
    },
};
use tokio::{fs, fs::File};
use tokio_util::io::ReaderStream;
use ts_rs::TS;
use utils::{assets::asset_dir, response::ApiResponse};
use uuid::Uuid;

use super::runtime::{ChatSessionRuntimeSnapshot, build_session_runtime_snapshot};
use crate::{DeploymentImpl, error::ApiError};

// Bound memory and serialize concurrent free-chat admission for a session.
static FREE_CHAT_ADMISSION: [tokio::sync::Mutex<()>; 64] =
    [const { tokio::sync::Mutex::const_new(()) }; 64];

const ALLOWED_TEXT_EXTENSIONS: &[&str] = &[
    ".txt", ".csv", ".md", ".json", ".xml", ".yaml", ".yml", ".html", ".htm", ".css", ".js", ".ts",
    ".jsx", ".tsx", ".py", ".java", ".c", ".cpp", ".h", ".hpp", ".rb", ".php", ".go", ".rs",
    ".sql", ".sh", ".bash", ".svg",
];

const ALLOWED_IMAGE_EXTENSIONS: &[&str] =
    &[".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg"];

#[derive(Debug, Deserialize, TS)]
pub struct ChatMessageListQuery {
    pub limit: Option<i64>,
}

/// Messages in the first page and the most in any page.
pub const MESSAGE_PAGE_DEFAULT: i64 = 100;
pub const MESSAGE_PAGE_MAX: i64 = 500;

#[derive(Debug, Deserialize, TS)]
pub struct ChatMessagePageQuery {
    /// Messages per page (default 100, at most 500).
    pub limit: Option<i64>,
    /// The page just before this message.
    pub before: Option<Uuid>,
    /// This message and every message after it (for jumping to it).
    pub since: Option<Uuid>,
}

#[derive(Debug, Serialize, TS)]
pub struct ChatMessagePageResponse {
    /// Oldest first.
    pub messages: Vec<ChatMessage>,
    /// Older messages exist before this page.
    pub has_more: bool,
    /// Where the page before this one starts (`before=`): the oldest message
    /// read, even if hidden from the list, so reading back always moves on.
    pub next_before: Option<Uuid>,
}

fn message_page(query: &ChatMessagePageQuery) -> Result<MessagePage, ApiError> {
    let limit = query
        .limit
        .unwrap_or(MESSAGE_PAGE_DEFAULT)
        .clamp(1, MESSAGE_PAGE_MAX);
    match (query.before, query.since) {
        (Some(_), Some(_)) => Err(ApiError::BadRequest(
            "Use either before or since, not both".to_string(),
        )),
        (Some(cursor), None) => Ok(MessagePage::Before { cursor, limit }),
        (None, Some(cursor)) => Ok(MessagePage::Since { cursor }),
        (None, None) => Ok(MessagePage::Latest { limit }),
    }
}

/// A page of the chat's messages: the latest ones, the ones before a
/// message (reading back), or a message and all after it (jumping to it).
pub async fn get_message_page(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Query(query): Query<ChatMessagePageQuery>,
) -> Result<ResponseJson<ApiResponse<ChatMessagePageResponse>>, ApiError> {
    let page = message_page(&query)?;
    let Some((messages, has_more)) =
        ChatMessage::find_page(&deployment.db().pool, session.id, page).await?
    else {
        return Err(ApiError::BadRequest(
            "Message not found in this chat".to_string(),
        ));
    };
    let next_before = messages.first().map(|message| message.id);
    let mut messages = messages
        .into_iter()
        .filter(services::services::chat::should_include_message_in_history)
        .collect::<Vec<_>>();
    for message in &mut messages {
        inject_workflow_card_summary_into_message_meta(&mut message.meta.0);
    }
    Ok(ResponseJson(ApiResponse::success(
        ChatMessagePageResponse {
            messages,
            has_more,
            next_before,
        },
    )))
}

#[derive(Debug, Deserialize, TS)]
pub struct CreateChatMessageRequest {
    pub sender_type: ChatSenderType,
    pub sender_id: Option<Uuid>,
    pub content: String,
    pub meta: Option<serde_json::Value>,
    #[serde(rename = "opKey", default)]
    pub op_key: Option<String>,
    #[serde(default)]
    pub force: bool,
    /// The notices the "dispatch anyway" card showed; only these are marked
    /// read once the send is saved.
    #[serde(default)]
    pub acknowledged_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CreateChatMessageResponse {
    pub message: ChatMessage,
    pub deliveries: Vec<QueuedMessage>,
    pub revision: i64,
    pub deduplicated: bool,
    pub runtime: ChatSessionRuntimeSnapshot,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct DeleteMessagesRequest {
    pub message_ids: Vec<Uuid>,
}

fn sanitize_filename(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if sanitized.is_empty() {
        "file".to_string()
    } else {
        sanitized.chars().take(120).collect()
    }
}

fn attachment_kind(mime: Option<&str>) -> String {
    if let Some(mime) = mime
        && mime.starts_with("image/")
    {
        return "image".to_string();
    }
    "file".to_string()
}

fn is_allowed_attachment(filename: &str, mime: Option<&str>) -> bool {
    if let Some(mime) = mime
        && (mime.starts_with("text/") || mime.starts_with("image/"))
    {
        return true;
    }
    if webarchive::is_web_archive(filename) {
        return true;
    }
    let lower = filename.to_ascii_lowercase();
    ALLOWED_TEXT_EXTENSIONS
        .iter()
        .chain(ALLOWED_IMAGE_EXTENSIONS.iter())
        .any(|ext| lower.ends_with(ext))
}

/// What is stored for an uploaded file: its name, type and content. Members
/// cannot read a Safari web archive, so its page is stored as Markdown instead.
async fn readable_attachment(
    filename: String,
    mime_type: Option<String>,
    data: Bytes,
) -> Result<(String, Option<String>, Bytes), ApiError> {
    if !webarchive::is_web_archive(&filename) {
        return Ok((filename, mime_type, data));
    }
    let text = tokio::task::spawn_blocking(move || webarchive::to_markdown(&data))
        .await
        .map_err(|error| ApiError::Io(std::io::Error::other(error)))?
        .map_err(|error| ApiError::BadRequest(error.to_string()))?;
    Ok((
        format!("{filename}.md"),
        Some("text/markdown".to_string()),
        Bytes::from(text),
    ))
}

fn attachment_storage_dir(session_id: Uuid, message_id: Uuid) -> PathBuf {
    asset_dir()
        .join("chat")
        .join(format!("session_{session_id}"))
        .join("attachments")
        .join(message_id.to_string())
}

fn resolve_relative_path(relative_path: &str) -> Option<PathBuf> {
    let rel = PathBuf::from(relative_path);
    if rel.is_absolute() {
        return None;
    }
    if rel
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    Some(asset_dir().join(rel))
}

fn normalize_chat_input_mode(value: &str) -> Option<&'static str> {
    match value.trim() {
        "workflow" => Some("workflow"),
        "free" => Some("free"),
        _ => None,
    }
}

pub async fn get_messages(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Query(query): Query<ChatMessageListQuery>,
) -> Result<ResponseJson<ApiResponse<Vec<ChatMessage>>>, ApiError> {
    let mut messages =
        ChatMessage::find_by_session_id_lightweight(&deployment.db().pool, session.id, query.limit)
            .await?
            .into_iter()
            .filter(services::services::chat::should_include_message_in_history)
            .collect::<Vec<_>>();
    for message in &mut messages {
        inject_workflow_card_summary_into_message_meta(&mut message.meta.0);
    }
    Ok(ResponseJson(ApiResponse::success(messages)))
}

fn inject_workflow_card_summary_into_message_meta(meta: &mut serde_json::Value) {
    let Some(meta_obj) = meta.as_object_mut() else {
        return;
    };
    let is_workflow_card = meta_obj
        .get("card_type")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|ct| ct == "workflow_execution" || ct == "workflow_plan_generation");
    if !is_workflow_card {
        return;
    }
    if meta_obj.contains_key("workflow_card_summary") || meta_obj.contains_key("workflow_card") {
        return;
    }
    meta_obj.insert(
        "workflow_card_summary".to_string(),
        serde_json::json!({
            "is_terminal": false,
            "has_transcripts": null,
        }),
    );
}

async fn admit_free_chat(
    pool: &sqlx::SqlitePool,
    session_id: Uuid,
    sender_type: &ChatSenderType,
    meta: Option<&serde_json::Value>,
    force: bool,
) -> Result<Option<tokio::sync::MutexGuard<'static, ()>>, ApiError> {
    // Roll out only for clients explicitly using free-chat; workflow/legacy routes stay unchanged.
    let is_free_chat = meta
        .and_then(|m| m.get("chat_input_mode"))
        .and_then(serde_json::Value::as_str)
        == Some("free");
    let _admission = if is_free_chat && *sender_type == ChatSenderType::User {
        Some(
            FREE_CHAT_ADMISSION[usize::from(session_id.as_bytes()[0]) % 64]
                .lock()
                .await,
        )
    } else {
        None
    };
    if is_free_chat && *sender_type == ChatSenderType::User && !force {
        let key = services::services::chat::normalized_client_message_id(meta)?;
        let replay = match key {
            Some(key) => ChatMessage::find_idempotent_user_message(pool, session_id, &key)
                .await?
                .is_some(),
            None => false,
        };
        if !replay {
            let active = services::services::queued_message::QueuedMessageService::new()
                .pending_for_session(pool, session_id)
                .await?;
            let items = services::services::inbox::InboxService::new()
                .pending_for_session(pool, session_id)
                .await?;
            if active > 0 || !items.is_empty() {
                return Err(ApiError::NeedsAck(serde_json::json!({
                    "active_count": active,
                    "items": items.iter().map(|item| serde_json::json!({"id": item.id, "title": item.title})).collect::<Vec<_>>()
                })));
            }
        }
    }
    Ok(_admission)
}

/// Whether this send is a user's "dispatch anyway" in free chat.
fn acknowledges_free_chat(
    sender_type: &ChatSenderType,
    meta: Option<&serde_json::Value>,
    force: bool,
) -> bool {
    force
        && *sender_type == ChatSenderType::User
        && meta
            .and_then(|m| m.get("chat_input_mode"))
            .and_then(serde_json::Value::as_str)
            == Some("free")
}

/// After a "dispatch anyway" send is saved, mark the failures its card showed
/// (`shown`) as read so they do not stop every later send. A notice that
/// arrived after the card was shown stays unread: the user never saw it.
/// Approvals and requests for input keep their own flow and stay unread.
/// Runs only once the message is saved, so a send that fails leaves the
/// notices as they were.
async fn mark_free_chat_acknowledged(pool: &sqlx::SqlitePool, session_id: Uuid, shown: &[Uuid]) {
    if shown.is_empty() {
        return;
    }
    let inbox = services::services::inbox::InboxService::new();
    let result = async {
        let ids: Vec<Uuid> = inbox
            .pending_for_session(pool, session_id)
            .await?
            .iter()
            .filter(|item| shown.contains(&item.id) && !item.awaits_user_decision())
            .map(|item| item.id)
            .collect();
        inbox.mark_many_read(pool, &ids).await
    }
    .await;
    if let Err(error) = result {
        tracing::warn!(%session_id, %error, "failed to mark acknowledged inbox items read");
    }
}

/// Why a manual handoff release (`meta.handoff_release_of`) cannot go
/// through, if it cannot. It must pass on a held handoff from this chat, to
/// exactly the member that handoff was for, who must still be a live member:
/// otherwise the saved marker would record a handoff that never happened.
fn handoff_release_problem(
    session_id: Uuid,
    meta: &serde_json::Value,
    held: Option<&ChatMessage>,
    members: &[ChatSessionAgent],
) -> Option<&'static str> {
    let normalize = |name: &str| name.trim().trim_start_matches('@').to_lowercase();
    let Some(held) = held.filter(|held| held.session_id == session_id) else {
        return Some("the held reply is not in this chat");
    };
    let Some(target) = held
        .meta
        .get("handoff_held")
        .and_then(|value| value.get("target"))
        .and_then(serde_json::Value::as_str)
        .map(normalize)
        .filter(|target| !target.is_empty())
    else {
        return Some("that reply has no held handoff");
    };
    let mentions: std::collections::BTreeSet<String> = meta
        .get("mentions")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(normalize)
        .filter(|mention| !mention.is_empty())
        .collect();
    if mentions.len() != 1 || !mentions.contains(&target) {
        return Some("a handoff release must mention exactly the held target");
    }
    let live = members.iter().any(|member| {
        member.state != db::models::chat_session_agent::ChatSessionAgentState::Dead
            && normalize(&member.member_name) == target
    });
    (!live).then_some("the handoff target is no longer in this chat")
}

pub async fn create_message(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Json(payload): Json<CreateChatMessageRequest>,
) -> Result<ResponseJson<ApiResponse<CreateChatMessageResponse>>, ApiError> {
    let mut payload = payload;
    if let Some(op_key) = payload.op_key.take() {
        let mut meta = payload.meta.take().unwrap_or_else(|| serde_json::json!({}));
        let object = meta
            .as_object_mut()
            .ok_or_else(|| ApiError::BadRequest("meta must be an object".into()))?;
        object.insert("opKey".into(), serde_json::json!(op_key));
        payload.meta = Some(meta);
    }
    if payload.sender_type == ChatSenderType::User
        && let Some(meta) = payload.meta.as_ref()
        && let Some(release_of) = meta.get("handoff_release_of")
    {
        let pool = &deployment.db().pool;
        let held = match release_of.as_str().and_then(|id| Uuid::parse_str(id).ok()) {
            Some(id) => ChatMessage::find_by_id(pool, id).await?,
            None => None,
        };
        let members = ChatSessionAgent::find_all_for_session(pool, session.id).await?;
        if let Some(problem) = handoff_release_problem(session.id, meta, held.as_ref(), &members) {
            return Err(ApiError::Conflict(problem.to_string()));
        }
    }
    let _admission = admit_free_chat(
        &deployment.db().pool,
        session.id,
        &payload.sender_type,
        payload.meta.as_ref(),
        payload.force,
    )
    .await?;
    let acknowledged =
        acknowledges_free_chat(&payload.sender_type, payload.meta.as_ref(), payload.force);
    let result = deployment
        .chat_runner()
        .persist_and_dispatch_message(
            &session,
            payload.sender_type,
            payload.sender_id,
            payload.content,
            payload.meta,
            Uuid::new_v4(),
        )
        .await?;
    if acknowledged {
        mark_free_chat_acknowledged(&deployment.db().pool, session.id, &payload.acknowledged_ids)
            .await;
    }
    let message = result.message;

    let runtime =
        build_session_runtime_snapshot(&deployment, &session, false, Some(&message)).await?;

    Ok(ResponseJson(ApiResponse::success(
        CreateChatMessageResponse {
            deduplicated: !result.created,
            message,
            deliveries: result.deliveries,
            revision: result.revision,
            runtime,
        },
    )))
}

pub async fn upload_message_attachments(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    mut multipart: Multipart,
) -> Result<ResponseJson<ApiResponse<CreateChatMessageResponse>>, ApiError> {
    let message_id = Uuid::new_v4();
    let mut app_language: Option<String> = None;
    let mut content: Option<String> = None;
    let mut sender_handle: Option<String> = None;
    let mut client_message_id: Option<String> = None;
    let mut reference_message_id: Option<Uuid> = None;
    let mut mentions: Vec<String> = Vec::new();
    let mut chat_input_mode: Option<&'static str> = None;
    let mut attachments: Vec<ChatAttachmentMeta> = Vec::new();
    let mut force = false;
    let mut acknowledged_ids: Vec<Uuid> = Vec::new();
    let mut op_key: Option<String> = None;

    while let Some(field) = multipart.next_field().await? {
        match field.name() {
            Some("force") => {
                force = field.text().await? == "true";
            }
            Some("acknowledged_ids") => {
                acknowledged_ids = serde_json::from_str(&field.text().await?)
                    .map_err(|_| ApiError::BadRequest("Invalid acknowledged_ids".to_string()))?;
            }
            Some("opKey") => {
                op_key = Some(field.text().await?);
            }
            Some("content") => {
                let text = field.text().await?;
                if !text.trim().is_empty() {
                    content = Some(text);
                }
            }
            Some("sender_handle") => {
                let text = field.text().await?;
                if !text.trim().is_empty() {
                    sender_handle = Some(text);
                }
            }
            Some("client_message_id") => {
                let text = field.text().await?;
                if !text.trim().is_empty() {
                    client_message_id = Some(text.trim().to_string());
                }
            }
            Some("app_language") => {
                let text = field.text().await?;
                let language = text.trim();
                if !language.is_empty() {
                    app_language = Some(language.to_string());
                }
            }
            Some("reference_message_id") => {
                let text = field.text().await?;
                if let Ok(parsed) = Uuid::parse_str(text.trim()) {
                    reference_message_id = Some(parsed);
                }
            }
            Some("mentions") => {
                let text = field.text().await?;
                if let Ok(parsed) = serde_json::from_str::<Vec<String>>(&text) {
                    mentions.extend(
                        parsed
                            .into_iter()
                            .filter(|mention| !mention.trim().is_empty()),
                    );
                }
            }
            Some("chat_input_mode") => {
                let text = field.text().await?;
                chat_input_mode = normalize_chat_input_mode(&text);
            }
            _ => {
                let filename = field.file_name().map(|name| name.to_string());
                let mime_type = field.content_type().map(|value| value.to_string());
                let Some(filename) = filename else {
                    continue;
                };
                if !is_allowed_attachment(&filename, mime_type.as_deref()) {
                    return Err(ApiError::BadRequest(
                        "Only text files, images and Safari web archives are allowed.".to_string(),
                    ));
                }
                let data = field.bytes().await?;
                if data.is_empty() {
                    continue;
                }
                let (filename, mime_type, data) =
                    readable_attachment(filename, mime_type, data).await?;

                let attachment_id = Uuid::new_v4();
                let original_name = filename.to_string();
                let sanitized = sanitize_filename(&filename);
                let stored_name = format!("{attachment_id}_{sanitized}");
                let storage_dir = attachment_storage_dir(session.id, message_id);
                fs::create_dir_all(&storage_dir).await?;
                let storage_path = storage_dir.join(&stored_name);
                fs::write(&storage_path, &data).await?;

                let kind = attachment_kind(mime_type.as_deref());
                let relative_path = format!(
                    "chat/session_{}/attachments/{}/{}",
                    session.id, message_id, stored_name
                );

                attachments.push(ChatAttachmentMeta {
                    id: attachment_id,
                    name: original_name,
                    mime_type,
                    size_bytes: data.len() as i64,
                    kind,
                    relative_path,
                });
            }
        }
    }

    if attachments.is_empty() {
        return Err(ApiError::BadRequest(
            "No attachments were uploaded.".to_string(),
        ));
    }

    let fallback_content = if attachments.len() == 1 {
        format!("Uploaded {}", attachments[0].name)
    } else {
        format!("Uploaded {} files", attachments.len())
    };
    let content = content.unwrap_or(fallback_content);

    let mut meta = serde_json::json!({ "attachments": attachments });
    if let Some(language) = app_language {
        meta["app_language"] = serde_json::json!(language);
    }
    if let Some(handle) = sender_handle {
        meta["sender_handle"] = serde_json::json!(handle);
    }
    if let Some(client_message_id) = client_message_id {
        meta["client_message_id"] = serde_json::json!(client_message_id);
    }
    if let Some(reference_id) = reference_message_id {
        meta["reference"] = serde_json::json!({ "message_id": reference_id });
    }
    if !mentions.is_empty() {
        meta["mentions"] = serde_json::json!(mentions);
    }
    if let Some(mode) = chat_input_mode {
        meta["chat_input_mode"] = serde_json::json!(mode);
    }

    if let Some(key) = op_key {
        meta["opKey"] = serde_json::json!(key);
    }
    let admission = admit_free_chat(
        &deployment.db().pool,
        session.id,
        &ChatSenderType::User,
        Some(&meta),
        force,
    )
    .await;
    let acknowledged = acknowledges_free_chat(&ChatSenderType::User, Some(&meta), force);
    let _admission = match admission {
        Ok(guard) => guard,
        Err(error) => {
            let _ = fs::remove_dir_all(attachment_storage_dir(session.id, message_id)).await;
            return Err(error);
        }
    };
    let result = match deployment
        .chat_runner()
        .persist_and_dispatch_message(
            &session,
            ChatSenderType::User,
            None,
            content,
            Some(meta),
            message_id,
        )
        .await
    {
        Ok(result) => result,
        Err(err) => {
            let unused_storage_dir = attachment_storage_dir(session.id, message_id);
            if let Err(cleanup_error) = fs::remove_dir_all(&unused_storage_dir).await
                && cleanup_error.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(
                    path = %unused_storage_dir.display(),
                    error = %cleanup_error,
                    "Failed to clean up attachment upload after message transaction failure"
                );
            }
            return Err(err.into());
        }
    };
    if acknowledged {
        mark_free_chat_acknowledged(&deployment.db().pool, session.id, &acknowledged_ids).await;
    }
    let message = result.message;

    if !result.created {
        let unused_storage_dir = attachment_storage_dir(session.id, message_id);
        if let Err(error) = fs::remove_dir_all(&unused_storage_dir).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                path = %unused_storage_dir.display(),
                error = %error,
                "Failed to clean up replayed attachment upload"
            );
        }
    }

    let runtime =
        build_session_runtime_snapshot(&deployment, &session, false, Some(&message)).await?;

    Ok(ResponseJson(ApiResponse::success(
        CreateChatMessageResponse {
            deduplicated: !result.created,
            message,
            deliveries: result.deliveries,
            revision: result.revision,
            runtime,
        },
    )))
}

pub async fn serve_message_attachment(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Path((_session_id, message_id, attachment_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    let message = ChatMessage::find_by_id(&deployment.db().pool, message_id)
        .await?
        .ok_or(ApiError::Database(sqlx::Error::RowNotFound))?;

    if message.session_id != session.id {
        return Err(ApiError::Database(sqlx::Error::RowNotFound));
    }

    let attachments = services::services::chat::extract_attachments(&message.meta.0);
    let attachment = attachments
        .into_iter()
        .find(|item| item.id == attachment_id)
        .ok_or_else(|| ApiError::BadRequest("Attachment not found".to_string()))?;

    let Some(path) = resolve_relative_path(&attachment.relative_path) else {
        return Err(ApiError::BadRequest("Invalid attachment path".to_string()));
    };

    let file = File::open(&path).await?;
    let metadata = file.metadata().await?;
    let stream = ReaderStream::new(file);
    let body = axum::body::Body::from_stream(stream);

    let serve = crate::routes::untrusted_file::serve_as(attachment.mime_type.as_deref());
    let header_name = sanitize_filename(&attachment.name);
    let response = crate::routes::untrusted_file::apply(Response::builder(), &serve)
        .status(StatusCode::OK)
        .header(header::CONTENT_LENGTH, metadata.len())
        .header(
            header::CONTENT_DISPOSITION,
            crate::routes::untrusted_file::disposition(&serve, &header_name),
        )
        .body(body)
        .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(response)
}

pub async fn get_message(
    State(deployment): State<DeploymentImpl>,
    Path(message_id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<ChatMessage>>, ApiError> {
    let message = ChatMessage::find_by_id(&deployment.db().pool, message_id)
        .await?
        .ok_or(ApiError::Database(sqlx::Error::RowNotFound))?;
    Ok(ResponseJson(ApiResponse::success(message)))
}

#[derive(Debug, Deserialize, TS)]
pub struct WorkflowCardQuery {
    pub detail: Option<String>,
}

pub async fn get_workflow_card(
    State(deployment): State<DeploymentImpl>,
    Path(message_id): Path<Uuid>,
    Query(query): Query<WorkflowCardQuery>,
) -> Result<ResponseJson<ApiResponse<WorkflowCardProjection>>, ApiError> {
    let pool = &deployment.db().pool;
    let message = ChatMessage::find_by_id(pool, message_id)
        .await?
        .ok_or(ApiError::Database(sqlx::Error::RowNotFound))?;

    let card_type = message
        .meta
        .0
        .get("card_type")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| ApiError::BadRequest("Workflow card metadata is missing.".to_string()))?;

    let is_lightweight = query.detail.as_deref() != Some("full");

    let projection = match card_type {
        "workflow_execution" => {
            if is_lightweight {
                build_execution_workflow_card_projection_lightweight(pool, &message).await?
            } else {
                build_execution_workflow_card_projection(pool, &message).await?
            }
        }
        "workflow_plan" => build_plan_workflow_card_projection(pool, &message).await?,
        "workflow_plan_generation" => {
            serde_json::from_value(message.meta.0.get("workflow_card").cloned().ok_or_else(
                || {
                    ApiError::BadRequest(
                        "Workflow plan generation metadata is missing.".to_string(),
                    )
                },
            )?)
            .map_err(|err| ApiError::BadRequest(err.to_string()))?
        }
        _ => {
            return Err(ApiError::BadRequest(
                "Message is not a workflow card.".to_string(),
            ));
        }
    };

    Ok(ResponseJson(ApiResponse::success(projection)))
}

pub(super) async fn build_execution_workflow_card_projection(
    pool: &sqlx::SqlitePool,
    message: &ChatMessage,
) -> Result<WorkflowCardProjection, ApiError> {
    let execution = WorkflowExecution::find_by_session(pool, message.session_id)
        .await?
        .into_iter()
        .find(|item| item.workflow_card_message_id == Some(message.id))
        .ok_or_else(|| ApiError::BadRequest("Workflow execution was not found.".to_string()))?;
    let plan = WorkflowPlan::find_by_id(pool, execution.plan_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Workflow plan was not found.".to_string()))?;
    let revision_id = execution.active_revision_id.ok_or_else(|| {
        ApiError::BadRequest("Workflow execution revision is missing.".to_string())
    })?;
    let revision = WorkflowPlanRevision::find_by_id(pool, revision_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Workflow revision was not found.".to_string()))?;
    let revisions = WorkflowPlanRevision::find_by_plan(pool, plan.id).await?;
    let session_agents = ChatSessionAgent::find_all_for_session(pool, message.session_id).await?;
    let agents = load_effective_agents_for_route(pool, message.session_id, &session_agents).await?;
    let workflow_sessions = WorkflowAgentSession::find_by_execution(pool, execution.id).await?;
    let steps = WorkflowStep::find_by_execution(pool, execution.id).await?;
    let edges = WorkflowStepEdge::find_by_execution(pool, execution.id).await?;
    let rounds =
        db::models::workflow_round::WorkflowRound::find_by_execution(pool, execution.id).await?;
    let loops =
        db::models::workflow_loop::WorkflowLoop::find_by_execution(pool, execution.id).await?;
    let iteration_feedbacks =
        db::models::workflow_iteration_feedback::WorkflowIterationFeedback::find_by_execution(
            pool,
            execution.id,
        )
        .await?;
    let step_reviews =
        db::models::workflow_step_review::WorkflowStepReview::find_by_execution(pool, execution.id)
            .await?;
    let transcripts =
        db::models::workflow_transcript::WorkflowTranscript::find_by_execution(pool, execution.id)
            .await?;
    let stopped_by_user = WorkflowOrchestrator::execution_was_stopped_by_user(pool, execution.id)
        .await
        .map_err(|error| ApiError::BadRequest(error.to_string()))?;

    build_workflow_card_projection(
        &execution,
        &plan,
        &revision,
        &revisions,
        &steps,
        &edges,
        &rounds,
        &loops,
        &iteration_feedbacks,
        &step_reviews,
        &transcripts,
        &workflow_sessions,
        &session_agents,
        &agents,
        stopped_by_user,
        None,
    )
    .map_err(|err| ApiError::BadRequest(err.to_string()))
}

pub(super) async fn build_execution_workflow_card_projection_lightweight(
    pool: &sqlx::SqlitePool,
    message: &ChatMessage,
) -> Result<WorkflowCardProjection, ApiError> {
    let execution = WorkflowExecution::find_by_session(pool, message.session_id)
        .await?
        .into_iter()
        .find(|item| item.workflow_card_message_id == Some(message.id))
        .ok_or_else(|| ApiError::BadRequest("Workflow execution was not found.".to_string()))?;
    let plan = WorkflowPlan::find_by_id(pool, execution.plan_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Workflow plan was not found.".to_string()))?;
    let revision_id = execution.active_revision_id.ok_or_else(|| {
        ApiError::BadRequest("Workflow execution revision is missing.".to_string())
    })?;
    let revision = WorkflowPlanRevision::find_by_id(pool, revision_id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Workflow revision was not found.".to_string()))?;
    let revisions = WorkflowPlanRevision::find_by_plan(pool, plan.id).await?;
    let session_agents = ChatSessionAgent::find_all_for_session(pool, message.session_id).await?;
    let agents = load_effective_agents_for_route(pool, message.session_id, &session_agents).await?;
    let workflow_sessions = WorkflowAgentSession::find_by_execution(pool, execution.id).await?;
    let steps = WorkflowStep::find_summary_by_execution(pool, execution.id).await?;
    let edges =
        db::models::workflow_step_edge::WorkflowStepEdge::find_by_execution(pool, execution.id)
            .await?;
    let rounds =
        db::models::workflow_round::WorkflowRound::find_by_execution(pool, execution.id).await?;
    let loops =
        db::models::workflow_loop::WorkflowLoop::find_by_execution(pool, execution.id).await?;
    let iteration_feedbacks =
        db::models::workflow_iteration_feedback::WorkflowIterationFeedback::find_by_execution(
            pool,
            execution.id,
        )
        .await?;
    let step_reviews =
        db::models::workflow_step_review::WorkflowStepReview::find_by_execution(pool, execution.id)
            .await?;
    let transcripts =
        db::models::workflow_transcript::WorkflowTranscript::find_unresolved_reviews_by_execution(
            pool,
            execution.id,
        )
        .await?;
    let transcript_count =
        db::models::workflow_transcript::WorkflowTranscript::count_by_execution(pool, execution.id)
            .await
            .ok();
    let stopped_by_user = WorkflowOrchestrator::execution_was_stopped_by_user(pool, execution.id)
        .await
        .map_err(|error| ApiError::BadRequest(error.to_string()))?;

    build_workflow_card_projection_lightweight(
        &execution,
        &plan,
        &revision,
        &revisions,
        &steps,
        &edges,
        &rounds,
        &loops,
        &iteration_feedbacks,
        &step_reviews,
        &transcripts,
        &workflow_sessions,
        &session_agents,
        &agents,
        transcript_count,
        stopped_by_user,
        None,
    )
    .map_err(|err| ApiError::BadRequest(err.to_string()))
}

async fn build_plan_workflow_card_projection(
    pool: &sqlx::SqlitePool,
    message: &ChatMessage,
) -> Result<WorkflowCardProjection, ApiError> {
    let plan = WorkflowPlan::find_by_session(pool, message.session_id)
        .await?
        .into_iter()
        .find(|item| item.workflow_card_message_id == Some(message.id))
        .ok_or_else(|| ApiError::BadRequest("Workflow plan was not found.".to_string()))?;
    let revision = WorkflowPlanRevision::find_latest_by_plan(pool, plan.id)
        .await?
        .ok_or_else(|| ApiError::BadRequest("Workflow revision was not found.".to_string()))?;
    let parsed_plan: WorkflowPlanJson = serde_json::from_str(&revision.plan_json)
        .map_err(|err| ApiError::BadRequest(err.to_string()))?;
    let session_agents = ChatSessionAgent::find_all_for_session(pool, message.session_id).await?;
    let agent_views = session_agents
        .iter()
        .map(
            |session_agent| services::services::workflow::workflow_runtime::WorkflowCardAgent {
                session_agent_id: session_agent.id.to_string(),
                workflow_agent_session_id: None,
                agent_id: workflow_plan_agent_id(session_agent),
                name: session_agent.member_name.clone(),
            },
        )
        .collect::<Vec<_>>();
    let agent_name_by_id = workflow_agent_name_lookup(&session_agents);
    let step_views: Vec<WorkflowCardStep> = parsed_plan
        .nodes
        .iter()
        .map(|node| WorkflowCardStep {
            id: node.id.clone(),
            step_key: node.id.clone(),
            title: node.data.title.clone(),
            step_type: if node.data.step_type.is_empty() {
                "task".to_string()
            } else {
                node.data.step_type.to_lowercase()
            },
            status: "pending".to_string(),
            review_phase: None,
            lead_review_required: true,
            user_review_required: true,
            retry_count: 0,
            max_retry: node.data.max_retry.unwrap_or_else(|| {
                parsed_plan
                    .globals
                    .as_ref()
                    .map(|globals| globals.default_retry)
                    .unwrap_or(DEFAULT_WORKFLOW_RETRY)
            }) as i32,
            loop_key: node.data.loop_key.clone(),
            latest_review: None,
            agent_name: node
                .data
                .agent_id
                .as_ref()
                .and_then(|agent_id| agent_name_by_id.get(agent_id).cloned())
                .or_else(|| node.data.agent_id.clone()),
            summary_text: None,
            content: None,
        })
        .collect();

    Ok(WorkflowCardProjection {
        execution_id: None,
        plan_id: plan.id.to_string(),
        revision_id: revision.id.to_string(),
        title: plan.title.clone(),
        goal: plan
            .summary_text
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| plan.title.clone()),
        state: WorkflowCardState::PreviewReady,
        execution_status: "preview".to_string(),
        stopped_by_user: false,
        error_message: None,
        completed_step_count: 0,
        total_step_count: parsed_plan.nodes.len(),
        result_summary: None,
        outputs: Vec::new(),
        agents: agent_views,
        steps: step_views,
        current_round: 0,
        loops: Vec::new(),
        pending_review: None,
        pending_reviews: Vec::new(),
        pending_input: None,
        iteration_history: Vec::new(),
        round_graphs: Vec::new(),
        plan: parsed_plan,
        started_at: None,
        completed_at: None,
        validation_errors: None,
        is_terminal: false,
        has_transcripts: None,
    })
}

async fn load_effective_agents_for_route(
    pool: &sqlx::SqlitePool,
    _session_id: Uuid,
    session_agents: &[ChatSessionAgent],
) -> Result<Vec<ChatAgent>, ApiError> {
    let mut agents = Vec::with_capacity(session_agents.len());
    for session_agent in session_agents {
        if let Some(mut agent) = ChatAgent::find_by_id(pool, session_agent.agent_id).await? {
            agent.name = session_agent.member_name.clone();
            agents.push(agent);
        }
    }
    Ok(agents)
}

pub async fn delete_message(
    State(deployment): State<DeploymentImpl>,
    Path(message_id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    let rows_affected = ChatMessage::delete(&deployment.db().pool, message_id).await?;
    if rows_affected == 0 {
        Err(ApiError::Database(sqlx::Error::RowNotFound))
    } else {
        Ok(ResponseJson(ApiResponse::success(())))
    }
}

/// Delete multiple messages at once
pub async fn delete_messages_batch(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Json(payload): Json<DeleteMessagesRequest>,
) -> Result<ResponseJson<ApiResponse<u64>>, ApiError> {
    if payload.message_ids.is_empty() {
        return Ok(ResponseJson(ApiResponse::success(0)));
    }

    let mut total_deleted: u64 = 0;
    for message_id in payload.message_ids {
        // Verify the message belongs to this session before deleting
        if let Some(message) = ChatMessage::find_by_id(&deployment.db().pool, message_id).await?
            && message.session_id == session.id
        {
            let rows = ChatMessage::delete(&deployment.db().pool, message_id).await?;
            total_deleted += rows;
        }
    }

    Ok(ResponseJson(ApiResponse::success(total_deleted)))
}

pub async fn resend_message(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Path((_session_id, message_id)): Path<(Uuid, Uuid)>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    let original = ChatMessage::find_by_id(&deployment.db().pool, message_id)
        .await?
        .ok_or(ApiError::Database(sqlx::Error::RowNotFound))?;

    if original.session_id != session.id {
        return Err(ApiError::Database(sqlx::Error::RowNotFound));
    }

    if original.sender_type != ChatSenderType::User {
        return Err(ApiError::BadRequest(
            "Only user messages can be resent.".to_string(),
        ));
    }

    let mut meta = original.meta.0.clone();
    if let Some(meta) = meta.as_object_mut() {
        meta.remove("client_message_id");
        meta.remove("opKey");
    }
    deployment
        .chat_runner()
        .persist_and_dispatch_message(
            &session,
            original.sender_type,
            original.sender_id,
            original.content.clone(),
            Some(meta),
            Uuid::new_v4(),
        )
        .await?;

    Ok(ResponseJson(ApiResponse::success(())))
}

#[cfg(test)]
mod tests {
    use super::{inject_workflow_card_summary_into_message_meta, normalize_chat_input_mode};

    #[tokio::test]
    async fn unfinished_free_chat_requires_ack_but_force_and_workflow_keep_dispatching() {
        use db::models::chat_message::ChatSenderType;

        use super::{acknowledges_free_chat, admit_free_chat, mark_free_chat_acknowledged};
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE chat_message_queue (session_id BLOB, status TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE inbox_items (id BLOB, project_id BLOB, session_id BLOB, kind TEXT, severity TEXT, title TEXT, body TEXT, source_type TEXT, source_id TEXT, dedupe_key TEXT, read_at TEXT, archived_at TEXT, created_at TEXT, updated_at TEXT)").execute(&pool).await.unwrap();
        let session = uuid::Uuid::new_v4();
        sqlx::query("INSERT INTO chat_message_queue VALUES (?1, 'running')")
            .bind(session)
            .execute(&pool)
            .await
            .unwrap();
        let free = serde_json::json!({"chat_input_mode": "free"});
        assert!(matches!(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), false).await,
            Err(crate::error::ApiError::NeedsAck(_))
        ));
        drop(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), true)
                .await
                .unwrap(),
        );
        let workflow = serde_json::json!({"chat_input_mode": "workflow"});
        assert!(
            admit_free_chat(
                &pool,
                session,
                &ChatSenderType::User,
                Some(&workflow),
                false
            )
            .await
            .unwrap()
            .is_none()
        );
        assert!(
            admit_free_chat(&pool, session, &ChatSenderType::Agent, Some(&free), false)
                .await
                .unwrap()
                .is_none()
        );
        sqlx::query("UPDATE chat_message_queue SET status = 'completed'")
            .execute(&pool)
            .await
            .unwrap();
        drop(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), false)
                .await
                .unwrap(),
        );

        // Result notices (a reply, a finished workflow) are news, not unfinished work.
        let insert_with = |id: uuid::Uuid, kind: &'static str| {
            sqlx::query("INSERT INTO inbox_items (id, session_id, kind, severity, title, source_type, dedupe_key, created_at, updated_at) VALUES (?1, ?2, ?3, 'info', 'x', 'chat_message', 'k' || hex(?1), datetime('now'), datetime('now'))")
                .bind(id)
                .bind(session)
                .bind(kind)
        };
        let insert = |kind: &'static str| insert_with(uuid::Uuid::new_v4(), kind);
        insert("chat_message").execute(&pool).await.unwrap();
        insert("workflow_execution_completed")
            .execute(&pool)
            .await
            .unwrap();
        drop(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), false)
                .await
                .unwrap(),
        );
        // A real leftover holds the send once; "dispatch anyway" clears it,
        // but only once that send is saved.
        let shown = uuid::Uuid::new_v4();
        insert_with(shown, "chat_agent_failed")
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), false).await,
            Err(crate::error::ApiError::NeedsAck(_))
        ));
        drop(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), true)
                .await
                .unwrap(),
        );
        assert!(matches!(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), false).await,
            Err(crate::error::ApiError::NeedsAck(_))
        ));
        assert!(acknowledges_free_chat(
            &ChatSenderType::User,
            Some(&free),
            true
        ));
        assert!(!acknowledges_free_chat(
            &ChatSenderType::User,
            Some(&free),
            false
        ));
        assert!(!acknowledges_free_chat(
            &ChatSenderType::Agent,
            Some(&free),
            true
        ));
        // A failure that arrives after the card was shown stays unread.
        let later = uuid::Uuid::new_v4();
        insert_with(later, "chat_agent_failed")
            .execute(&pool)
            .await
            .unwrap();
        mark_free_chat_acknowledged(&pool, session, &[shown]).await;
        let unread: Vec<(uuid::Uuid,)> = sqlx::query_as(
            "SELECT id FROM inbox_items WHERE read_at IS NULL AND kind = 'chat_agent_failed'",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(unread, vec![(later,)]);
        mark_free_chat_acknowledged(&pool, session, &[later]).await;
        drop(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), false)
                .await
                .unwrap(),
        );
        // A pending approval holds the send too, but "dispatch anyway" leaves
        // it unread: its own flow settles it.
        let approval = uuid::Uuid::new_v4();
        insert_with(approval, "executor_approval")
            .execute(&pool)
            .await
            .unwrap();
        mark_free_chat_acknowledged(&pool, session, &[approval]).await;
        let unread: (String,) =
            sqlx::query_as("SELECT kind FROM inbox_items WHERE read_at IS NULL AND kind NOT IN ('chat_message', 'workflow_execution_completed')")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(unread.0, "executor_approval");
        assert!(matches!(
            admit_free_chat(&pool, session, &ChatSenderType::User, Some(&free), false).await,
            Err(crate::error::ApiError::NeedsAck(_))
        ));
    }

    #[test]
    fn normalize_chat_input_mode_accepts_free_and_workflow() {
        assert_eq!(normalize_chat_input_mode("workflow"), Some("workflow"));
        assert_eq!(normalize_chat_input_mode(" workflow "), Some("workflow"));
        assert_eq!(normalize_chat_input_mode("free"), Some("free"));
        assert_eq!(normalize_chat_input_mode(""), None);
    }

    #[test]
    fn inject_summary_adds_placeholder_when_card_already_stripped() {
        let mut meta = serde_json::json!({
            "card_type": "workflow_execution"
        });
        inject_workflow_card_summary_into_message_meta(&mut meta);
        let summary = meta
            .get("workflow_card_summary")
            .expect("summary should exist");
        assert_eq!(summary["is_terminal"], false);
    }

    #[test]
    fn inject_summary_skips_when_summary_already_present() {
        let mut meta = serde_json::json!({
            "card_type": "workflow_execution",
            "workflow_card_summary": {
                "execution_id": "abc",
                "is_terminal": true
            }
        });
        inject_workflow_card_summary_into_message_meta(&mut meta);
        let summary = meta
            .get("workflow_card_summary")
            .expect("summary should exist");
        assert_eq!(summary["execution_id"], "abc");
    }

    #[test]
    fn inject_summary_skips_non_workflow_messages() {
        let mut meta = serde_json::json!({
            "card_type": "other_type",
            "workflow_card": {"some": "data"}
        });
        inject_workflow_card_summary_into_message_meta(&mut meta);
        assert!(
            meta.get("workflow_card").is_some(),
            "non-workflow card should be preserved"
        );
        assert!(meta.get("workflow_card_summary").is_none());
    }
}

#[cfg(test)]
mod message_page_tests {
    use super::*;

    fn member(
        name: &str,
        state: db::models::chat_session_agent::ChatSessionAgentState,
    ) -> ChatSessionAgent {
        ChatSessionAgent {
            id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            agent_id: Uuid::new_v4(),
            state,
            workspace_path: None,
            pty_session_key: None,
            agent_session_id: None,
            agent_message_id: None,
            project_member_id: None,
            member_name: name.to_string(),
            execution_config: sqlx::types::Json(Default::default()),
            allowed_skill_ids: sqlx::types::Json(Vec::new()),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }
    }

    fn held_reply(session_id: Uuid, target: Option<&str>) -> ChatMessage {
        let meta = match target {
            Some(target) => serde_json::json!({
                "handoff_held": { "reason": "user_message_during_run", "target": target }
            }),
            None => serde_json::json!({}),
        };
        ChatMessage {
            id: Uuid::new_v4(),
            session_id,
            sender_type: ChatSenderType::Agent,
            sender_id: None,
            sender_session_agent_id: None,
            content: "@antigravity please review".to_string(),
            client_op_key: None,
            mentions: sqlx::types::Json(vec!["antigravity".to_string()]),
            meta: sqlx::types::Json(meta),
            created_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn a_handoff_release_must_reach_exactly_the_held_target() {
        use db::models::chat_session_agent::ChatSessionAgentState;
        let session = Uuid::new_v4();
        let members = vec![
            member("antigravity", ChatSessionAgentState::Idle),
            member("claude", ChatSessionAgentState::Idle),
            member("codex", ChatSessionAgentState::Dead),
        ];
        let release = |mentions: serde_json::Value| serde_json::json!({ "handoff_release_of": Uuid::new_v4(), "mentions": mentions });
        let held = held_reply(session, Some("antigravity"));
        let check =
            |meta: serde_json::Value, held: Option<&ChatMessage>, members: &[ChatSessionAgent]| {
                handoff_release_problem(session, &meta, held, members)
            };

        assert_eq!(
            check(
                release(serde_json::json!(["@Antigravity"])),
                Some(&held),
                &members
            ),
            None
        );
        // Another live member, or the target plus someone else: refused.
        assert!(
            check(
                release(serde_json::json!(["claude"])),
                Some(&held),
                &members
            )
            .is_some()
        );
        assert!(
            check(
                release(serde_json::json!(["antigravity", "claude"])),
                Some(&held),
                &members
            )
            .is_some()
        );
        assert!(check(release(serde_json::json!([])), Some(&held), &members).is_some());
        // The target left the chat, or is dead.
        assert!(
            check(
                release(serde_json::json!(["antigravity"])),
                Some(&held),
                &members[1..]
            )
            .is_some()
        );
        let held_for_codex = held_reply(session, Some("codex"));
        assert!(
            check(
                release(serde_json::json!(["codex"])),
                Some(&held_for_codex),
                &members
            )
            .is_some()
        );
        // Not a held reply, from another chat, or missing.
        let plain = held_reply(session, None);
        assert!(
            check(
                release(serde_json::json!(["antigravity"])),
                Some(&plain),
                &members
            )
            .is_some()
        );
        let elsewhere = held_reply(Uuid::new_v4(), Some("antigravity"));
        assert!(
            check(
                release(serde_json::json!(["antigravity"])),
                Some(&elsewhere),
                &members
            )
            .is_some()
        );
        assert!(check(release(serde_json::json!(["antigravity"])), None, &members).is_some());
    }

    fn query(
        limit: Option<i64>,
        before: Option<Uuid>,
        since: Option<Uuid>,
    ) -> ChatMessagePageQuery {
        ChatMessagePageQuery {
            limit,
            before,
            since,
        }
    }

    #[test]
    fn message_page_reads_the_query() {
        let id = Uuid::new_v4();
        assert!(matches!(
            message_page(&query(None, None, None)).unwrap(),
            MessagePage::Latest {
                limit: MESSAGE_PAGE_DEFAULT
            }
        ));
        assert!(matches!(
            message_page(&query(Some(20), Some(id), None)).unwrap(),
            MessagePage::Before { cursor, limit: 20 } if cursor == id
        ));
        assert!(matches!(
            message_page(&query(None, None, Some(id))).unwrap(),
            MessagePage::Since { cursor } if cursor == id
        ));
        assert!(matches!(
            message_page(&query(None, Some(id), Some(id))),
            Err(ApiError::BadRequest(_))
        ));
    }

    #[test]
    fn message_page_keeps_the_limit_in_range() {
        assert!(matches!(
            message_page(&query(Some(0), None, None)).unwrap(),
            MessagePage::Latest { limit: 1 }
        ));
        assert!(matches!(
            message_page(&query(Some(10_000), None, None)).unwrap(),
            MessagePage::Latest {
                limit: MESSAGE_PAGE_MAX
            }
        ));
    }

    #[tokio::test]
    async fn web_archives_are_stored_as_text_and_other_files_unchanged() {
        use axum::body::Bytes;

        use super::{is_allowed_attachment, readable_attachment};

        assert!(is_allowed_attachment(
            "頁面.WebArchive",
            Some("application/x-webarchive")
        ));
        assert!(!is_allowed_attachment("a.zip", Some("application/zip")));

        let (name, mime, data) = readable_attachment(
            "a.txt".to_string(),
            Some("text/plain".to_string()),
            Bytes::from_static(b"same"),
        )
        .await
        .unwrap();
        assert_eq!(
            (name.as_str(), mime.as_deref(), &data[..]),
            ("a.txt", Some("text/plain"), &b"same"[..])
        );

        // {WebMainResource: {WebResourceData: "<p>hi</p>"}}
        let mut archive = b"bplist00".to_vec();
        let mut offsets = Vec::new();
        for object in [
            &b"\xD1\x01\x02"[..],
            b"\x5F\x10\x0FWebMainResource",
            b"\xD1\x03\x04",
            b"\x5F\x10\x0FWebResourceData",
            b"\x49<p>hi</p>",
        ] {
            offsets.push(archive.len() as u8);
            archive.extend_from_slice(object);
        }
        let table = archive.len() as u64;
        archive.extend(offsets);
        archive.extend([0, 0, 0, 0, 0, 0, 1, 1]);
        for value in [5, 0, table] {
            archive.extend(value.to_be_bytes());
        }
        let (name, mime, data) =
            readable_attachment("頁面.webarchive".to_string(), None, Bytes::from(archive))
                .await
                .unwrap();
        assert_eq!(
            (name.as_str(), mime.as_deref(), &data[..]),
            ("頁面.webarchive.md", Some("text/markdown"), &b"hi\n"[..])
        );

        assert!(matches!(
            readable_attachment(
                "bad.webarchive".to_string(),
                None,
                Bytes::from_static(b"bad")
            )
            .await,
            Err(crate::error::ApiError::BadRequest(_))
        ));
    }
}
