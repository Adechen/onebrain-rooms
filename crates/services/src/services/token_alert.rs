//! Tells the user once when all members together used more tokens in a day
//! than the limit set in the settings. Only a notice: nothing is stopped.

use std::{sync::Arc, time::Duration};

use chrono::{Local, NaiveDate};
use db::models::inbox_item::{InboxItem, InboxItemSeverity, UpsertInboxItem};
use sqlx::SqlitePool;
use tokio::sync::RwLock;

use super::{
    build_stats::token_cost_stats::TokenCostStatsService,
    chat_runner::ChatRunner,
    config::{Config, UiLanguage},
    inbox::InboxService,
};

/// Usage is recorded when a run ends, so checking more often gains nothing.
const TICK: Duration = Duration::from_secs(5 * 60);

fn grouped(count: i64) -> String {
    let digits = count.max(0).to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn alert_text(code: &str, used: i64, limit: i64) -> (String, String) {
    let (used, limit) = (grouped(used), grouped(limit));
    match code {
        "zh-Hant" => (
            format!("今天已用 {used} tokens"),
            format!("超過你設定的每日提醒值 {limit}。成員不會因此停止，用量明細在建置統計頁。"),
        ),
        "zh-Hans" => (
            format!("今天已用 {used} tokens"),
            format!("超过你设置的每日提醒值 {limit}。成员不会因此停止，用量明细在构建统计页。"),
        ),
        "ja" => (
            format!("今日の使用量は {used} トークンです"),
            format!("設定した 1 日の通知値 {limit} を超えました。メンバーは停止しません。"),
        ),
        "ko" => (
            format!("오늘 {used} 토큰을 사용했습니다"),
            format!("설정한 일일 알림 값 {limit}을(를) 넘었습니다. 멤버는 멈추지 않습니다."),
        ),
        "fr" => (
            format!("{used} tokens utilisés aujourd’hui"),
            format!(
                "C’est plus que votre seuil quotidien de {limit}. Les membres ne sont pas arrêtés."
            ),
        ),
        "es" => (
            format!("{used} tokens usados hoy"),
            format!("Supera tu aviso diario de {limit}. Los miembros no se detienen."),
        ),
        _ => (
            format!("{used} tokens used today"),
            format!("That is over your daily alert of {limit}. Members are not stopped."),
        ),
    }
}

/// Alert about `today` if it is over `limit` and was not alerted yet.
async fn check(
    pool: &SqlitePool,
    limit: u32,
    language: &UiLanguage,
    today: NaiveDate,
) -> Result<bool, sqlx::Error> {
    if limit == 0 {
        return Ok(false);
    }
    // With the limit in the key, raising it after an alert can alert again.
    let dedupe_key = format!("{}:{today}:{limit}", InboxItem::TOKEN_ALERT);
    let alerted: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM inbox_items WHERE dedupe_key = ?1)")
            .bind(&dedupe_key)
            .fetch_one(pool)
            .await?;
    if alerted {
        return Ok(false);
    }
    let used = TokenCostStatsService::new()
        .total_tokens_on(pool, today)
        .await?;
    if used <= i64::from(limit) {
        return Ok(false);
    }
    let code = ChatRunner::notice_language_code(pool, language).await;
    let (title, body) = alert_text(code, used, i64::from(limit));
    let item = InboxService::new()
        .upsert_item(
            pool,
            UpsertInboxItem {
                project_id: None,
                session_id: None,
                kind: InboxItem::TOKEN_ALERT.to_string(),
                severity: InboxItemSeverity::Warning,
                title,
                body: Some(body),
                source_type: InboxItem::TOKEN_ALERT.to_string(),
                source_id: Some(today.to_string()),
                dedupe_key,
            },
        )
        .await;
    Ok(item.is_some())
}

/// Start the background loop. Call once, at server start.
pub fn spawn(pool: SqlitePool, config: Arc<RwLock<Config>>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            let (limit, language) = {
                let config = config.read().await;
                (config.daily_token_alert, config.language)
            };
            if let Err(error) = check(&pool, limit, &language, Local::now().date_naive()).await {
                tracing::warn!(%error, "failed to check the daily token usage");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    #[test]
    fn numbers_are_grouped() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(12_345_678), "12,345,678");
    }

    #[tokio::test]
    async fn one_alert_a_day_for_all_chats_together() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let today = Local::now().date_naive();
        let agent = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO chat_agents (id, name, runner_type) VALUES (?1, 'claude', 'CLAUDE_CODE')",
        )
        .bind(agent)
        .execute(&pool)
        .await
        .unwrap();
        // Two chats, neither in a project.
        for input in [600, 500] {
            let session = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO chat_sessions (id, title, status) VALUES (?1, 'group', 'active')",
            )
            .bind(session)
            .execute(&pool)
            .await
            .unwrap();
            for (sender_type, sender, meta) in [
                ("user", None, r#"{"app_language":"zh-TW"}"#.to_string()),
                (
                    "agent",
                    Some(agent),
                    serde_json::json!({
                        "run_id": Uuid::new_v4(),
                        "token_usage": {
                            "input_tokens": input,
                            "output_tokens": 10,
                            "cache_read_tokens": 90_000,
                            "is_estimated": false
                        }
                    })
                    .to_string(),
                ),
            ] {
                sqlx::query(
                    "INSERT INTO chat_messages (id, session_id, sender_type, sender_id, content, meta) \
                     VALUES (?1, ?2, ?3, ?4, 'hi', ?5)",
                )
                .bind(Uuid::new_v4())
                .bind(session)
                .bind(sender_type)
                .bind(sender)
                .bind(meta)
                .execute(&pool)
                .await
                .unwrap();
            }
        }
        let language = UiLanguage::Browser;

        assert!(!check(&pool, 0, &language, today).await.unwrap());
        assert!(!check(&pool, 1_120, &language, today).await.unwrap());
        assert!(check(&pool, 1_000, &language, today).await.unwrap());
        assert!(!check(&pool, 1_000, &language, today).await.unwrap());
        // A new limit counts anew, and so does another day.
        assert!(check(&pool, 1_100, &language, today).await.unwrap());
        let tomorrow = today.succ_opt().unwrap();
        assert!(!check(&pool, 1_000, &language, tomorrow).await.unwrap());

        let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM inbox_items")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(titles, ["今天已用 1,120 tokens"; 2]);
    }
}
