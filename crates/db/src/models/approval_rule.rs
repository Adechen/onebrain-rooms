//! Approvals a person chose to remember. See the `approval_rules` migration.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool, Type};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type, TS)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum ApprovalRuleScope {
    /// This chat only.
    Session,
    /// This workspace, kept across restarts.
    Project,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ApprovalRule {
    pub id: Uuid,
    pub scope: ApprovalRuleScope,
    pub session_id: Option<Uuid>,
    pub workspace_root: Option<String>,
    pub agent_id: Uuid,
    pub runner: String,
    pub request_kind: String,
    pub tool_name: String,
    pub match_key: String,
    pub cwd: Option<String>,
    pub script_path: Option<String>,
    pub script_sha256: Option<String>,
    #[ts(type = "number")]
    pub use_count: i64,
    pub last_used_at: Option<String>,
    pub created_at: String,
    /// Filled in from the agent and chat, for the settings list.
    pub agent_name: Option<String>,
    pub session_title: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewApprovalRule {
    pub scope: ApprovalRuleScope,
    pub session_id: Option<Uuid>,
    pub workspace_root: Option<String>,
    pub agent_id: Uuid,
    pub runner: String,
    pub request_kind: String,
    pub tool_name: String,
    pub match_key: String,
    pub cwd: Option<String>,
    pub script_path: Option<String>,
    pub script_sha256: Option<String>,
}

/// Everything a call must share with a rule for the rule to cover it.
#[derive(Debug, Clone, Copy)]
pub struct RuleKey<'a> {
    pub agent_id: Uuid,
    pub runner: &'a str,
    pub request_kind: &'a str,
    pub tool_name: &'a str,
    pub match_key: &'a str,
    pub cwd: Option<&'a str>,
}

const SELECT: &str = "SELECT r.id, r.scope, r.session_id, r.workspace_root, r.agent_id, r.runner, \
     r.request_kind, r.tool_name, r.match_key, r.cwd, r.script_path, r.script_sha256, r.use_count, r.last_used_at, \
     r.created_at, a.name AS agent_name, s.title AS session_title \
     FROM approval_rules r \
     LEFT JOIN chat_agents a ON a.id = r.agent_id \
     LEFT JOIN chat_sessions s ON s.id = r.session_id";

impl ApprovalRule {
    /// Rules that cover this call: the same key in full, remembered for this
    /// chat or for this workspace.
    pub async fn find_matching(
        pool: &SqlitePool,
        key: &RuleKey<'_>,
        session_id: Uuid,
        workspace_root: Option<&str>,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!(
            "{SELECT} WHERE r.agent_id = ?1 AND r.runner = ?2 AND r.request_kind = ?3 \
               AND r.tool_name = ?4 AND r.match_key = ?5 AND r.cwd IS ?6 \
               AND ((r.scope = 'session' AND r.session_id = ?7) \
                 OR (r.scope = 'project' AND r.workspace_root = ?8)) \
             ORDER BY r.created_at DESC"
        ))
        .bind(key.agent_id)
        .bind(key.runner)
        .bind(key.request_kind)
        .bind(key.tool_name)
        .bind(key.match_key)
        .bind(key.cwd)
        .bind(session_id)
        .bind(workspace_root)
        .fetch_all(pool)
        .await
    }

    /// Store a rule, replacing an earlier one for the same call and place
    /// (so re-remembering an edited script pins its new content).
    pub async fn remember(pool: &SqlitePool, rule: NewApprovalRule) -> Result<Uuid, sqlx::Error> {
        let mut tx = pool.begin().await?;
        sqlx::query(
            "DELETE FROM approval_rules \
             WHERE scope = ?1 AND agent_id = ?2 AND tool_name = ?3 AND match_key = ?4 \
               AND session_id IS ?5 AND workspace_root IS ?6 AND runner = ?7 \
               AND request_kind = ?8 AND cwd IS ?9",
        )
        .bind(rule.scope)
        .bind(rule.agent_id)
        .bind(&rule.tool_name)
        .bind(&rule.match_key)
        .bind(rule.session_id)
        .bind(&rule.workspace_root)
        .bind(&rule.runner)
        .bind(&rule.request_kind)
        .bind(&rule.cwd)
        .execute(&mut *tx)
        .await?;
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO approval_rules (id, scope, session_id, workspace_root, agent_id, runner, \
               tool_name, match_key, script_path, script_sha256, request_kind, cwd) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )
        .bind(id)
        .bind(rule.scope)
        .bind(rule.session_id)
        .bind(&rule.workspace_root)
        .bind(rule.agent_id)
        .bind(&rule.runner)
        .bind(&rule.tool_name)
        .bind(&rule.match_key)
        .bind(&rule.script_path)
        .bind(&rule.script_sha256)
        .bind(&rule.request_kind)
        .bind(&rule.cwd)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn mark_used(pool: &SqlitePool, id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE approval_rules SET use_count = use_count + 1, \
             last_used_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1",
        )
        .bind(id)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Newest first.
    pub async fn list(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!("{SELECT} ORDER BY r.created_at DESC"))
            .fetch_all(pool)
            .await
    }

    pub async fn delete(pool: &SqlitePool, id: Uuid) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("DELETE FROM approval_rules WHERE id = ?1")
            .bind(id)
            .execute(pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete_all(pool: &SqlitePool) -> Result<u64, sqlx::Error> {
        let result = sqlx::query("DELETE FROM approval_rules")
            .execute(pool)
            .await?;
        Ok(result.rows_affected())
    }
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::SqlitePoolOptions;

    use super::*;

    async fn pool_with_agent() -> (SqlitePool, Uuid, Uuid) {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let agent_id = Uuid::new_v4();
        let session_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO chat_agents (id, name, runner_type) VALUES (?1, 'codex', 'CODEX')",
        )
        .bind(agent_id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO chat_sessions (id, title, status) VALUES (?1, 'Chat', 'active')")
            .bind(session_id)
            .execute(&pool)
            .await
            .unwrap();
        (pool, agent_id, session_id)
    }

    fn rule(scope: ApprovalRuleScope, agent_id: Uuid, session_id: Uuid) -> NewApprovalRule {
        NewApprovalRule {
            scope,
            session_id: (scope == ApprovalRuleScope::Session).then_some(session_id),
            workspace_root: (scope == ApprovalRuleScope::Project).then(|| "/repo".to_string()),
            agent_id,
            runner: "CODEX".to_string(),
            request_kind: "command".to_string(),
            tool_name: "bash".to_string(),
            match_key: "pnpm test".to_string(),
            cwd: None,
            script_path: None,
            script_sha256: None,
        }
    }

    fn key(agent_id: Uuid, match_key: &str) -> RuleKey<'_> {
        RuleKey {
            agent_id,
            runner: "CODEX",
            request_kind: "command",
            tool_name: "bash",
            match_key,
            cwd: None,
        }
    }

    #[tokio::test]
    async fn a_rule_needs_the_same_runner_and_working_directory() {
        let (pool, agent_id, session_id) = pool_with_agent().await;
        ApprovalRule::remember(
            &pool,
            rule(ApprovalRuleScope::Session, agent_id, session_id),
        )
        .await
        .unwrap();
        let other_runner = RuleKey {
            runner: "CLAUDE_CODE",
            ..key(agent_id, "pnpm test")
        };
        let other_cwd = RuleKey {
            cwd: Some("/repo/sub"),
            ..key(agent_id, "pnpm test")
        };
        for key in [other_runner, other_cwd] {
            assert!(
                ApprovalRule::find_matching(&pool, &key, session_id, None)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[tokio::test]
    async fn a_rule_covers_only_its_chat_or_workspace() {
        let (pool, agent_id, session_id) = pool_with_agent().await;
        ApprovalRule::remember(
            &pool,
            rule(ApprovalRuleScope::Session, agent_id, session_id),
        )
        .await
        .unwrap();

        let here =
            ApprovalRule::find_matching(&pool, &key(agent_id, "pnpm test"), session_id, None)
                .await
                .unwrap();
        assert_eq!(here.len(), 1);
        assert_eq!(here[0].agent_name.as_deref(), Some("codex"));
        let other_chat = ApprovalRule::find_matching(
            &pool,
            &key(agent_id, "pnpm test"),
            Uuid::new_v4(),
            Some("/repo"),
        )
        .await
        .unwrap();
        assert!(other_chat.is_empty());

        ApprovalRule::remember(
            &pool,
            rule(ApprovalRuleScope::Project, agent_id, session_id),
        )
        .await
        .unwrap();
        let other_chat_same_repo = ApprovalRule::find_matching(
            &pool,
            &key(agent_id, "pnpm test"),
            Uuid::new_v4(),
            Some("/repo"),
        )
        .await
        .unwrap();
        assert_eq!(other_chat_same_repo.len(), 1);
        let other_command =
            ApprovalRule::find_matching(&pool, &key(agent_id, "pnpm"), session_id, Some("/repo"))
                .await
                .unwrap();
        assert!(other_command.is_empty());
    }

    #[tokio::test]
    async fn remembering_again_replaces_and_deleting_the_chat_drops_its_rules() {
        let (pool, agent_id, session_id) = pool_with_agent().await;
        ApprovalRule::remember(
            &pool,
            rule(ApprovalRuleScope::Session, agent_id, session_id),
        )
        .await
        .unwrap();
        let id = ApprovalRule::remember(
            &pool,
            rule(ApprovalRuleScope::Session, agent_id, session_id),
        )
        .await
        .unwrap();
        let all = ApprovalRule::list(&pool).await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, id);

        ApprovalRule::mark_used(&pool, id).await.unwrap();
        assert_eq!(ApprovalRule::list(&pool).await.unwrap()[0].use_count, 1);

        sqlx::query("DELETE FROM chat_sessions WHERE id = ?1")
            .bind(session_id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(ApprovalRule::list(&pool).await.unwrap().is_empty());
    }
}
