use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use async_trait::async_trait;
use chrono::{TimeDelta, Utc};
use dashmap::{DashMap, mapref::entry::Entry};
use db::{
    DBService,
    models::{
        chat_audit_event::{ChatAuditEvent, ChatAuditKind, NewChatAuditEvent},
        chat_executor_approval_request::{
            ChatExecutorApprovalOption, ChatExecutorApprovalRequest, ChatExecutorApprovalStatus,
            CreateChatExecutorApprovalRequest,
        },
        chat_session_agent::ChatSessionAgentState,
    },
};
use executors::approvals::{
    ExecutorApprovalError, ExecutorApprovalOption, ExecutorApprovalRequest, ExecutorApprovalService,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;
use utils::{
    approvals::{ApprovalRequest, ApprovalStatus},
    msg_store::SESSION_INACTIVITY_TIMEOUT,
};
use uuid::Uuid;

use super::{memory, policy};
use crate::services::inbox::InboxService;

const APPROVAL_TIMEOUT: Duration = SESSION_INACTIVITY_TIMEOUT;
const MAX_DISPLAY_INPUT_BYTES: usize = 16 * 1024;

static WAITERS: LazyLock<DashMap<Uuid, oneshot::Sender<String>>> = LazyLock::new(DashMap::new);
static EVENTS: LazyLock<DashMap<Uuid, broadcast::Sender<ExecutorApprovalEvent>>> =
    LazyLock::new(DashMap::new);

#[derive(Debug, Clone)]
pub struct ExecutorApprovalScope {
    pub project_id: Option<Uuid>,
    pub session_id: Uuid,
    pub session_agent_id: Uuid,
    pub run_id: Uuid,
    pub runner: String,
    pub workflow_execution_id: Option<Uuid>,
    pub workflow_step_id: Option<Uuid>,
    /// Project folder the agent works in; used to judge whether a call is dangerous.
    pub workspace_root: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExecutorApprovalEvent {
    ExecutorApprovalRequested {
        session_id: Uuid,
        request_id: Uuid,
        session_agent_id: Uuid,
        request: ChatExecutorApprovalRequest,
    },
    ExecutorApprovalResolved {
        session_id: Uuid,
        request_id: Uuid,
        session_agent_id: Uuid,
        request: ChatExecutorApprovalRequest,
    },
    ExecutorApprovalCancelled {
        session_id: Uuid,
        request_id: Uuid,
        session_agent_id: Uuid,
        request: ChatExecutorApprovalRequest,
    },
    ExecutorApprovalExpired {
        session_id: Uuid,
        request_id: Uuid,
        session_agent_id: Uuid,
        request: ChatExecutorApprovalRequest,
    },
}

/// How a call can be remembered, worked out before asking.
struct Remembered {
    candidate: memory::Candidate,
    agent_id: Uuid,
    /// The agent's one-time allow, sent back for a remembered choice too.
    allow_option_id: String,
}

#[derive(Clone)]
pub struct ExecutorApprovalBridge {
    db: DBService,
    scope: ExecutorApprovalScope,
}

impl ExecutorApprovalBridge {
    pub fn new(db: DBService, scope: ExecutorApprovalScope) -> Arc<Self> {
        Arc::new(Self { db, scope })
    }

    pub fn subscribe(session_id: Uuid) -> broadcast::Receiver<ExecutorApprovalEvent> {
        event_sender(session_id).subscribe()
    }

    pub async fn list_pending(
        pool: &sqlx::SqlitePool,
        session_id: Uuid,
    ) -> Result<Vec<ChatExecutorApprovalRequest>, sqlx::Error> {
        ChatExecutorApprovalRequest::list_pending(pool, session_id).await
    }

    pub async fn resolve(
        pool: &sqlx::SqlitePool,
        session_id: Uuid,
        request_id: Uuid,
        option_id: &str,
        processed_by: &str,
    ) -> Result<Option<ChatExecutorApprovalRequest>, sqlx::Error> {
        let resolved = ChatExecutorApprovalRequest::select(
            pool,
            session_id,
            request_id,
            option_id,
            processed_by,
        )
        .await?;
        if let Some(request) = &resolved {
            let choice = request
                .options
                .0
                .iter()
                .find(|option| option.option_id == option_id)
                .map(|option| option.label.clone())
                .unwrap_or_else(|| option_id.to_string());
            let _ = ChatAuditEvent::record(
                pool,
                NewChatAuditEvent {
                    session_id: request.session_id,
                    session_agent_id: Some(request.session_agent_id),
                    run_id: Some(request.run_id),
                    kind: ChatAuditKind::ApprovalResolved,
                    dangerous: request.risk.as_ref().is_some_and(|risk| risk.dangerous),
                    summary: format!(
                        "{choice}: {}",
                        audit_summary(&request.tool_name, &request.display_input.0)
                    ),
                    detail: serde_json::json!({
                        "option_id": option_id,
                        "processed_by": processed_by,
                    }),
                },
            )
            .await;
            if let Some((_, waiter)) = WAITERS.remove(&request.id) {
                let _ = waiter.send(option_id.to_string());
            }
            restore_agent_if_no_pending(pool, request.session_agent_id).await?;
            InboxService::new()
                .resolve_executor_approval(pool, request.id)
                .await;
            emit(
                request.session_id,
                ExecutorApprovalEvent::ExecutorApprovalResolved {
                    session_id: request.session_id,
                    request_id: request.id,
                    session_agent_id: request.session_agent_id,
                    request: request.clone(),
                },
            );
        }
        Ok(resolved)
    }

    pub async fn expire_orphaned(pool: &sqlx::SqlitePool) -> Result<u64, sqlx::Error> {
        let expired = ChatExecutorApprovalRequest::expire_orphaned(pool).await?;
        for request in &expired {
            WAITERS.remove(&request.id);
            sqlx::query(
                "UPDATE chat_session_agents SET state = 'idle', \
                 updated_at = datetime('now', 'subsec') \
                 WHERE id = ?1 AND state = ?2",
            )
            .bind(request.session_agent_id)
            .bind(ChatSessionAgentState::WaitingApproval)
            .execute(pool)
            .await?;
            InboxService::new()
                .resolve_executor_approval(pool, request.id)
                .await;
            emit(
                request.session_id,
                ExecutorApprovalEvent::ExecutorApprovalExpired {
                    session_id: request.session_id,
                    request_id: request.id,
                    session_agent_id: request.session_agent_id,
                    request: request.clone(),
                },
            );
        }
        Ok(expired.len() as u64)
    }

    pub async fn cancel_for_run(pool: &sqlx::SqlitePool, run_id: Uuid) -> Result<u64, sqlx::Error> {
        let ids = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM chat_executor_approval_requests \
             WHERE run_id = ?1 AND status = 'pending'",
        )
        .bind(run_id)
        .fetch_all(pool)
        .await?;
        let mut count = 0;
        for id in ids {
            if finish_request(pool, id, ChatExecutorApprovalStatus::Cancelled)
                .await?
                .is_some()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    pub async fn cancel_for_session(
        pool: &sqlx::SqlitePool,
        session_id: Uuid,
    ) -> Result<u64, sqlx::Error> {
        let ids = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM chat_executor_approval_requests \
             WHERE session_id = ?1 AND status = 'pending'",
        )
        .bind(session_id)
        .fetch_all(pool)
        .await?;
        let mut count = 0;
        for id in ids {
            if finish_request(pool, id, ChatExecutorApprovalStatus::Cancelled)
                .await?
                .is_some()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    pub async fn cancel_for_session_agent(
        pool: &sqlx::SqlitePool,
        session_agent_id: Uuid,
    ) -> Result<u64, sqlx::Error> {
        let ids = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM chat_executor_approval_requests \
             WHERE session_agent_id = ?1 AND status = 'pending'",
        )
        .bind(session_agent_id)
        .fetch_all(pool)
        .await?;
        let mut count = 0;
        for id in ids {
            if finish_request(pool, id, ChatExecutorApprovalStatus::Cancelled)
                .await?
                .is_some()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    async fn evaluate_policy_block(&self, request: &ExecutorApprovalRequest) -> Option<String> {
        let rules = policy::load_rules_for_scope(
            &self.db.pool,
            self.scope.project_id,
            self.scope.workspace_root.as_deref(),
        )
        .await;
        if rules.is_empty() {
            return None;
        }
        let normalized = normalize_display_input(request.tool_input.clone());
        let matched = policy::find_matching_rule(&rules, &request.tool_name, &normalized)?;
        let reason = policy::format_block_reason(matched);
        let _ = db::models::project_deny_rule::ProjectDenyRule::mark_hit(&self.db.pool, matched.id)
            .await;
        let input = sanitize_display_input(request.tool_input.clone());
        let _ = ChatAuditEvent::record(
            &self.db.pool,
            NewChatAuditEvent {
                session_id: self.scope.session_id,
                session_agent_id: Some(self.scope.session_agent_id),
                run_id: Some(self.scope.run_id),
                kind: ChatAuditKind::ApprovalResolved,
                dangerous: true,
                summary: format!(
                    "Blocked by rule ({}): {}",
                    matched.name,
                    audit_summary(&request.tool_name, &input)
                ),
                detail: serde_json::json!({
                    "runner": self.scope.runner,
                    "tool_name": request.tool_name,
                    "input": input,
                    "rule_id": matched.id,
                    "rule_name": matched.name,
                    "pattern": matched.pattern,
                    "match_kind": matched.match_kind,
                    "reason": reason,
                    "blocked_by_policy": true,
                }),
            },
        )
        .await;
        Some(reason)
    }

    async fn request_and_wait(
        &self,
        mut request: ExecutorApprovalRequest,
        cancel: CancellationToken,
    ) -> Result<String, ExecutorApprovalError> {
        if let Some(reason) = self.evaluate_policy_block(&request).await {
            return Err(ExecutorApprovalError::BlockedByPolicy { reason });
        }
        if request.options.is_empty() {
            return Err(ExecutorApprovalError::Cancelled);
        }
        // Judge the same command the card shows and a rule would match, wherever
        // the agent put it (top level, metadata, ACP raw input, argv array).
        let risk = super::risk::assess(
            &request.tool_name,
            &normalize_display_input(request.tool_input.clone()),
            self.scope.workspace_root.as_deref(),
        );
        let remembered = if risk.dangerous {
            None
        } else {
            self.remembered_choice(&request).await
        };
        if let Some(remembered) = &remembered {
            if let Some(rule) = memory::matching_rule(
                &self.db.pool,
                remembered.agent_id,
                &self.scope.runner,
                self.scope.session_id,
                self.scope.workspace_root.as_deref(),
                &remembered.candidate,
            )
            .await
            {
                self.record_remembered_allow(&request, &rule).await;
                return Ok(remembered.allow_option_id.clone());
            }
            request.options = memory::offered_options(&request.options, &remembered.candidate);
        } else {
            // An agent's own "always allow" lives in its cache, out of reach of
            // revoking; OneBrain's remembered choices replace it.
            request.options = memory::without_native_always(&request.options);
        }
        let selected = self.ask(request, risk, cancel).await?;
        match &remembered {
            Some(remembered) => Ok(self.settle(remembered, selected).await),
            None => Ok(selected),
        }
    }

    /// How this call could be remembered, when it can be: the agent offers
    /// a one-time allow to answer with, and the call has a command or path.
    async fn remembered_choice(&self, request: &ExecutorApprovalRequest) -> Option<Remembered> {
        let allow_option_id = request
            .options
            .iter()
            .find(|option| option.kind == "allow_once")?
            .option_id
            .clone();
        // Only the call's own command field: a display hint such as an
        // OpenCode permission pattern may not be everything that runs.
        let command = direct_command(&request.tool_input);
        let candidate = memory::candidate(
            &request.tool_name,
            command.as_deref(),
            &request.tool_input,
            self.scope.workspace_root.as_deref(),
        )?;
        let agent_id =
            sqlx::query_scalar::<_, Uuid>("SELECT agent_id FROM chat_session_agents WHERE id = ?1")
                .bind(self.scope.session_agent_id)
                .fetch_optional(&self.db.pool)
                .await
                .ok()
                .flatten()?;
        Some(Remembered {
            candidate,
            agent_id,
            allow_option_id,
        })
    }

    /// A remembered rule let this call through: log it like a decision.
    async fn record_remembered_allow(
        &self,
        request: &ExecutorApprovalRequest,
        rule: &db::models::approval_rule::ApprovalRule,
    ) {
        let _ = db::models::approval_rule::ApprovalRule::mark_used(&self.db.pool, rule.id).await;
        let input = sanitize_display_input(request.tool_input.clone());
        let _ = ChatAuditEvent::record(
            &self.db.pool,
            NewChatAuditEvent {
                session_id: self.scope.session_id,
                session_agent_id: Some(self.scope.session_agent_id),
                run_id: Some(self.scope.run_id),
                kind: ChatAuditKind::ApprovalResolved,
                dangerous: false,
                summary: format!("Remembered: {}", audit_summary(&request.tool_name, &input)),
                detail: serde_json::json!({
                    "runner": self.scope.runner,
                    "tool_name": request.tool_name,
                    "input": input,
                    "rule_id": rule.id,
                    "rule_scope": rule.scope,
                    "auto_allowed": true,
                }),
            },
        )
        .await;
    }

    /// Store a rule when the person chose to remember, and answer the agent
    /// with its one-time allow either way.
    async fn settle(&self, remembered: &Remembered, selected: String) -> String {
        let Some(scope) = memory::remembered_scope(&selected) else {
            return selected;
        };
        if let Some(rule) = memory::new_rule(
            scope,
            &remembered.candidate,
            remembered.agent_id,
            &self.scope.runner,
            self.scope.session_id,
            self.scope.workspace_root.as_deref(),
        ) && let Err(err) =
            db::models::approval_rule::ApprovalRule::remember(&self.db.pool, rule).await
        {
            tracing::warn!("failed to remember approval: {err}");
        }
        remembered.allow_option_id.clone()
    }

    async fn ask(
        &self,
        request: ExecutorApprovalRequest,
        risk: super::risk::ApprovalRisk,
        cancel: CancellationToken,
    ) -> Result<String, ExecutorApprovalError> {
        let expires_at = Utc::now()
            + TimeDelta::from_std(APPROVAL_TIMEOUT)
                .map_err(ExecutorApprovalError::request_failed)?;
        // A dangerous call is asked every time: drop "always allow" choices.
        let options: Vec<_> = if risk.dangerous {
            let kept: Vec<_> = request
                .options
                .iter()
                .filter(|option| !option.kind.contains("always"))
                .cloned()
                .collect();
            if kept.is_empty() {
                request.options.clone()
            } else {
                kept
            }
        } else {
            request.options.clone()
        };
        let row = ChatExecutorApprovalRequest::create_or_find(
            &self.db.pool,
            &CreateChatExecutorApprovalRequest {
                session_id: self.scope.session_id,
                session_agent_id: self.scope.session_agent_id,
                run_id: self.scope.run_id,
                workflow_execution_id: self.scope.workflow_execution_id,
                workflow_step_id: self.scope.workflow_step_id,
                runner: self.scope.runner.clone(),
                tool_call_id: request.tool_call_id,
                tool_name: request.tool_name,
                display_input: sanitize_display_input(request.tool_input),
                options: options
                    .into_iter()
                    .map(|option| ChatExecutorApprovalOption {
                        option_id: option.option_id,
                        kind: option.kind,
                        label: option.label,
                    })
                    .collect(),
                expires_at,
                risk: risk.dangerous.then_some(risk),
            },
            Uuid::new_v4(),
        )
        .await
        .map_err(ExecutorApprovalError::request_failed)?;

        match row.status {
            ChatExecutorApprovalStatus::Selected => {
                return row
                    .selected_option_id
                    .ok_or(ExecutorApprovalError::Cancelled);
            }
            ChatExecutorApprovalStatus::Cancelled | ChatExecutorApprovalStatus::Expired => {
                return Err(ExecutorApprovalError::Cancelled);
            }
            ChatExecutorApprovalStatus::Pending => {}
        }

        let _ = ChatAuditEvent::record(
            &self.db.pool,
            NewChatAuditEvent {
                session_id: row.session_id,
                session_agent_id: Some(row.session_agent_id),
                run_id: Some(row.run_id),
                kind: ChatAuditKind::ApprovalRequested,
                dangerous: row.risk.as_ref().is_some_and(|risk| risk.dangerous),
                summary: audit_summary(&row.tool_name, &row.display_input.0),
                detail: serde_json::json!({
                    "runner": row.runner,
                    "tool_name": row.tool_name,
                    "input": row.display_input.0,
                    "reasons": row.risk.as_ref().map(|risk| risk.reasons.clone()).unwrap_or_default(),
                }),
            },
        )
        .await;

        InboxService::new()
            .notify_executor_approval_requested(
                &self.db.pool,
                &ApprovalRequest {
                    id: row.id.to_string(),
                    tool_name: row.tool_name.clone(),
                    tool_input: row.display_input.0.clone(),
                    tool_call_id: row.tool_call_id.clone(),
                    execution_process_id: row.run_id,
                    created_at: row.created_at,
                    timeout_at: row.expires_at,
                },
            )
            .await;

        let (tx, rx) = oneshot::channel();
        match WAITERS.entry(row.id) {
            Entry::Vacant(entry) => {
                entry.insert(tx);
            }
            Entry::Occupied(_) => {
                return Err(ExecutorApprovalError::RequestFailed(
                    "duplicate pending approval waiter".to_string(),
                ));
            }
        }
        mark_agent_waiting(&self.db.pool, row.session_agent_id, row.id)
            .await
            .map_err(ExecutorApprovalError::request_failed)?;
        let current = ChatExecutorApprovalRequest::find_by_id(&self.db.pool, row.id)
            .await
            .map_err(ExecutorApprovalError::request_failed)?
            .ok_or_else(|| {
                ExecutorApprovalError::RequestFailed(
                    "approval request disappeared after waiter registration".to_string(),
                )
            })?;
        match current.status {
            ChatExecutorApprovalStatus::Selected => {
                WAITERS.remove(&row.id);
                InboxService::new()
                    .resolve_executor_approval(&self.db.pool, row.id)
                    .await;
                return current
                    .selected_option_id
                    .ok_or(ExecutorApprovalError::Cancelled);
            }
            ChatExecutorApprovalStatus::Cancelled | ChatExecutorApprovalStatus::Expired => {
                WAITERS.remove(&row.id);
                InboxService::new()
                    .resolve_executor_approval(&self.db.pool, row.id)
                    .await;
                return Err(ExecutorApprovalError::Cancelled);
            }
            ChatExecutorApprovalStatus::Pending => {}
        }
        if let Some(_waiter) = WAITERS.get(&row.id) {
            emit(
                row.session_id,
                ExecutorApprovalEvent::ExecutorApprovalRequested {
                    session_id: row.session_id,
                    request_id: row.id,
                    session_agent_id: row.session_agent_id,
                    request: row.clone(),
                },
            );
        }

        let pool = self.db.pool.clone();
        let request_id = row.id;
        tokio::spawn(async move {
            tokio::time::sleep(APPROVAL_TIMEOUT).await;
            let _ = finish_request(&pool, request_id, ChatExecutorApprovalStatus::Expired).await;
        });

        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = finish_request(
                    &self.db.pool,
                    row.id,
                    ChatExecutorApprovalStatus::Cancelled,
                ).await;
                Err(ExecutorApprovalError::Cancelled)
            }
            selected = rx => selected.map_err(|_| ExecutorApprovalError::Cancelled),
        }
    }
}

#[async_trait]
impl ExecutorApprovalService for ExecutorApprovalBridge {
    async fn check_policy_block(&self, request: &ExecutorApprovalRequest) -> Option<String> {
        self.evaluate_policy_block(request).await
    }

    async fn request_tool_approval(
        &self,
        tool_name: &str,
        tool_input: Value,
        tool_call_id: &str,
        cancel: CancellationToken,
    ) -> Result<ApprovalStatus, ExecutorApprovalError> {
        let selected = match self
            .request_and_wait(
                ExecutorApprovalRequest {
                    tool_name: tool_name.to_string(),
                    tool_input,
                    tool_call_id: tool_call_id.to_string(),
                    options: vec![
                        ExecutorApprovalOption {
                            option_id: "approve".to_string(),
                            kind: "allow_once".to_string(),
                            label: "Approve".to_string(),
                        },
                        ExecutorApprovalOption {
                            option_id: "deny".to_string(),
                            kind: "reject_once".to_string(),
                            label: "Deny".to_string(),
                        },
                    ],
                },
                cancel,
            )
            .await
        {
            Ok(selected) => selected,
            Err(ExecutorApprovalError::BlockedByPolicy { reason }) => {
                return Ok(ApprovalStatus::Denied {
                    reason: Some(reason),
                });
            }
            Err(err) => return Err(err),
        };
        Ok(if selected == "approve" {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Denied { reason: None }
        })
    }

    async fn request_acp_tool_approval(
        &self,
        request: ExecutorApprovalRequest,
        cancel: CancellationToken,
    ) -> Result<String, ExecutorApprovalError> {
        self.request_and_wait(request, cancel).await
    }
}

fn event_sender(session_id: Uuid) -> broadcast::Sender<ExecutorApprovalEvent> {
    EVENTS
        .entry(session_id)
        .or_insert_with(|| broadcast::channel(128).0)
        .clone()
}

fn emit(session_id: Uuid, event: ExecutorApprovalEvent) {
    let _ = event_sender(session_id).send(event);
}

async fn finish_request(
    pool: &sqlx::SqlitePool,
    id: Uuid,
    status: ChatExecutorApprovalStatus,
) -> Result<Option<ChatExecutorApprovalRequest>, sqlx::Error> {
    let finished = ChatExecutorApprovalRequest::finish_pending(pool, id, status).await?;
    if let Some(request) = &finished {
        WAITERS.remove(&request.id);
        restore_agent_if_no_pending(pool, request.session_agent_id).await?;
        InboxService::new()
            .resolve_executor_approval(pool, request.id)
            .await;
        let event = match status {
            ChatExecutorApprovalStatus::Cancelled => {
                ExecutorApprovalEvent::ExecutorApprovalCancelled {
                    session_id: request.session_id,
                    request_id: request.id,
                    session_agent_id: request.session_agent_id,
                    request: request.clone(),
                }
            }
            ChatExecutorApprovalStatus::Expired => ExecutorApprovalEvent::ExecutorApprovalExpired {
                session_id: request.session_id,
                request_id: request.id,
                session_agent_id: request.session_agent_id,
                request: request.clone(),
            },
            _ => unreachable!("finish_request only accepts terminal non-selected states"),
        };
        emit(request.session_id, event);
    }
    Ok(finished)
}

async fn mark_agent_waiting(
    pool: &sqlx::SqlitePool,
    session_agent_id: Uuid,
    request_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE chat_session_agents SET state = 'waitingapproval', \
         updated_at = datetime('now', 'subsec') \
         WHERE id = ?1 AND state = 'running' \
           AND EXISTS (
             SELECT 1 FROM chat_executor_approval_requests \
             WHERE id = ?2 AND status = 'pending'
           )",
    )
    .bind(session_agent_id)
    .bind(request_id)
    .execute(pool)
    .await?;
    Ok(())
}

async fn restore_agent_if_no_pending(
    pool: &sqlx::SqlitePool,
    session_agent_id: Uuid,
) -> Result<(), sqlx::Error> {
    let count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM chat_executor_approval_requests \
         WHERE session_agent_id = ?1 AND status = 'pending'",
    )
    .bind(session_agent_id)
    .fetch_one(pool)
    .await?;
    if count == 0 {
        sqlx::query(
            "UPDATE chat_session_agents SET state = 'running', \
             updated_at = datetime('now', 'subsec') \
             WHERE id = ?1 AND state = ?2",
        )
        .bind(session_agent_id)
        .bind(ChatSessionAgentState::WaitingApproval)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// The command of a tool call, for display. A string, or an argv array such
/// as Codex's `["bash", "-lc", "..."]`, joined back into one shell line.
fn display_input_command(value: &Value) -> Option<String> {
    direct_command(value).or_else(|| {
        let permission = value
            .pointer("/permission")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)?;
        let command = if matches!(
            permission.as_str(),
            "bash" | "shell" | "command" | "execute"
        ) {
            value.pointer("/patterns/0").and_then(Value::as_str)
        } else {
            None
        };
        command
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .map(str::to_string)
    })
}

/// The command from the call's own command field, wherever the agent puts it.
fn direct_command(value: &Value) -> Option<String> {
    let as_command = |command: &Value| -> Option<String> {
        let text = match command {
            Value::String(text) => text.clone(),
            Value::Array(parts) => {
                let words: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
                if words.len() != parts.len() {
                    return None;
                }
                shlex::try_join(words.iter().copied()).unwrap_or_else(|_| words.join(" "))
            }
            _ => return None,
        };
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    };
    [
        "/command",
        "/metadata/command",
        "/tool_call/rawInput/command",
        "/tool_call/raw_input/command",
        "/toolCall/rawInput/command",
        "/toolCall/raw_input/command",
        "/tool_call/command",
        "/toolCall/command",
    ]
    .into_iter()
    .find_map(|pointer| value.pointer(pointer).and_then(as_command))
}

fn normalize_display_input(mut value: Value) -> Value {
    let command = display_input_command(&value);
    if let (Value::Object(fields), Some(command)) = (&mut value, command) {
        fields.insert("command".to_string(), Value::String(command));
    }
    value
}

/// Short, human-readable line for the activity log.
fn audit_summary(tool_name: &str, input: &Value) -> String {
    let detail = input
        .get("command")
        .map(|command| match command {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
        .or_else(|| {
            ["file_path", "path", "notebook_path", "url"]
                .iter()
                .find_map(|key| input.get(*key).and_then(Value::as_str).map(str::to_string))
        });
    let mut line = match detail {
        Some(detail) => format!("{tool_name}: {detail}"),
        None => tool_name.to_string(),
    };
    if line.chars().count() > 200 {
        line = line.chars().take(199).collect::<String>() + "…";
    }
    line
}

fn sanitize_display_input(value: Value) -> Value {
    fn redact(value: Value) -> Value {
        match value {
            Value::Object(values) => Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| {
                        let normalized = key.to_ascii_lowercase();
                        let sensitive = [
                            "token",
                            "authorization",
                            "password",
                            "secret",
                            "api_key",
                            "headers",
                            "env",
                        ]
                        .iter()
                        .any(|needle| normalized.contains(needle));
                        (
                            key,
                            if sensitive {
                                Value::String("[REDACTED]".into())
                            } else {
                                redact(value)
                            },
                        )
                    })
                    .collect(),
            ),
            Value::Array(values) => Value::Array(values.into_iter().map(redact).collect()),
            other => other,
        }
    }
    let redacted = redact(normalize_display_input(value));
    let encoded = serde_json::to_vec(&redacted).unwrap_or_default();
    if encoded.len() <= MAX_DISPLAY_INPUT_BYTES {
        redacted
    } else if let Some(command) = display_input_command(&redacted) {
        let command_only = serde_json::json!({
            "command": command,
            "details_truncated": true,
        });
        if serde_json::to_vec(&command_only)
            .is_ok_and(|encoded| encoded.len() <= MAX_DISPLAY_INPUT_BYTES)
        {
            command_only
        } else {
            Value::String("[TRUNCATED]".to_string())
        }
    } else {
        Value::String("[TRUNCATED]".to_string())
    }
}

#[cfg(test)]
mod approval_flow_tests {
    use db::models::{
        chat_executor_approval_request::ChatExecutorApprovalStatus,
        chat_session_agent::{ChatSessionAgent, ChatSessionAgentState},
    };
    use executors::approvals::{
        ExecutorApprovalOption, ExecutorApprovalRequest, ExecutorApprovalService,
    };
    use serde_json::json;
    use sqlx::sqlite::SqlitePoolOptions;
    use tokio::time::{Duration, sleep};

    use super::*;

    async fn setup_bridge() -> (DBService, ExecutorApprovalScope) {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect approval test database");
        sqlx::migrate!("../db/migrations")
            .run(&pool)
            .await
            .expect("run approval test migrations");

        let session_id = Uuid::new_v4();
        let agent_id = Uuid::new_v4();
        let session_agent_id = Uuid::new_v4();
        let run_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, status) VALUES (?1, 'approval test', 'active')",
        )
        .bind(session_id)
        .execute(&pool)
        .await
        .expect("insert session");
        sqlx::query(
            "INSERT INTO chat_agents (id, name, runner_type) VALUES (?1, 'Qwen', 'QWEN_CODE')",
        )
        .bind(agent_id)
        .execute(&pool)
        .await
        .expect("insert agent");
        sqlx::query(
            "INSERT INTO chat_session_agents (id, session_id, agent_id, state) \
             VALUES (?1, ?2, ?3, 'running')",
        )
        .bind(session_agent_id)
        .bind(session_id)
        .bind(agent_id)
        .execute(&pool)
        .await
        .expect("insert session agent");
        sqlx::query(
            "INSERT INTO chat_runs (id, session_id, session_agent_id, run_index, run_dir) \
             VALUES (?1, ?2, ?3, 1, '/tmp/qwen-approval-test')",
        )
        .bind(run_id)
        .bind(session_id)
        .bind(session_agent_id)
        .execute(&pool)
        .await
        .expect("insert chat run");

        (
            DBService { pool },
            ExecutorApprovalScope {
                project_id: None,
                session_id,
                session_agent_id,
                run_id,
                runner: "QWEN_CODE".to_string(),
                workflow_execution_id: None,
                workflow_step_id: None,
                workspace_root: None,
            },
        )
    }

    async fn resolve_and_wait(option_id: &str) {
        let (db, scope) = setup_bridge().await;
        let bridge = ExecutorApprovalBridge::new(db.clone(), scope.clone());
        let waiter_option_id = option_id.to_string();
        let waiter = tokio::spawn(async move {
            bridge
                .request_acp_tool_approval(
                    ExecutorApprovalRequest {
                        tool_name: "write_file".to_string(),
                        tool_input: json!({"path": "approval.txt"}),
                        tool_call_id: format!("tool-{waiter_option_id}"),
                        options: vec![
                            ExecutorApprovalOption {
                                option_id: "proceed_once".to_string(),
                                kind: "allow_once".to_string(),
                                label: "Proceed once".to_string(),
                            },
                            ExecutorApprovalOption {
                                option_id: "cancel".to_string(),
                                kind: "reject_once".to_string(),
                                label: "Cancel".to_string(),
                            },
                        ],
                    },
                    CancellationToken::new(),
                )
                .await
        });

        let (request, waiting_agent) = loop {
            let pending = ExecutorApprovalBridge::list_pending(&db.pool, scope.session_id)
                .await
                .expect("list pending approvals");
            let waiting_agent = ChatSessionAgent::find_by_id(&db.pool, scope.session_agent_id)
                .await
                .expect("load waiting agent")
                .expect("waiting agent exists");
            if let Some(request) = pending.into_iter().next()
                && waiting_agent.state == ChatSessionAgentState::WaitingApproval
            {
                break (request, waiting_agent);
            }
            sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(waiting_agent.state, ChatSessionAgentState::WaitingApproval);

        let selected = ExecutorApprovalBridge::resolve(
            &db.pool,
            scope.session_id,
            request.id,
            option_id,
            "test-user",
        )
        .await
        .expect("resolve approval")
        .expect("pending approval selected");
        assert_eq!(selected.status, ChatExecutorApprovalStatus::Selected);
        assert_eq!(selected.selected_option_id.as_deref(), Some(option_id));
        assert_eq!(
            waiter
                .await
                .expect("join approval waiter")
                .expect("waiter result"),
            option_id
        );

        let restored_agent = ChatSessionAgent::find_by_id(&db.pool, scope.session_agent_id)
            .await
            .expect("load restored agent")
            .expect("restored agent exists");
        assert_eq!(restored_agent.state, ChatSessionAgentState::Running);
    }

    #[tokio::test]
    async fn reject_selection_wakes_waiter_and_restores_agent() {
        resolve_and_wait("cancel").await;
    }

    #[tokio::test]
    async fn allow_selection_wakes_waiter_and_restores_agent() {
        resolve_and_wait("proceed_once").await;
    }

    fn command_request(command: &str, call: &str) -> ExecutorApprovalRequest {
        ExecutorApprovalRequest {
            tool_name: "bash".to_string(),
            tool_input: json!({"command": command}),
            tool_call_id: call.to_string(),
            options: vec![
                ExecutorApprovalOption {
                    option_id: "once".to_string(),
                    kind: "allow_once".to_string(),
                    label: "Allow".to_string(),
                },
                ExecutorApprovalOption {
                    option_id: "always".to_string(),
                    kind: "allow_always".to_string(),
                    label: "Always".to_string(),
                },
                ExecutorApprovalOption {
                    option_id: "deny".to_string(),
                    kind: "reject_once".to_string(),
                    label: "Deny".to_string(),
                },
            ],
        }
    }

    async fn next_pending(db: &DBService, session_id: Uuid) -> ChatExecutorApprovalRequest {
        loop {
            let pending = ExecutorApprovalBridge::list_pending(&db.pool, session_id)
                .await
                .expect("list pending approvals");
            if let Some(request) = pending.into_iter().next() {
                return request;
            }
            sleep(Duration::from_millis(10)).await;
        }
    }

    async fn offered_kinds(input: serde_json::Value, call: &str) -> (Vec<String>, bool) {
        let (db, scope) = setup_bridge().await;
        let bridge = ExecutorApprovalBridge::new(db.clone(), scope.clone());
        let mut request = command_request("unused", call);
        request.tool_input = input;
        let asking = tokio::spawn(async move {
            bridge
                .request_acp_tool_approval(request, CancellationToken::new())
                .await
        });
        let pending = next_pending(&db, scope.session_id).await;
        asking.abort();
        let kinds = pending
            .options
            .0
            .iter()
            .map(|option| option.kind.clone())
            .collect();
        let dangerous = pending.risk.as_ref().is_some_and(|risk| risk.dangerous);
        (kinds, dangerous)
    }

    #[tokio::test]
    async fn the_risk_check_reads_the_command_wherever_the_agent_put_it() {
        // An OpenCode-style metadata command is judged like a top-level one,
        // so a dangerous call gets no remembered choice.
        let (kinds, dangerous) =
            offered_kinds(json!({"metadata": {"command": "shutdown -h now"}}), "meta").await;
        assert!(dangerous);
        assert_eq!(kinds, ["allow_once", "reject_once"]);
    }

    #[tokio::test]
    async fn a_permission_pattern_alone_is_not_remembered() {
        // A pattern may not be everything that runs: allow once only, and the
        // agent's own "always" is not offered either.
        let (kinds, _) = offered_kinds(
            json!({"permission": "bash", "patterns": ["ls", "rm -rf build"]}),
            "pattern",
        )
        .await;
        assert_eq!(kinds, ["allow_once", "reject_once"]);
    }

    #[tokio::test]
    async fn a_call_remembered_for_the_chat_goes_through_without_asking() {
        let (db, scope) = setup_bridge().await;
        let bridge = ExecutorApprovalBridge::new(db.clone(), scope.clone());

        let asking = {
            let bridge = bridge.clone();
            tokio::spawn(async move {
                bridge
                    .request_acp_tool_approval(
                        command_request("pnpm test", "call-1"),
                        CancellationToken::new(),
                    )
                    .await
            })
        };
        let request = next_pending(&db, scope.session_id).await;
        let kinds: Vec<_> = request
            .options
            .0
            .iter()
            .map(|option| option.kind.as_str())
            .collect();
        // The agent's own "always" is replaced by OneBrain's remembered choice;
        // with no workspace there is no project-wide one.
        assert_eq!(kinds, ["allow_once", "remember_session", "reject_once"]);
        ExecutorApprovalBridge::resolve(
            &db.pool,
            scope.session_id,
            request.id,
            memory::REMEMBER_SESSION_OPTION_ID,
            "test-user",
        )
        .await
        .expect("resolve approval")
        .expect("pending approval selected");
        // The agent is answered with its one-time allow.
        assert_eq!(asking.await.unwrap().unwrap(), "once");

        let again = bridge
            .request_acp_tool_approval(
                command_request("pnpm test", "call-2"),
                CancellationToken::new(),
            )
            .await
            .expect("remembered call allowed");
        assert_eq!(again, "once");
        let rules = db::models::approval_rule::ApprovalRule::list(&db.pool)
            .await
            .unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].use_count, 1);
        let log = ChatAuditEvent::list(&db.pool, scope.session_id, None, false, 10)
            .await
            .unwrap();
        assert!(
            log.iter()
                .any(|event| event.summary.starts_with("Remembered: bash: pnpm test"))
        );

        // A longer command is not covered by the shorter one.
        let other = {
            let bridge = bridge.clone();
            tokio::spawn(async move {
                bridge
                    .request_acp_tool_approval(
                        command_request("pnpm test && rm -rf ~", "call-3"),
                        CancellationToken::new(),
                    )
                    .await
            })
        };
        let pending = next_pending(&db, scope.session_id).await;
        assert_eq!(pending.tool_call_id, "call-3");
        ExecutorApprovalBridge::resolve(
            &db.pool,
            scope.session_id,
            pending.id,
            "deny",
            "test-user",
        )
        .await
        .unwrap();
        assert_eq!(other.await.unwrap().unwrap(), "deny");

        // Revoking takes effect on the next call.
        db::models::approval_rule::ApprovalRule::delete_all(&db.pool)
            .await
            .unwrap();
        let after_revoke = {
            let bridge = bridge.clone();
            tokio::spawn(async move {
                bridge
                    .request_acp_tool_approval(
                        command_request("pnpm test", "call-4"),
                        CancellationToken::new(),
                    )
                    .await
            })
        };
        let pending = next_pending(&db, scope.session_id).await;
        assert_eq!(pending.tool_call_id, "call-4");
        ExecutorApprovalBridge::resolve(
            &db.pool,
            scope.session_id,
            pending.id,
            "once",
            "test-user",
        )
        .await
        .unwrap();
        assert_eq!(after_revoke.await.unwrap().unwrap(), "once");
    }

    #[tokio::test]
    async fn project_deny_rule_blocks_matching_calls_returns_reason_and_allows_non_matching() {
        use db::models::project_deny_rule::{
            CreateProjectDenyRule, ProjectDenyRule, ProjectDenyRuleMatchKind,
        };

        let (db, mut scope) = setup_bridge().await;
        let project_id = Uuid::new_v4();
        sqlx::query("INSERT INTO projects (id, name) VALUES (?1, 'RulesTest')")
            .bind(project_id)
            .execute(&db.pool)
            .await
            .expect("insert project");
        scope.project_id = Some(project_id);

        let rule = ProjectDenyRule::create(
            &db.pool,
            project_id,
            CreateProjectDenyRule {
                name: "禁止 push 到 origin".to_string(),
                pattern: "git push origin".to_string(),
                match_kind: ProjectDenyRuleMatchKind::CommandContains,
                reason: "Origin is read-only; never push to origin.".to_string(),
                enabled: true,
            },
        )
        .await
        .expect("create deny rule");

        let bridge = ExecutorApprovalBridge::new(db.clone(), scope.clone());

        // 1. Matching tool call via request_tool_approval -> immediately Denied with exact reason
        let status = bridge
            .request_tool_approval(
                "bash",
                json!({ "command": "git -C /repo push -u origin main" }),
                "call-blocked-1",
                CancellationToken::new(),
            )
            .await
            .expect("request_tool_approval returns Denied status");
        match status {
            ApprovalStatus::Denied {
                reason: Some(reason),
            } => {
                assert!(
                    reason.contains("Origin is read-only; never push to origin."),
                    "denial reason must be returned to agent: {reason}"
                );
                assert!(reason.contains("禁止 push 到 origin"));
            }
            other => panic!("expected Denied with reason, got {other:?}"),
        }
        assert!(
            ExecutorApprovalBridge::list_pending(&db.pool, scope.session_id)
                .await
                .expect("pending")
                .is_empty(),
            "blocked call must not wait for interactive approval"
        );

        // 2. Matching ACP tool call -> immediately returns BlockedByPolicy with exact reason
        let acp_err = bridge
            .request_acp_tool_approval(
                ExecutorApprovalRequest {
                    tool_name: "bash".to_string(),
                    tool_input: json!({
                        "tool_call": {
                            "rawInput": { "command": "git push origin main" }
                        }
                    }),
                    tool_call_id: "call-blocked-acp".to_string(),
                    options: vec![
                        ExecutorApprovalOption {
                            option_id: "allow".to_string(),
                            kind: "allow_once".to_string(),
                            label: "Allow".to_string(),
                        },
                        ExecutorApprovalOption {
                            option_id: "reject".to_string(),
                            kind: "reject_once".to_string(),
                            label: "Reject".to_string(),
                        },
                    ],
                },
                CancellationToken::new(),
            )
            .await
            .expect_err("ACP call matching deny rule must be blocked");
        match acp_err {
            ExecutorApprovalError::BlockedByPolicy { reason } => {
                assert!(reason.contains("Origin is read-only; never push to origin."));
            }
            other => panic!("expected BlockedByPolicy, got {other:?}"),
        }

        // Hit count and audit log recorded
        let updated = ProjectDenyRule::find_by_id(&db.pool, project_id, rule.id)
            .await
            .expect("find rule")
            .expect("rule exists");
        assert_eq!(updated.hit_count, 2);
        assert!(updated.last_hit_at.is_some());

        // 3. Non-matching command is NOT blocked and proceeds normally to approval
        let non_match = bridge
            .check_policy_block(&ExecutorApprovalRequest {
                tool_name: "bash".to_string(),
                tool_input: json!({ "command": "git push fork feature" }),
                tool_call_id: "call-allowed-check".to_string(),
                options: Vec::new(),
            })
            .await;
        assert!(non_match.is_none());

        let waiter_bridge = bridge.clone();
        let waiter = tokio::spawn(async move {
            waiter_bridge
                .request_tool_approval(
                    "bash",
                    json!({ "command": "git push fork feature" }),
                    "call-allowed-1",
                    CancellationToken::new(),
                )
                .await
        });
        let pending = loop {
            let items = ExecutorApprovalBridge::list_pending(&db.pool, scope.session_id)
                .await
                .expect("list pending");
            if let Some(item) = items.into_iter().next() {
                break item;
            }
            tokio::task::yield_now().await;
        };
        ExecutorApprovalBridge::resolve(&db.pool, scope.session_id, pending.id, "approve", "user")
            .await
            .expect("resolve");
        let allowed_status = waiter.await.expect("join").expect("approval result");
        assert!(matches!(allowed_status, ApprovalStatus::Approved));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_timeout_is_forty_minutes() {
        assert_eq!(APPROVAL_TIMEOUT, Duration::from_secs(40 * 60));
    }

    #[test]
    fn display_input_is_recursively_redacted() {
        let redacted = sanitize_display_input(serde_json::json!({
            "command": "cargo test",
            "headers": {"Authorization": "Bearer secret"},
            "nested": {"api_key": "secret"}
        }));
        assert_eq!(redacted["headers"], "[REDACTED]");
        assert_eq!(redacted["nested"]["api_key"], "[REDACTED]");
        assert_eq!(redacted["command"], "cargo test");
    }

    #[test]
    fn display_input_normalizes_opencode_metadata_command() {
        let normalized = sanitize_display_input(serde_json::json!({
            "permission": "bash",
            "metadata": {"command": "pnpm run frontend:check"},
            "patterns": ["pnpm run frontend:check"]
        }));

        assert_eq!(normalized["command"], "pnpm run frontend:check");
        assert_eq!(normalized["metadata"]["command"], "pnpm run frontend:check");
    }

    #[test]
    fn display_input_normalizes_acp_raw_input_command() {
        let normalized = sanitize_display_input(serde_json::json!({
            "tool_call": {
                "rawInput": {"command": "cargo test -p services"}
            }
        }));

        assert_eq!(normalized["command"], "cargo test -p services");
    }

    #[test]
    fn display_input_joins_an_argv_command_into_one_line() {
        let normalized = sanitize_display_input(serde_json::json!({
            "command": ["bash", "-lc", "git status && ls"],
            "cwd": "/repo"
        }));

        assert_eq!(normalized["command"], "bash -lc 'git status && ls'");
    }

    #[test]
    fn display_input_uses_opencode_pattern_when_metadata_command_is_missing() {
        let normalized = sanitize_display_input(serde_json::json!({
            "permission": "bash",
            "patterns": ["rg -n approval crates frontend"]
        }));

        assert_eq!(normalized["command"], "rg -n approval crates frontend");
    }

    #[test]
    fn display_input_does_not_treat_non_shell_pattern_as_a_command() {
        let normalized = sanitize_display_input(serde_json::json!({
            "permission": "edit",
            "patterns": ["crates/**/*.rs"]
        }));

        assert!(normalized.get("command").is_none());
    }

    #[test]
    fn oversized_display_input_keeps_a_safe_sized_command() {
        let normalized = sanitize_display_input(serde_json::json!({
            "metadata": {"command": "cargo test -p services"},
            "output": "x".repeat(MAX_DISPLAY_INPUT_BYTES)
        }));

        assert_eq!(normalized["command"], "cargo test -p services");
        assert_eq!(normalized["details_truncated"], true);
    }
}
