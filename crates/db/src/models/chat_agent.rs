use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Row, SqlitePool};
use ts_rs::TS;
use utils::text::sanitize_member_handle;
use uuid::Uuid;

use super::chat_session_agent::ChatSessionAgent;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ChatAgent {
    pub id: Uuid,
    pub name: String,
    pub runner_type: String,
    pub system_prompt: String,
    #[ts(type = "JsonValue")]
    pub tools_enabled: sqlx::types::Json<serde_json::Value>,
    pub model_name: Option<String>,
    pub owner_project_id: Option<Uuid>,
    /// Set for members created for a single chat (from a team template).
    #[sqlx(default)]
    #[serde(default)]
    pub owner_session_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, TS)]
pub struct CreateChatAgent {
    pub name: String,
    pub runner_type: String,
    pub system_prompt: Option<String>,
    pub tools_enabled: Option<serde_json::Value>,
    pub model_name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub owner_project_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, TS)]
pub struct UpdateChatAgent {
    pub name: Option<String>,
    pub runner_type: Option<String>,
    pub system_prompt: Option<String>,
    pub tools_enabled: Option<serde_json::Value>,
    pub model_name: Option<String>,
}

const EXECUTOR_PROFILE_VARIANT_KEY: &str = "executor_profile_variant";

fn executor_profile_variant(tools_enabled: &serde_json::Value) -> Option<&str> {
    tools_enabled
        .get(EXECUTOR_PROFILE_VARIANT_KEY)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("DEFAULT"))
}

impl UpdateChatAgent {
    /// Whether this would run the agent on another CLI, model or variant than
    /// the given one, so its members need a fresh CLI session.
    fn changes_execution(
        &self,
        runner_type: &str,
        model_name: Option<&str>,
        tools_enabled: &serde_json::Value,
    ) -> bool {
        self.runner_type
            .as_deref()
            .is_some_and(|new| new != runner_type)
            || self
                .model_name
                .as_deref()
                .is_some_and(|new| model_name != Some(new))
            || self.tools_enabled.as_ref().is_some_and(|new| {
                executor_profile_variant(new) != executor_profile_variant(tools_enabled)
            })
    }
}

fn normalize_agent_name(name: &str) -> String {
    let normalized = sanitize_member_handle(name);
    if normalized.is_empty() {
        "agent".to_string()
    } else {
        normalized
    }
}

impl ChatAgent {
    pub async fn find_all(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        let owner_expr = owner_project_expr(pool).await?;
        let owner_session_expr = owner_session_expr(pool).await?;
        sqlx::query_as::<_, ChatAgent>(&format!(
            r#"SELECT id,
                      name,
                      runner_type,
                      system_prompt,
                      tools_enabled,
                      model_name,
                      {owner_expr} AS owner_project_id,
                      {owner_session_expr} AS owner_session_id,
                      created_at,
                      updated_at
               FROM chat_agents
               ORDER BY name ASC"#
        ))
        .fetch_all(pool)
        .await
    }

    pub async fn find_visible_for_project(
        pool: &SqlitePool,
        project_id: Option<Uuid>,
    ) -> Result<Vec<Self>, sqlx::Error> {
        let owner_expr = owner_project_expr(pool).await?;
        let owner_session_expr = owner_session_expr(pool).await?;
        let Some(project_id) = project_id else {
            return Self::find_all(pool).await;
        };

        if owner_expr == "NULL" {
            return Self::find_all(pool).await;
        }

        sqlx::query_as::<_, ChatAgent>(&format!(
            r#"SELECT id,
                      name,
                      runner_type,
                      system_prompt,
                      tools_enabled,
                      model_name,
                      {owner_expr} AS owner_project_id,
                      {owner_session_expr} AS owner_session_id,
                      created_at,
                      updated_at
               FROM chat_agents
               WHERE owner_project_id IS NULL
                  OR owner_project_id = ?1
               ORDER BY name ASC"#
        ))
        .bind(project_id)
        .fetch_all(pool)
        .await
    }

    pub async fn find_by_id(pool: &SqlitePool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        let owner_expr = owner_project_expr(pool).await?;
        let owner_session_expr = owner_session_expr(pool).await?;
        sqlx::query_as::<_, ChatAgent>(&format!(
            r#"SELECT id,
                      name,
                      runner_type,
                      system_prompt,
                      tools_enabled,
                      model_name,
                      {owner_expr} AS owner_project_id,
                      {owner_session_expr} AS owner_session_id,
                      created_at,
                      updated_at
               FROM chat_agents
               WHERE id = ?1"#
        ))
        .bind(id)
        .fetch_optional(pool)
        .await
    }

    pub async fn find_by_name(pool: &SqlitePool, name: &str) -> Result<Option<Self>, sqlx::Error> {
        let owner_expr = owner_project_expr(pool).await?;
        let owner_session_expr = owner_session_expr(pool).await?;
        sqlx::query_as::<_, ChatAgent>(&format!(
            r#"SELECT id,
                      name,
                      runner_type,
                      system_prompt,
                      tools_enabled,
                      model_name,
                      {owner_expr} AS owner_project_id,
                      {owner_session_expr} AS owner_session_id,
                      created_at,
                      updated_at
               FROM chat_agents
               WHERE lower(name) = lower(?1)"#
        ))
        .bind(name)
        .fetch_optional(pool)
        .await
    }

    pub async fn create(
        pool: &SqlitePool,
        data: &CreateChatAgent,
        id: Uuid,
    ) -> Result<Self, sqlx::Error> {
        let name = normalize_agent_name(&data.name);
        let system_prompt = data.system_prompt.clone().unwrap_or_default();
        let tools_enabled = data
            .tools_enabled
            .clone()
            .unwrap_or_else(|| serde_json::json!({}));

        let tools_enabled_json = sqlx::types::Json(tools_enabled);

        if chat_agents_has_owner_project_id(pool).await? {
            let owner_session_expr = owner_session_expr(pool).await?;
            return sqlx::query_as::<_, ChatAgent>(&format!(
                r#"INSERT INTO chat_agents (
                       id,
                       name,
                       runner_type,
                       system_prompt,
                       tools_enabled,
                       model_name,
                       owner_project_id
                   )
                   VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                   RETURNING id,
                             name,
                             runner_type,
                             system_prompt,
                             tools_enabled,
                             model_name,
                             owner_project_id,
                             {owner_session_expr} AS owner_session_id,
                             created_at,
                             updated_at"#
            ))
            .bind(id)
            .bind(name.clone())
            .bind(data.runner_type.clone())
            .bind(system_prompt)
            .bind(tools_enabled_json)
            .bind(data.model_name.clone())
            .bind(data.owner_project_id)
            .fetch_one(pool)
            .await;
        }

        sqlx::query_as::<_, ChatAgent>(
            r#"INSERT INTO chat_agents (id, name, runner_type, system_prompt, tools_enabled, model_name)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6)
               RETURNING id,
                         name,
                         runner_type,
                         system_prompt,
                         tools_enabled,
                         model_name,
                         NULL AS owner_project_id,
                         NULL AS owner_session_id,
                         created_at,
                         updated_at"#,
        )
        .bind(id)
        .bind(name)
        .bind(data.runner_type.clone())
        .bind(system_prompt)
        .bind(tools_enabled_json)
        .bind(data.model_name.clone())
        .fetch_one(pool)
        .await
    }

    /// Fields left out of `data` keep their stored value.
    ///
    /// Changing which CLI or model the agent runs on also drops the CLI
    /// session of every member that uses it. Returns `None`, and changes
    /// nothing, when that is needed while any of those members is busy: its
    /// run was prepared for the old configuration and session.
    pub async fn update(
        pool: &SqlitePool,
        id: Uuid,
        data: &UpdateChatAgent,
    ) -> Result<Option<Self>, sqlx::Error> {
        let owner_expr = owner_project_expr(pool).await?;
        let owner_session_expr = owner_session_expr(pool).await?;
        // Hold the write lock from the start: the stored configuration must
        // not change, and no delivery may be claimed, before the commit.
        let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
        let (runner_type, model_name, tools_enabled) =
            sqlx::query_as::<_, (String, Option<String>, sqlx::types::Json<serde_json::Value>)>(
                "SELECT runner_type, model_name, tools_enabled FROM chat_agents WHERE id = ?1",
            )
            .bind(id)
            .fetch_one(&mut *transaction)
            .await?;
        if data.changes_execution(&runner_type, model_name.as_deref(), &tools_enabled.0) {
            if ChatSessionAgent::any_busy_for_agent_in_transaction(&mut transaction, id).await? {
                transaction.rollback().await?;
                return Ok(None);
            }
            ChatSessionAgent::clear_session_ids_for_agent_in_transaction(&mut transaction, id)
                .await?;
        }
        let updated = sqlx::query_as::<_, ChatAgent>(&format!(
            r#"UPDATE chat_agents
               SET name = COALESCE(?2, name),
                   runner_type = COALESCE(?3, runner_type),
                   system_prompt = COALESCE(?4, system_prompt),
                   tools_enabled = COALESCE(?5, tools_enabled),
                   model_name = COALESCE(?6, model_name),
                   updated_at = datetime('now', 'subsec')
               WHERE id = ?1
               RETURNING id,
                         name,
                         runner_type,
                         system_prompt,
                         tools_enabled,
                         model_name,
                         {owner_expr} AS owner_project_id,
                         {owner_session_expr} AS owner_session_id,
                         created_at,
                         updated_at"#
        ))
        .bind(id)
        .bind(data.name.as_deref().map(normalize_agent_name))
        .bind(data.runner_type.clone())
        .bind(data.system_prompt.clone())
        .bind(data.tools_enabled.clone().map(sqlx::types::Json))
        .bind(data.model_name.clone())
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(Some(updated))
    }

    pub async fn delete(pool: &SqlitePool, id: Uuid) -> Result<u64, sqlx::Error> {
        let result = sqlx::query!("DELETE FROM chat_agents WHERE id = $1", id)
            .execute(pool)
            .await?;
        Ok(result.rows_affected())
    }
}

async fn chat_agents_has_owner_project_id(pool: &SqlitePool) -> Result<bool, sqlx::Error> {
    let rows = sqlx::query("PRAGMA table_info(chat_agents)")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .iter()
        .filter_map(|row| row.try_get::<String, _>("name").ok())
        .any(|name| name == "owner_project_id"))
}

async fn chat_agents_has_column(pool: &SqlitePool, column: &str) -> Result<bool, sqlx::Error> {
    let rows = sqlx::query("PRAGMA table_info(chat_agents)")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .iter()
        .filter_map(|row| row.try_get::<String, _>("name").ok())
        .any(|name| name == column))
}

async fn owner_session_expr(pool: &SqlitePool) -> Result<&'static str, sqlx::Error> {
    Ok(if chat_agents_has_column(pool, "owner_session_id").await? {
        "owner_session_id"
    } else {
        "NULL"
    })
}

async fn owner_project_expr(pool: &SqlitePool) -> Result<&'static str, sqlx::Error> {
    Ok(if chat_agents_has_owner_project_id(pool).await? {
        "owner_project_id"
    } else {
        "NULL"
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use sqlx::SqlitePool;
    use uuid::Uuid;

    use super::{ChatAgent, CreateChatAgent, UpdateChatAgent};

    async fn setup_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("create sqlite memory pool");
        sqlx::query(
            r#"
            CREATE TABLE chat_agents (
                id BLOB PRIMARY KEY,
                name TEXT NOT NULL,
                runner_type TEXT NOT NULL,
                system_prompt TEXT NOT NULL DEFAULT '',
                tools_enabled TEXT NOT NULL DEFAULT '{}',
                model_name TEXT,
                owner_project_id BLOB,
                created_at TEXT NOT NULL DEFAULT (datetime('now', 'subsec')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now', 'subsec'))
            )
            "#,
        )
        .execute(&pool)
        .await
        .expect("create chat_agents table");
        pool
    }

    async fn create_agent(
        pool: &SqlitePool,
        name: &str,
        owner_project_id: Option<Uuid>,
    ) -> ChatAgent {
        ChatAgent::create(
            pool,
            &CreateChatAgent {
                name: name.to_string(),
                runner_type: "codex".to_string(),
                system_prompt: None,
                tools_enabled: None,
                model_name: None,
                owner_project_id,
            },
            Uuid::new_v4(),
        )
        .await
        .expect("create chat agent")
    }

    #[tokio::test]
    async fn create_and_update_strip_spaces_from_agent_names() {
        let pool = setup_pool().await;

        let agent = ChatAgent::create(
            &pool,
            &CreateChatAgent {
                name: " @Codex Agent ".to_string(),
                runner_type: "codex".to_string(),
                system_prompt: None,
                tools_enabled: None,
                model_name: None,
                owner_project_id: None,
            },
            Uuid::new_v4(),
        )
        .await
        .expect("create chat agent");
        assert_eq!(agent.name, "CodexAgent");

        let updated = ChatAgent::update(
            &pool,
            agent.id,
            &UpdateChatAgent {
                name: Some(" Project & Reviewer ".to_string()),
                runner_type: None,
                system_prompt: None,
                tools_enabled: None,
                model_name: None,
            },
        )
        .await
        .expect("update chat agent")
        .expect("not refused");
        assert_eq!(updated.name, "ProjectReviewer");
    }

    #[tokio::test]
    async fn find_visible_for_project_returns_global_and_project_owned_agents() {
        let pool = setup_pool().await;
        let project_id = Uuid::new_v4();
        let other_project_id = Uuid::new_v4();
        let global_agent = create_agent(&pool, "global", None).await;
        let project_agent = create_agent(&pool, "project", Some(project_id)).await;
        let other_agent = create_agent(&pool, "other", Some(other_project_id)).await;

        let visible = ChatAgent::find_visible_for_project(&pool, Some(project_id))
            .await
            .expect("list visible agents");
        let visible_ids = visible.iter().map(|agent| agent.id).collect::<Vec<_>>();

        assert!(visible_ids.contains(&global_agent.id));
        assert!(visible_ids.contains(&project_agent.id));
        assert!(!visible_ids.contains(&other_agent.id));
    }

    #[test]
    fn only_the_runner_model_or_variant_change_the_execution() {
        let stored = json!({ "executor_profile_variant": "DEFAULT" });
        let changes = |runner: Option<&str>, model: Option<&str>, tools: Option<_>| {
            UpdateChatAgent {
                name: Some("new-name".to_string()),
                runner_type: runner.map(str::to_string),
                system_prompt: Some("new prompt".to_string()),
                tools_enabled: tools,
                model_name: model.map(str::to_string),
            }
            .changes_execution("OPENCODE", Some("gpt-5.1"), &stored)
        };

        assert!(changes(Some("CODEX"), None, None));
        assert!(changes(None, Some("gpt-5.2"), None));
        assert!(changes(
            None,
            None,
            Some(json!({ "executor_profile_variant": "AUTO_MODEL_GPT_5_2" }))
        ));
        assert!(!changes(None, None, None));
        // The same values again, with the default variant spelled differently.
        assert!(!changes(Some("OPENCODE"), Some("gpt-5.1"), Some(json!({}))));
    }
}
