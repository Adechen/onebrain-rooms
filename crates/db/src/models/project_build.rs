//! One-click packaging: a project's build command and a record of each run.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool, Type, types::Json};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ProjectBuildSettings {
    pub project_id: Uuid,
    pub command: String,
    /// Paths relative to the workspace where the build leaves its products.
    #[ts(type = "string[]")]
    pub artifact_paths: Json<Vec<String>>,
    pub updated_at: String,
    /// Not saved: worked out from the workspace because none was saved.
    #[sqlx(default)]
    #[serde(default)]
    pub detected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct UpdateProjectBuildSettings {
    pub command: String,
    #[serde(default)]
    pub artifact_paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type, TS)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum ProjectBuildStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    /// Still marked running when OneBrain stopped.
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ProjectBuildArtifact {
    pub path: String,
    #[ts(type = "number")]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ProjectBuild {
    pub id: Uuid,
    pub project_id: Uuid,
    pub session_id: Option<Uuid>,
    pub command: String,
    pub workspace_path: String,
    pub commit_sha: Option<String>,
    /// The workspace had uncommitted changes when the build started.
    pub dirty: bool,
    pub status: ProjectBuildStatus,
    pub exit_code: Option<i32>,
    pub log_tail: String,
    #[ts(type = "ProjectBuildArtifact[]")]
    pub artifacts: Json<Vec<ProjectBuildArtifact>>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

pub struct NewProjectBuild<'a> {
    pub id: Uuid,
    pub project_id: Uuid,
    pub session_id: Option<Uuid>,
    pub command: &'a str,
    pub workspace_path: &'a str,
    pub commit_sha: Option<&'a str>,
    pub dirty: bool,
}

const SELECT_BUILD: &str = "SELECT id, project_id, session_id, command, workspace_path, \
    commit_sha, dirty, status, exit_code, log_tail, artifacts, started_at, finished_at \
    FROM project_builds";

impl ProjectBuildSettings {
    pub async fn find(pool: &SqlitePool, project_id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            "SELECT project_id, command, artifact_paths, updated_at \
             FROM project_build_settings WHERE project_id = ?1",
        )
        .bind(project_id)
        .fetch_optional(pool)
        .await
    }

    pub async fn upsert(
        pool: &SqlitePool,
        project_id: Uuid,
        command: &str,
        artifact_paths: &[String],
    ) -> Result<Self, sqlx::Error> {
        sqlx::query(
            "INSERT INTO project_build_settings (project_id, command, artifact_paths) \
             VALUES (?1, ?2, ?3) \
             ON CONFLICT(project_id) DO UPDATE SET \
                 command = excluded.command, \
                 artifact_paths = excluded.artifact_paths, \
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
        )
        .bind(project_id)
        .bind(command)
        .bind(Json(artifact_paths))
        .execute(pool)
        .await?;
        Self::find(pool, project_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }
}

impl ProjectBuild {
    pub async fn find_by_id(pool: &SqlitePool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!("{SELECT_BUILD} WHERE id = ?1"))
            .bind(id)
            .fetch_optional(pool)
            .await
    }

    pub async fn list_recent(
        pool: &SqlitePool,
        project_id: Uuid,
        limit: i64,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!(
            "{SELECT_BUILD} WHERE project_id = ?1 ORDER BY started_at DESC, rowid DESC LIMIT ?2"
        ))
        .bind(project_id)
        .bind(limit)
        .fetch_all(pool)
        .await
    }

    /// Drop the project's finished builds beyond the newest `keep`, so the
    /// record does not grow with every build. Running ones always stay.
    pub async fn prune(pool: &SqlitePool, project_id: Uuid, keep: i64) -> Result<u64, sqlx::Error> {
        let result = sqlx::query(
            "DELETE FROM project_builds WHERE project_id = ?1 AND status != 'running' \
             AND id NOT IN (SELECT id FROM project_builds WHERE project_id = ?1 \
             ORDER BY started_at DESC, rowid DESC LIMIT ?2)",
        )
        .bind(project_id)
        .bind(keep)
        .execute(pool)
        .await?;
        Ok(result.rows_affected())
    }

    pub async fn list_running(pool: &SqlitePool) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(&format!("{SELECT_BUILD} WHERE status = 'running'"))
            .fetch_all(pool)
            .await
    }

    pub async fn create_running(
        pool: &SqlitePool,
        new: NewProjectBuild<'_>,
    ) -> Result<Self, sqlx::Error> {
        let id = new.id;
        sqlx::query(
            "INSERT INTO project_builds \
                 (id, project_id, session_id, command, workspace_path, commit_sha, dirty) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(id)
        .bind(new.project_id)
        .bind(new.session_id)
        .bind(new.command)
        .bind(new.workspace_path)
        .bind(new.commit_sha)
        .bind(new.dirty)
        .execute(pool)
        .await?;
        Self::find_by_id(pool, id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)
    }

    /// Record how a running build ended. A build that is no longer running
    /// is left as it is.
    pub async fn finish(
        pool: &SqlitePool,
        id: Uuid,
        status: ProjectBuildStatus,
        exit_code: Option<i32>,
        log_tail: &str,
        artifacts: &[ProjectBuildArtifact],
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query(
            "UPDATE project_builds \
             SET status = ?2, exit_code = ?3, log_tail = ?4, artifacts = ?5, \
                 finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
             WHERE id = ?1 AND status = 'running'",
        )
        .bind(id)
        .bind(status)
        .bind(exit_code)
        .bind(log_tail)
        .bind(Json(artifacts))
        .execute(pool)
        .await?;
        Self::find_by_id(pool, id).await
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
        sqlx::query("INSERT INTO projects (id, name) VALUES (?1, 'Demo')")
            .bind(project_id)
            .execute(&pool)
            .await
            .unwrap();
        (pool, project_id)
    }

    #[tokio::test]
    async fn settings_are_saved_and_replaced() {
        let (pool, project_id) = setup_pool().await;
        assert!(
            ProjectBuildSettings::find(&pool, project_id)
                .await
                .unwrap()
                .is_none()
        );
        ProjectBuildSettings::upsert(&pool, project_id, "make", &["out".to_string()])
            .await
            .unwrap();
        let settings = ProjectBuildSettings::upsert(&pool, project_id, "make app", &[])
            .await
            .unwrap();
        assert_eq!(settings.command, "make app");
        assert!(settings.artifact_paths.0.is_empty());
    }

    #[tokio::test]
    async fn only_the_newest_builds_are_kept() {
        let (pool, project_id) = setup_pool().await;
        let mut ids = Vec::new();
        for n in 0..5 {
            let build = ProjectBuild::create_running(
                &pool,
                NewProjectBuild {
                    id: Uuid::new_v4(),
                    project_id,
                    session_id: None,
                    command: "make",
                    workspace_path: "/repo",
                    commit_sha: None,
                    dirty: false,
                },
            )
            .await
            .unwrap();
            // The oldest stays running: a build in progress is never dropped.
            if n > 0 {
                ProjectBuild::finish(
                    &pool,
                    build.id,
                    ProjectBuildStatus::Succeeded,
                    Some(0),
                    "",
                    &[],
                )
                .await
                .unwrap();
            }
            ids.push(build.id);
        }

        assert_eq!(ProjectBuild::prune(&pool, project_id, 2).await.unwrap(), 2);
        let left: Vec<Uuid> = ProjectBuild::list_recent(&pool, project_id, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|build| build.id)
            .collect();
        assert_eq!(left.len(), 3);
        assert!(left.contains(&ids[0]));
        assert!(left.contains(&ids[4]) && left.contains(&ids[3]));
    }

    #[tokio::test]
    async fn a_build_is_recorded_once_and_listed_newest_first() {
        let (pool, project_id) = setup_pool().await;
        let first = ProjectBuild::create_running(
            &pool,
            NewProjectBuild {
                id: Uuid::new_v4(),
                project_id,
                session_id: None,
                command: "make",
                workspace_path: "/repo",
                commit_sha: Some("abc123"),
                dirty: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(first.status, ProjectBuildStatus::Running);
        assert_eq!(ProjectBuild::list_running(&pool).await.unwrap().len(), 1);

        let artifacts = vec![ProjectBuildArtifact {
            path: "out/app".to_string(),
            size_bytes: 42,
        }];
        let done = ProjectBuild::finish(
            &pool,
            first.id,
            ProjectBuildStatus::Succeeded,
            Some(0),
            "ok",
            &artifacts,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(done.status, ProjectBuildStatus::Succeeded);
        assert_eq!(done.artifacts.0, artifacts);
        assert!(done.finished_at.is_some());
        assert!(done.dirty);

        // Finishing again does not overwrite the result.
        let again = ProjectBuild::finish(
            &pool,
            first.id,
            ProjectBuildStatus::Interrupted,
            None,
            "",
            &[],
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(again.status, ProjectBuildStatus::Succeeded);
        assert!(ProjectBuild::list_running(&pool).await.unwrap().is_empty());

        let second = ProjectBuild::create_running(
            &pool,
            NewProjectBuild {
                id: Uuid::new_v4(),
                project_id,
                session_id: None,
                command: "make",
                workspace_path: "/repo",
                commit_sha: None,
                dirty: false,
            },
        )
        .await
        .unwrap();
        let listed = ProjectBuild::list_recent(&pool, project_id, 10)
            .await
            .unwrap();
        assert_eq!(
            listed.iter().map(|build| build.id).collect::<Vec<_>>(),
            vec![second.id, first.id]
        );
    }
}
