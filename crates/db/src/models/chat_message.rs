use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Sqlite, SqlitePool, Transaction, Type};
use ts_rs::TS;
use uuid::Uuid;

#[derive(Debug, Clone, Type, Serialize, Deserialize, PartialEq, TS)]
#[sqlx(type_name = "chat_sender_type", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
#[ts(use_ts_enum)]
pub enum ChatSenderType {
    User,
    Agent,
    System,
}

#[derive(Debug, Clone, FromRow, Serialize, Deserialize, TS)]
pub struct ChatMessage {
    pub id: Uuid,
    pub session_id: Uuid,
    pub sender_type: ChatSenderType,
    pub sender_id: Option<Uuid>,
    pub sender_session_agent_id: Option<Uuid>,
    pub content: String,
    #[sqlx(default)]
    pub client_op_key: Option<String>,
    #[ts(type = "string[]")]
    pub mentions: sqlx::types::Json<Vec<String>>,
    #[ts(type = "JsonValue")]
    pub meta: sqlx::types::Json<serde_json::Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateChatMessage {
    pub session_id: Uuid,
    pub sender_type: ChatSenderType,
    pub sender_id: Option<Uuid>,
    pub content: String,
    pub mentions: Vec<String>,
    pub meta: serde_json::Value,
}

/// Columns of a message as lists show it: a workflow card carries only its
/// summary, not the full card.
const LIGHTWEIGHT_COLUMNS: &str = r#"id, session_id, sender_type, sender_id, sender_session_agent_id, content, mentions,
    CASE
        WHEN json_valid(meta)
             AND json_extract(meta, '$.card_type') IN ('workflow_execution', 'workflow_plan_generation')
             AND json_extract(meta, '$.workflow_card') IS NOT NULL
        THEN json_insert(
            json_remove(meta, '$.workflow_card'),
            '$.workflow_card_summary',
            json_object(
                'execution_id', json_extract(meta, '$.workflow_card.execution_id'),
                'state', json_extract(meta, '$.workflow_card.state'),
                'is_terminal', json_extract(meta, '$.workflow_card.is_terminal'),
                'has_transcripts', json_extract(meta, '$.workflow_card.has_transcripts'),
                'execution_status', json_extract(meta, '$.workflow_card.execution_status'),
                'error_message', json_extract(meta, '$.workflow_card.error_message')
            )
        )
        ELSE meta
    END as meta,
    client_op_key,
    created_at"#;

/// Which page of a session's messages to read.
#[derive(Debug, Clone, Copy)]
pub enum MessagePage {
    /// The latest `limit` messages.
    Latest { limit: i64 },
    /// Up to `limit` messages just before `cursor`.
    Before { cursor: Uuid, limit: i64 },
    /// `cursor` and every message after it.
    Since { cursor: Uuid },
}

impl ChatMessage {
    pub async fn find_by_id(pool: &SqlitePool, id: Uuid) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, ChatMessage>(
            r#"SELECT id,
                      session_id,
                      sender_type,
                      sender_id,
                      sender_session_agent_id,
                      content,
                      mentions,
                      meta,
                      client_op_key,
                      created_at
               FROM chat_messages
               WHERE id = $1"#,
        )
        .bind(id)
        .fetch_optional(pool)
        .await
    }

    pub async fn find_idempotent_user_message(
        pool: &SqlitePool,
        session_id: Uuid,
        client_message_id: &str,
    ) -> Result<Option<Self>, sqlx::Error> {
        sqlx::query_as::<_, ChatMessage>(
            r#"SELECT messages.id,
                      messages.session_id,
                      messages.sender_type,
                      messages.sender_id,
                      messages.sender_session_agent_id,
                      messages.content,
                      messages.mentions,
                      messages.meta,
                      messages.client_op_key,
                      messages.created_at
               FROM chat_message_idempotency idempotency
               JOIN chat_messages messages ON messages.id = idempotency.message_id
               WHERE idempotency.session_id = ?1
                 AND idempotency.client_message_id = ?2"#,
        )
        .bind(session_id)
        .bind(client_message_id)
        .fetch_optional(pool)
        .await
    }

    /// Reserve a session/client message key before inserting the message in the same transaction.
    /// The mapping FK is deferred until commit, which makes concurrent retries serialize on the
    /// unique key without ever committing a duplicate message.
    pub async fn claim_idempotency_key_in_transaction(
        transaction: &mut Transaction<'_, Sqlite>,
        session_id: Uuid,
        client_message_id: &str,
        message_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        let claimed: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO chat_message_idempotency (
                 session_id, client_message_id, message_id
             )
             VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id, client_message_id) DO NOTHING
             RETURNING message_id",
        )
        .bind(session_id)
        .bind(client_message_id)
        .bind(message_id)
        .fetch_optional(&mut **transaction)
        .await?;
        Ok(claimed.is_some())
    }

    pub async fn find_by_session_id(
        pool: &SqlitePool,
        session_id: Uuid,
        limit: Option<i64>,
    ) -> Result<Vec<Self>, sqlx::Error> {
        if let Some(limit) = limit {
            sqlx::query_as::<_, ChatMessage>(
                r#"SELECT id,
                          session_id,
                          sender_type,
                          sender_id,
                          sender_session_agent_id,
                          content,
                          mentions,
                          meta,
                          client_op_key,
                          created_at
                   FROM (
                       SELECT *
                       FROM chat_messages
                       WHERE session_id = $1
                       ORDER BY created_at DESC
                       LIMIT $2
                   )
                   ORDER BY created_at ASC"#,
            )
            .bind(session_id)
            .bind(limit)
            .fetch_all(pool)
            .await
        } else {
            sqlx::query_as::<_, ChatMessage>(
                r#"SELECT id,
                          session_id,
                          sender_type,
                          sender_id,
                          sender_session_agent_id,
                          content,
                          mentions,
                          meta,
                          client_op_key,
                          created_at
                   FROM chat_messages
                   WHERE session_id = $1
                   ORDER BY created_at ASC"#,
            )
            .bind(session_id)
            .fetch_all(pool)
            .await
        }
    }

    pub async fn find_by_session_id_lightweight(
        pool: &SqlitePool,
        session_id: Uuid,
        limit: Option<i64>,
    ) -> Result<Vec<Self>, sqlx::Error> {
        let base_sql = format!(
            "SELECT {LIGHTWEIGHT_COLUMNS} FROM chat_messages WHERE session_id = ? ORDER BY created_at ASC"
        );
        if let Some(limit) = limit {
            let sql = format!("{base_sql} LIMIT ?");
            sqlx::query_as::<_, ChatMessage>(&sql)
                .bind(session_id)
                .bind(limit)
                .fetch_all(pool)
                .await
        } else {
            sqlx::query_as::<_, ChatMessage>(&base_sql)
                .bind(session_id)
                .fetch_all(pool)
                .await
        }
    }

    /// One page of a session's messages (lightweight, oldest first), and
    /// whether older messages exist before it. Messages are ordered by
    /// `created_at`, then by insertion order for equal times, so pages never
    /// skip or repeat a message. A cursor that is not in the session gives
    /// `None`.
    pub async fn find_page(
        pool: &SqlitePool,
        session_id: Uuid,
        page: MessagePage,
    ) -> Result<Option<(Vec<Self>, bool)>, sqlx::Error> {
        let cursor = match page {
            MessagePage::Latest { .. } => None,
            MessagePage::Before { cursor, .. } | MessagePage::Since { cursor } => {
                let row: Option<(String, i64)> = sqlx::query_as(
                    "SELECT created_at, rowid FROM chat_messages WHERE id = ? AND session_id = ?",
                )
                .bind(cursor)
                .bind(session_id)
                .fetch_optional(pool)
                .await?;
                match row {
                    Some(row) => Some(row),
                    None => return Ok(None),
                }
            }
        };
        // Row values let SQLite use the (session_id, created_at) index for
        // the range in both directions.
        const OLDER: &str = "(created_at, rowid) < (?, ?)";
        const FROM_CURSOR: &str = "(created_at, rowid) >= (?, ?)";
        match page {
            MessagePage::Latest { limit } | MessagePage::Before { limit, .. } => {
                let limit = limit.max(1);
                let older_filter = if cursor.is_some() {
                    format!(" AND {OLDER}")
                } else {
                    String::new()
                };
                let sql = format!(
                    "SELECT {LIGHTWEIGHT_COLUMNS} FROM chat_messages \
                     WHERE session_id = ?{older_filter} \
                     ORDER BY created_at DESC, rowid DESC LIMIT ?"
                );
                let mut query = sqlx::query_as::<_, ChatMessage>(&sql).bind(session_id);
                if let Some((created_at, rowid)) = &cursor {
                    query = query.bind(created_at).bind(rowid);
                }
                let mut rows = query.bind(limit + 1).fetch_all(pool).await?;
                let has_more = rows.len() as i64 > limit;
                rows.truncate(limit as usize);
                rows.reverse();
                Ok(Some((rows, has_more)))
            }
            MessagePage::Since { .. } => {
                let (created_at, rowid) = cursor.expect("a since page has a cursor");
                let sql = format!(
                    "SELECT {LIGHTWEIGHT_COLUMNS} FROM chat_messages \
                     WHERE session_id = ? AND {FROM_CURSOR} \
                     ORDER BY created_at ASC, rowid ASC"
                );
                let rows = sqlx::query_as::<_, ChatMessage>(&sql)
                    .bind(session_id)
                    .bind(&created_at)
                    .bind(rowid)
                    .fetch_all(pool)
                    .await?;
                let older: Option<(i64,)> = sqlx::query_as(&format!(
                    "SELECT 1 FROM chat_messages WHERE session_id = ? AND {OLDER} LIMIT 1"
                ))
                .bind(session_id)
                .bind(&created_at)
                .bind(rowid)
                .fetch_optional(pool)
                .await?;
                Ok(Some((rows, older.is_some())))
            }
        }
    }

    pub async fn create(
        pool: &SqlitePool,
        data: &CreateChatMessage,
        id: Uuid,
    ) -> Result<Self, sqlx::Error> {
        let mentions_json = sqlx::types::Json(data.mentions.clone());
        let meta_json = sqlx::types::Json(data.meta.clone());
        let sender_session_agent_id = data
            .meta
            .get("session_agent_id")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| Uuid::parse_str(value).ok());

        sqlx::query_as::<_, ChatMessage>(
            r#"INSERT INTO chat_messages (
                   id, session_id, sender_type, sender_id, sender_session_agent_id,
                   content, mentions, meta, client_op_key
               )
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
               RETURNING id,
                         session_id,
                         sender_type,
                         sender_id,
                         sender_session_agent_id,
                         content,
                         mentions,
                         meta,
                         client_op_key,
                         created_at"#,
        )
        .bind(id)
        .bind(data.session_id)
        .bind(data.sender_type.clone())
        .bind(data.sender_id)
        .bind(sender_session_agent_id)
        .bind(&data.content)
        .bind(mentions_json)
        .bind(meta_json)
        .bind(data.meta.get("opKey").and_then(serde_json::Value::as_str))
        .fetch_one(pool)
        .await
    }

    pub async fn create_in_transaction(
        transaction: &mut Transaction<'_, Sqlite>,
        data: &CreateChatMessage,
        id: Uuid,
    ) -> Result<Self, sqlx::Error> {
        let mentions_json = sqlx::types::Json(data.mentions.clone());
        let meta_json = sqlx::types::Json(data.meta.clone());
        let sender_session_agent_id = data
            .meta
            .get("session_agent_id")
            .and_then(serde_json::Value::as_str)
            .and_then(|value| Uuid::parse_str(value).ok());

        sqlx::query_as::<_, ChatMessage>(
            r#"INSERT INTO chat_messages (
                   id, session_id, sender_type, sender_id, sender_session_agent_id,
                   content, mentions, meta, client_op_key
               )
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
               RETURNING id,
                         session_id,
                         sender_type,
                         sender_id,
                         sender_session_agent_id,
                         content,
                         mentions,
                         meta,
                         client_op_key,
                         created_at"#,
        )
        .bind(id)
        .bind(data.session_id)
        .bind(data.sender_type.clone())
        .bind(data.sender_id)
        .bind(sender_session_agent_id)
        .bind(&data.content)
        .bind(mentions_json)
        .bind(meta_json)
        .bind(data.meta.get("opKey").and_then(serde_json::Value::as_str))
        .fetch_one(&mut **transaction)
        .await
    }

    pub async fn delete(pool: &SqlitePool, id: Uuid) -> Result<u64, sqlx::Error> {
        let result = sqlx::query!("DELETE FROM chat_messages WHERE id = $1", id)
            .execute(pool)
            .await?;
        Ok(result.rows_affected())
    }

    pub async fn update_meta(
        pool: &SqlitePool,
        id: Uuid,
        meta: serde_json::Value,
    ) -> Result<u64, sqlx::Error> {
        let meta_str = serde_json::to_string(&meta).unwrap_or_default();
        let result = sqlx::query("UPDATE chat_messages SET meta = $1 WHERE id = $2")
            .bind(meta_str)
            .bind(id)
            .execute(pool)
            .await?;
        Ok(result.rows_affected())
    }

    pub async fn update_content_and_meta(
        pool: &SqlitePool,
        id: Uuid,
        content: &str,
        meta: serde_json::Value,
    ) -> Result<Self, sqlx::Error> {
        let meta_str = serde_json::to_string(&meta).unwrap_or_default();
        sqlx::query_as::<_, ChatMessage>(
            r#"UPDATE chat_messages
               SET content = ?1, meta = ?2
               WHERE id = ?3
               RETURNING id, session_id, sender_type, sender_id, sender_session_agent_id,
                         content, mentions, meta, client_op_key, created_at"#,
        )
        .bind(content)
        .bind(meta_str)
        .bind(id)
        .fetch_one(pool)
        .await
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use crate::{
        models::chat_session::{ChatSession, CreateChatSession},
        run_migrations,
    };

    async fn session_with_messages(count: usize) -> (SqlitePool, Uuid, Vec<Uuid>) {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("create sqlite memory pool");
        run_migrations(&pool).await.expect("run migrations");
        let session = ChatSession::create(
            &pool,
            &CreateChatSession {
                title: Some("paging".to_string()),
                workspace_path: None,
                project_id: None,
                worktree_mode: None,
                skip_default_members: None,
            },
            Uuid::new_v4(),
        )
        .await
        .expect("create session");
        let mut ids = Vec::new();
        for index in 0..count {
            let message = ChatMessage::create(
                &pool,
                &CreateChatMessage {
                    session_id: session.id,
                    sender_type: ChatSenderType::User,
                    sender_id: None,
                    content: format!("message {index}"),
                    mentions: Vec::new(),
                    meta: serde_json::json!({}),
                },
                Uuid::new_v4(),
            )
            .await
            .expect("create message");
            ids.push(message.id);
        }
        // Equal timestamps for all: the order must still follow insertion.
        sqlx::query("UPDATE chat_messages SET created_at = '2026-12-13 12:00:00.000'")
            .execute(&pool)
            .await
            .expect("same timestamp");
        (pool, session.id, ids)
    }

    fn ids_of(messages: &[ChatMessage]) -> Vec<Uuid> {
        messages.iter().map(|message| message.id).collect()
    }

    #[tokio::test]
    async fn pages_walk_back_without_gaps_or_repeats_even_with_equal_timestamps() {
        let (pool, session_id, ids) = session_with_messages(7).await;

        let (latest, has_more) =
            ChatMessage::find_page(&pool, session_id, MessagePage::Latest { limit: 3 })
                .await
                .unwrap()
                .unwrap();
        assert_eq!(ids_of(&latest), ids[4..7].to_vec());
        assert!(has_more);

        let (middle, has_more) = ChatMessage::find_page(
            &pool,
            session_id,
            MessagePage::Before {
                cursor: ids[4],
                limit: 3,
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ids_of(&middle), ids[1..4].to_vec());
        assert!(has_more);

        let (first, has_more) = ChatMessage::find_page(
            &pool,
            session_id,
            MessagePage::Before {
                cursor: ids[1],
                limit: 3,
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ids_of(&first), ids[0..1].to_vec());
        assert!(!has_more);

        // Exactly `limit` left: no more after them.
        let (exact, has_more) = ChatMessage::find_page(
            &pool,
            session_id,
            MessagePage::Before {
                cursor: ids[3],
                limit: 3,
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ids_of(&exact), ids[0..3].to_vec());
        assert!(!has_more);
    }

    #[tokio::test]
    async fn since_returns_the_cursor_and_everything_after_it() {
        let (pool, session_id, ids) = session_with_messages(5).await;
        let (since, has_more) =
            ChatMessage::find_page(&pool, session_id, MessagePage::Since { cursor: ids[2] })
                .await
                .unwrap()
                .unwrap();
        assert_eq!(ids_of(&since), ids[2..5].to_vec());
        assert!(has_more);

        let (all, has_more) =
            ChatMessage::find_page(&pool, session_id, MessagePage::Since { cursor: ids[0] })
                .await
                .unwrap()
                .unwrap();
        assert_eq!(ids_of(&all), ids);
        assert!(!has_more);
    }

    #[tokio::test]
    async fn a_cursor_from_another_session_or_unknown_gives_none() {
        let (pool, session_id, ids) = session_with_messages(2).await;
        let other = ChatSession::create(
            &pool,
            &CreateChatSession {
                title: Some("other".to_string()),
                workspace_path: None,
                project_id: None,
                worktree_mode: None,
                skip_default_members: None,
            },
            Uuid::new_v4(),
        )
        .await
        .expect("create other session");
        // A message of this session is not a cursor in another one.
        assert!(
            ChatMessage::find_page(&pool, other.id, MessagePage::Since { cursor: ids[0] })
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            ChatMessage::find_page(
                &pool,
                session_id,
                MessagePage::Before {
                    cursor: Uuid::new_v4(),
                    limit: 5
                },
            )
            .await
            .unwrap()
            .is_none()
        );
        // An empty session has an empty latest page.
        let (pool, session_id, _) = session_with_messages(0).await;
        let (empty, has_more) =
            ChatMessage::find_page(&pool, session_id, MessagePage::Latest { limit: 5 })
                .await
                .unwrap()
                .unwrap();
        assert!(empty.is_empty());
        assert!(!has_more);
    }

    #[tokio::test]
    async fn page_queries_use_the_session_created_at_index_range() {
        let (pool, session_id, ids) = session_with_messages(3).await;
        let (created_at, rowid): (String, i64) =
            sqlx::query_as("SELECT created_at, rowid FROM chat_messages WHERE id = ?")
                .bind(ids[1])
                .fetch_one(&pool)
                .await
                .unwrap();
        for (filter, expected) in [
            ("(created_at, rowid) < (?, ?)", "created_at<?"),
            ("(created_at, rowid) >= (?, ?)", "created_at>?"),
        ] {
            let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(&format!(
                "EXPLAIN QUERY PLAN SELECT id FROM chat_messages WHERE session_id = ? AND {filter}"
            ))
            .bind(session_id)
            .bind(&created_at)
            .bind(rowid)
            .fetch_all(&pool)
            .await
            .unwrap();
            let detail = plan
                .iter()
                .map(|row| row.3.clone())
                .collect::<Vec<_>>()
                .join(" | ");
            assert!(
                detail.contains("idx_chat_messages_session_created_at")
                    && detail.contains(expected),
                "{filter}: {detail}"
            );
        }
    }
}
