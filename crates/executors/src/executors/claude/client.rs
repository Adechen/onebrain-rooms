use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use workspace_utils::approvals::ApprovalStatus;

use super::types::PermissionMode;
use crate::{
    approvals::{ExecutorApprovalError, ExecutorApprovalRequest, ExecutorApprovalService},
    env::RepoContext,
    executors::{
        ExecutorError,
        claude::{
            ClaudeJson,
            types::{
                PermissionResult, PermissionUpdate, PermissionUpdateDestination,
                PermissionUpdateType,
            },
        },
        codex::client::LogWriter,
    },
};

const EXIT_PLAN_MODE_NAME: &str = "ExitPlanMode";
pub const AUTO_APPROVE_CALLBACK_ID: &str = "AUTO_APPROVE_CALLBACK_ID";
pub const STOP_GIT_CHECK_CALLBACK_ID: &str = "STOP_GIT_CHECK_CALLBACK_ID";
/// Checks project deny rules for tool calls that never reach an approval
/// prompt (plan mode's auto-approved tools, approvals turned off, skipped
/// permissions). Blocks a match and otherwise leaves the decision to Claude.
pub const POLICY_CHECK_CALLBACK_ID: &str = "POLICY_CHECK_CALLBACK_ID";
// Prefix for denial messages from the user, mirrors claude code CLI behavior
const TOOL_DENY_PREFIX: &str = "The user doesn't want to proceed with this tool use. The tool use was rejected (eg. if it was a file edit, the new_string was NOT written to the file). To tell you how to proceed, the user said: ";

/// Claude Agent client with control protocol support
pub struct ClaudeAgentClient {
    log_writer: LogWriter,
    approvals: Option<Arc<dyn ExecutorApprovalService>>,
    auto_approve: bool, // true when approvals is None
    repo_context: RepoContext,
    commit_reminder_prompt: String,
    cancel: CancellationToken,
}

impl ClaudeAgentClient {
    /// Create a new client with optional approval service
    pub fn new(
        log_writer: LogWriter,
        approvals: Option<Arc<dyn ExecutorApprovalService>>,
        repo_context: RepoContext,
        commit_reminder_prompt: String,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        let auto_approve = approvals.is_none();
        Arc::new(Self {
            log_writer,
            approvals,
            auto_approve,
            repo_context,
            commit_reminder_prompt,
            cancel,
        })
    }

    async fn handle_approval(
        &self,
        tool_use_id: String,
        tool_name: String,
        tool_input: serde_json::Value,
    ) -> Result<PermissionResult, ExecutorError> {
        // Use approval service to request tool approval
        let approval_service = self
            .approvals
            .as_ref()
            .ok_or(ExecutorApprovalError::ServiceUnavailable)?;

        let status = approval_service
            .request_tool_approval(
                &tool_name,
                tool_input.clone(),
                &tool_use_id,
                self.cancel.clone(),
            )
            .await
            .map_err(|err| {
                if !matches!(err, ExecutorApprovalError::Cancelled) {
                    tracing::error!(
                        "Claude approval failed for tool={} call_id={}: {err}",
                        tool_name,
                        tool_use_id
                    );
                };
                err
            })?;

        self.log_writer
            .log_raw(&serde_json::to_string(&ClaudeJson::ApprovalResponse {
                call_id: tool_use_id.clone(),
                tool_name: tool_name.clone(),
                approval_status: status.clone(),
            })?)
            .await?;

        match status {
            ApprovalStatus::Approved => {
                if tool_name == EXIT_PLAN_MODE_NAME {
                    Ok(PermissionResult::Allow {
                        updated_input: tool_input,
                        updated_permissions: Some(vec![PermissionUpdate {
                            update_type: PermissionUpdateType::SetMode,
                            mode: Some(PermissionMode::BypassPermissions),
                            destination: Some(PermissionUpdateDestination::Session),
                            rules: None,
                            behavior: None,
                            directories: None,
                        }]),
                    })
                } else {
                    Ok(PermissionResult::Allow {
                        updated_input: tool_input,
                        updated_permissions: None,
                    })
                }
            }
            ApprovalStatus::Denied { reason } => Ok(PermissionResult::Deny {
                message: format!("{}{}", TOOL_DENY_PREFIX, reason.unwrap_or_default()),
                interrupt: Some(false),
            }),
            ApprovalStatus::TimedOut => Ok(PermissionResult::Deny {
                message: "Approval request timed out".to_string(),
                interrupt: Some(true),
            }),
            ApprovalStatus::Pending => Ok(PermissionResult::Deny {
                message: "Approval still pending (unexpected)".to_string(),
                interrupt: Some(false),
            }),
        }
    }

    pub async fn on_can_use_tool(
        &self,
        tool_name: String,
        input: serde_json::Value,
        _permission_suggestions: Option<Vec<PermissionUpdate>>,
        tool_use_id: Option<String>,
    ) -> Result<PermissionResult, ExecutorError> {
        if self.auto_approve {
            Ok(PermissionResult::Allow {
                updated_input: input,
                updated_permissions: None,
            })
        } else if let Some(latest_tool_use_id) = tool_use_id {
            self.handle_approval(latest_tool_use_id, tool_name, input)
                .await
        } else {
            // Auto approve tools with no matching tool_use_id
            // tool_use_id is undocumented so this may not be possible
            tracing::warn!(
                "No tool_use_id available for tool '{}', cannot request approval",
                tool_name
            );
            Ok(PermissionResult::Allow {
                updated_input: input,
                updated_permissions: None,
            })
        }
    }

    pub async fn on_hook_callback(
        &self,
        callback_id: String,
        input: serde_json::Value,
        tool_use_id: Option<String>,
    ) -> Result<serde_json::Value, ExecutorError> {
        // Stop hook git check - uses `decision` (approve/block) and `reason` fields
        if callback_id == STOP_GIT_CHECK_CALLBACK_ID {
            if input
                .get("stop_hook_active")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return Ok(serde_json::json!({"decision": "approve"}));
            }
            let status = self.repo_context.check_uncommitted_changes().await;
            return Ok(if status.is_empty() {
                serde_json::json!({"decision": "approve"})
            } else {
                serde_json::json!({
                    "decision": "block",
                    "reason": format!("{}\n{}", self.commit_reminder_prompt, status)
                })
            });
        }

        if callback_id == POLICY_CHECK_CALLBACK_ID || callback_id == AUTO_APPROVE_CALLBACK_ID {
            if let Some(reason) = self.policy_block(&input, tool_use_id.as_deref()).await {
                return Ok(policy_deny(&reason));
            }
            if callback_id == POLICY_CHECK_CALLBACK_ID {
                // No decision: Claude's own permission mode still applies.
                return Ok(serde_json::json!({}));
            }
        }

        if self.auto_approve {
            Ok(serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "allow",
                    "permissionDecisionReason": "Auto-approved by SDK"
                }
            }))
        } else {
            match callback_id.as_str() {
                AUTO_APPROVE_CALLBACK_ID => Ok(serde_json::json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PreToolUse",
                        "permissionDecision": "allow",
                        "permissionDecisionReason": "Approved by SDK"
                    }
                })),
                _ => {
                    // Hook callbacks is only used to forward approval requests to can_use_tool.
                    // This works because `ask` decision in hook callback triggers a can_use_tool request
                    // https://docs.claude.com/en/api/agent-sdk/permissions#permission-flow-diagram
                    Ok(serde_json::json!({
                        "hookSpecificOutput": {
                            "hookEventName": "PreToolUse",
                            "permissionDecision": "ask",
                            "permissionDecisionReason": "Forwarding to canusetool service"
                        }
                    }))
                }
            }
        }
    }

    /// The reason a project deny rule blocks the tool call described by a
    /// PreToolUse hook input, if one does.
    async fn policy_block(
        &self,
        input: &serde_json::Value,
        tool_use_id: Option<&str>,
    ) -> Option<String> {
        let approvals = self.approvals.as_ref()?;
        let tool_name = input.get("tool_name").and_then(serde_json::Value::as_str)?;
        let request = ExecutorApprovalRequest {
            tool_name: tool_name.to_string(),
            tool_input: input
                .get("tool_input")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
            tool_call_id: tool_use_id.unwrap_or_default().to_string(),
            options: Vec::new(),
        };
        approvals.check_policy_block(&request).await
    }

    pub async fn log_message(&self, line: &str) -> Result<(), ExecutorError> {
        self.log_writer.log_raw(line).await
    }
}

fn policy_deny(reason: &str) -> serde_json::Value {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason
        }
    })
}

#[cfg(test)]
mod policy_hook_tests {
    use async_trait::async_trait;
    use serde_json::{Value, json};

    use super::*;

    /// Blocks `git push origin`, allows everything else, and fails the test
    /// if an approval is ever requested.
    struct BlockOriginPush;

    #[async_trait]
    impl ExecutorApprovalService for BlockOriginPush {
        async fn request_tool_approval(
            &self,
            _tool_name: &str,
            _tool_input: Value,
            _tool_call_id: &str,
            _cancel: CancellationToken,
        ) -> Result<ApprovalStatus, ExecutorApprovalError> {
            panic!("a policy hook must not ask for approval");
        }

        async fn check_policy_block(&self, request: &ExecutorApprovalRequest) -> Option<String> {
            let command = request.tool_input.get("command")?.as_str()?;
            command
                .contains("git push origin")
                .then(|| "Never push to origin.".to_string())
        }
    }

    fn client(approvals: Option<Arc<dyn ExecutorApprovalService>>) -> Arc<ClaudeAgentClient> {
        ClaudeAgentClient::new(
            LogWriter::new(tokio::io::sink()),
            approvals,
            RepoContext::default(),
            String::new(),
            CancellationToken::new(),
        )
    }

    fn bash(command: &str) -> Value {
        json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": { "command": command }
        })
    }

    #[tokio::test]
    async fn the_policy_hook_blocks_a_matching_call_and_leaves_others_alone() {
        let client = client(Some(Arc::new(BlockOriginPush)));
        let blocked = client
            .on_hook_callback(
                POLICY_CHECK_CALLBACK_ID.to_string(),
                bash("git push origin main"),
                Some("toolu_1".to_string()),
            )
            .await
            .unwrap();
        assert_eq!(blocked["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_eq!(
            blocked["hookSpecificOutput"]["permissionDecisionReason"],
            "Never push to origin."
        );

        // No decision, so Claude's own permission mode still applies.
        let passed = client
            .on_hook_callback(
                POLICY_CHECK_CALLBACK_ID.to_string(),
                bash("git push fork main"),
                Some("toolu_2".to_string()),
            )
            .await
            .unwrap();
        assert_eq!(passed, json!({}));
    }

    #[tokio::test]
    async fn plan_mode_auto_approval_still_honours_deny_rules() {
        let client = client(Some(Arc::new(BlockOriginPush)));
        let blocked = client
            .on_hook_callback(
                AUTO_APPROVE_CALLBACK_ID.to_string(),
                bash("git push origin main"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(blocked["hookSpecificOutput"]["permissionDecision"], "deny");

        let allowed = client
            .on_hook_callback(AUTO_APPROVE_CALLBACK_ID.to_string(), bash("ls"), None)
            .await
            .unwrap();
        assert_eq!(allowed["hookSpecificOutput"]["permissionDecision"], "allow");
    }

    #[tokio::test]
    async fn without_an_approval_service_the_policy_hook_makes_no_decision() {
        let passed = client(None)
            .on_hook_callback(
                POLICY_CHECK_CALLBACK_ID.to_string(),
                bash("git push origin main"),
                None,
            )
            .await
            .unwrap();
        assert_eq!(passed, json!({}));
    }
}
