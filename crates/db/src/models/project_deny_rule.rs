//! Project-level enforced deny rules.
//!
//! Unlike `approval_rules` (remembered allows), a `ProjectDenyRule` blocks
//! matching tool calls automatically before prompting or checking remembered
//! allows, returning its `reason` back to the agent.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool, Type};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type, TS)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum ProjectDenyRuleMatchKind {
    #[default]
    CommandContains,
    CommandRegex,
    ToolName,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ProjectDenyRule {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub pattern: String,
    pub match_kind: ProjectDenyRuleMatchKind,
    pub reason: String,
    pub enabled: bool,
    #[ts(type = "number")]
    pub hit_count: i64,
    pub last_hit_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct CreateProjectDenyRule {
    pub name: String,
    pub pattern: String,
    #[serde(default)]
    pub match_kind: ProjectDenyRuleMatchKind,
    pub reason: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct UpdateProjectDenyRule {
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub pattern: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub match_kind: Option<ProjectDenyRuleMatchKind>,
    #[serde(default)]
    #[ts(optional)]
    pub reason: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub enabled: Option<bool>,
}

fn default_enabled() -> bool {
    true
}

const SELECT: &str = "SELECT id, project_id, name, pattern, match_kind, reason, \
    enabled, hit_count, last_hit_at, created_at, updated_at \
    FROM project_deny_rules";

impl ProjectDenyRule {
    pub async fn list_by_project(
        pool: &SqlitePool,
        project_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!(
            "{SELECT} WHERE project_id = ?1 ORDER BY created_at DESC"
        ))
        .bind(project_id)
        .fetch_all(pool)
        .await
    }

    pub async fn list_enabled_by_project(
        pool: &SqlitePool,
        project_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!(
            "{SELECT} WHERE project_id = ?1 AND enabled != 0 ORDER BY created_at ASC"
        ))
        .bind(project_id)
        .fetch_all(pool)
        .await
    }

    /// Fallback lookup for standalone sessions whose `project_id` is unset:
    /// matches projects owning the workspace path via `default_workspace_path`
    /// or `project_paths`.
    pub async fn list_enabled_for_workspace_path(
        pool: &SqlitePool,
        workspace_path: &str,
    ) -> Result<Vec<Self>, sqlx::Error> {
        let trimmed = workspace_path.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        sqlx::query_as::<_, Self>(&format!(
            "{SELECT} WHERE enabled != 0 AND project_id IN ( \
                SELECT id FROM projects WHERE rtrim(rtrim(default_workspace_path, '/'), '\\') = ?1 \
                UNION \
                SELECT project_id FROM project_paths WHERE rtrim(rtrim(path, '/'), '\\') = ?1 \
             ) ORDER BY created_at ASC"
        ))
        .bind(trimmed)
        .fetch_all(pool)
        .await
    }

    pub async fn find_by_id(
        pool: &SqlitePool,
        project_id: Uuid,
        rule_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!("{SELECT} WHERE id = ?1 AND project_id = ?2"))
            .bind(rule_id)
            .bind(project_id)
            .fetch_optional(pool)
            .await
    }

    pub async fn create(
        pool: &SqlitePool,
        project_id: Uuid,
        payload: CreateProjectDenyRule,
    ) -> Result<Self, sqlx::Error> {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO project_deny_rules (id, project_id, name, pattern, match_kind, reason, enabled) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(id)
        .bind(project_id)
        .bind(payload.name.trim())
        .bind(payload.pattern.trim())
        .bind(payload.match_kind)
        .bind(payload.reason.trim())
        .bind(payload.enabled)
        .execute(pool)
        .await?;

        Self::find_by_id(pool, project_id, id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    pub async fn update(
        pool: &SqlitePool,
        project_id: Uuid,
        rule_id: Uuid,
        payload: UpdateProjectDenyRule,
    ) -> Result<Option<Self>, sqlx::Error> {
        let Some(existing) = Self::find_by_id(pool, project_id, rule_id).await? else {
            return Ok(None);
        };
        let name = payload
            .name
            .map(|v| v.trim().to_string())
            .unwrap_or(existing.name);
        let pattern = payload
            .pattern
            .map(|v| v.trim().to_string())
            .unwrap_or(existing.pattern);
        let match_kind = payload.match_kind.unwrap_or(existing.match_kind);
        let reason = payload
            .reason
            .map(|v| v.trim().to_string())
            .unwrap_or(existing.reason);
        let enabled = payload.enabled.unwrap_or(existing.enabled);

        sqlx::query(
            "UPDATE project_deny_rules \
             SET name = ?1, pattern = ?2, match_kind = ?3, reason = ?4, enabled = ?5, \
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
             WHERE id = ?6 AND project_id = ?7",
        )
        .bind(name)
        .bind(pattern)
        .bind(match_kind)
        .bind(reason)
        .bind(enabled)
        .bind(rule_id)
        .bind(project_id)
        .execute(pool)
        .await?;

        Self::find_by_id(pool, project_id, rule_id).await
    }

    pub async fn delete(
        pool: &SqlitePool,
        project_id: Uuid,
        rule_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        let result =
            sqlx::query("DELETE FROM project_deny_rules WHERE id = ?1 AND project_id = ?2")
                .bind(rule_id)
                .bind(project_id)
                .execute(pool)
                .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn mark_hit(pool: &SqlitePool, rule_id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE project_deny_rules \
             SET hit_count = hit_count + 1, \
                 last_hit_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
             WHERE id = ?1",
        )
        .bind(rule_id)
        .execute(pool)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::SqlitePoolOptions;

    use super::*;

    async fn setup_pool() -> (SqlitePool, Uuid) {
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
        let project_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO projects (id, name, default_workspace_path) VALUES (?1, 'Demo', '/repo/demo')",
        )
        .bind(project_id)
        .execute(&pool)
        .await
        .unwrap();
        (pool, project_id)
    }

    #[tokio::test]
    async fn crud_and_workspace_lookup_work_as_expected() {
        let (pool, project_id) = setup_pool().await;
        let created = ProjectDenyRule::create(
            &pool,
            project_id,
            CreateProjectDenyRule {
                name: "No push to origin".to_string(),
                pattern: "git push origin".to_string(),
                match_kind: ProjectDenyRuleMatchKind::CommandContains,
                reason: "Never push directly to origin.".to_string(),
                enabled: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(created.hit_count, 0);
        assert!(created.enabled);

        ProjectDenyRule::mark_hit(&pool, created.id).await.unwrap();
        let by_workspace = ProjectDenyRule::list_enabled_for_workspace_path(&pool, "/repo/demo/")
            .await
            .unwrap();
        assert_eq!(by_workspace.len(), 1);
        assert_eq!(by_workspace[0].hit_count, 1);
        assert!(by_workspace[0].last_hit_at.is_some());

        // An empty or root workspace matches no project, even one whose
        // default path is empty.
        let blank_project = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO projects (id, name, default_workspace_path) VALUES (?1, 'Blank', '')",
        )
        .bind(blank_project)
        .execute(&pool)
        .await
        .unwrap();
        ProjectDenyRule::create(
            &pool,
            blank_project,
            CreateProjectDenyRule {
                name: "Blank".to_string(),
                pattern: "npm publish".to_string(),
                match_kind: ProjectDenyRuleMatchKind::CommandContains,
                reason: "No.".to_string(),
                enabled: true,
            },
        )
        .await
        .unwrap();
        for path in ["", "/"] {
            assert!(
                ProjectDenyRule::list_enabled_for_workspace_path(&pool, path)
                    .await
                    .unwrap()
                    .is_empty(),
                "{path:?}"
            );
        }

        let updated = ProjectDenyRule::update(
            &pool,
            project_id,
            created.id,
            UpdateProjectDenyRule {
                name: None,
                pattern: None,
                match_kind: None,
                reason: Some("Origin is read-only for agents.".to_string()),
                enabled: Some(false),
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!updated.enabled);
        assert_eq!(updated.reason, "Origin is read-only for agents.");
        assert!(
            ProjectDenyRule::list_enabled_by_project(&pool, project_id)
                .await
                .unwrap()
                .is_empty()
        );

        assert!(
            ProjectDenyRule::delete(&pool, project_id, created.id)
                .await
                .unwrap()
        );
        assert!(
            ProjectDenyRule::list_by_project(&pool, project_id)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
