use sqlx::SqlitePool;
use uuid::Uuid;

/// Where a chat's Markdown checklist is; no row means the default location.
pub struct ChatWorkList;

impl ChatWorkList {
    pub async fn path(pool: &SqlitePool, session_id: Uuid) -> Result<Option<String>, sqlx::Error> {
        sqlx::query_scalar("SELECT path FROM chat_work_lists WHERE session_id = ?1")
            .bind(session_id)
            .fetch_optional(pool)
            .await
    }

    /// `None` goes back to the default location.
    pub async fn set_path(
        pool: &SqlitePool,
        session_id: Uuid,
        path: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        match path {
            Some(path) => {
                sqlx::query(
                    "INSERT INTO chat_work_lists (session_id, path) VALUES (?1, ?2) \
                     ON CONFLICT(session_id) DO UPDATE SET path = excluded.path",
                )
                .bind(session_id)
                .bind(path)
                .execute(pool)
                .await?
            }
            None => {
                sqlx::query("DELETE FROM chat_work_lists WHERE session_id = ?1")
                    .bind(session_id)
                    .execute(pool)
                    .await?
            }
        };
        Ok(())
    }
}
