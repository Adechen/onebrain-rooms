//! What reviewers said about each commit of a chat's workspace.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool, Type};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type, TS)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum CommitReviewVerdict {
    Requested,
    Passed,
    ChangesRequested,
}

#[derive(Debug, Clone, FromRow)]
pub struct CommitReview {
    pub id: Uuid,
    pub session_id: Uuid,
    pub commit_sha: String,
    /// Member name, or `you` for the user.
    pub reviewer: String,
    /// The reviewer, or the member who asked for the review.
    pub recorded_by: String,
    pub verdict: CommitReviewVerdict,
    pub message_id: Option<Uuid>,
    pub created_at: String,
}

pub struct NewCommitReview<'a> {
    pub session_id: Uuid,
    pub commit_sha: &'a str,
    pub reviewer: &'a str,
    pub recorded_by: &'a str,
    pub verdict: CommitReviewVerdict,
    pub message_id: Option<Uuid>,
}

impl CommitReview {
    pub async fn create(pool: &SqlitePool, new: NewCommitReview<'_>) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO commit_reviews \
                 (id, session_id, commit_sha, reviewer, recorded_by, verdict, message_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(Uuid::new_v4())
        .bind(new.session_id)
        .bind(new.commit_sha)
        .bind(new.reviewer)
        .bind(new.recorded_by)
        .bind(new.verdict)
        .bind(new.message_id)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// The chats in which a commit was ever sent for review or judged.
    pub async fn session_ids(pool: &SqlitePool) -> Result<Vec<Uuid>, sqlx::Error> {
        sqlx::query_scalar("SELECT DISTINCT session_id FROM commit_reviews")
            .fetch_all(pool)
            .await
    }

    /// Every row of a chat, oldest first.
    pub async fn list_for_session(
        pool: &SqlitePool,
        session_id: Uuid,
    ) -> Result<Vec<Self>, sqlx::Error> {
        sqlx::query_as::<_, Self>(
            "SELECT id, session_id, commit_sha, reviewer, recorded_by, verdict, message_id, \
                 created_at \
             FROM commit_reviews WHERE session_id = ?1 ORDER BY rowid",
        )
        .bind(session_id)
        .fetch_all(pool)
        .await
    }
}
