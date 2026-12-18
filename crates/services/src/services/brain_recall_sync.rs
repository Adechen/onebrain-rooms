//! Keeps the Brain Recall index fresh without anyone pressing the button.
//!
//! One background loop checks once a minute, starting five minutes after the
//! app opens. It syncs when the last sync is six hours old, or when the group
//! chat has been quiet for five minutes after new messages. Times are wall
//! clock, so a Mac that slept through a check catches up once on wake. Manual
//! and background ingests share `sync`, and the ingest lock in
//! `brain_recall` runs them one at a time. Only local files are read: no model
//! is called, so a sync costs no tokens.

use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Duration, Utc};
use sqlx::SqlitePool;

use super::brain_recall::{
    self, BrainRecallError, BrainRecallIngestResponse, META_AUTO_SYNC, META_LAST_SYNC_ERROR,
    META_LAST_SYNCED_AT, meta_get, meta_set,
};

const START_DELAY: std::time::Duration = std::time::Duration::from_secs(5 * 60);
const TICK: std::time::Duration = std::time::Duration::from_secs(60);
const QUIET_MINUTES: i64 = 5;
const FALLBACK_HOURS: i64 = 6;
const RETRY_MINUTES: i64 = 30;

static SYNCING: AtomicBool = AtomicBool::new(false);

pub fn is_syncing() -> bool {
    SYNCING.load(Ordering::SeqCst)
}

/// The user's choice when they made one; otherwise on for anyone who has
/// already built an index, and off (manual first) for everyone else.
pub async fn auto_sync_enabled(pool: &SqlitePool) -> Result<bool, sqlx::Error> {
    match meta_get(pool, META_AUTO_SYNC).await?.as_deref() {
        Some("1") => Ok(true),
        Some(_) => Ok(false),
        None => {
            let any: Option<i64> = sqlx::query_scalar("SELECT 1 FROM messages LIMIT 1")
                .fetch_optional(pool)
                .await?;
            Ok(any.is_some())
        }
    }
}

pub async fn set_auto_sync(pool: &SqlitePool, enabled: bool) -> Result<(), sqlx::Error> {
    meta_set(pool, META_AUTO_SYNC, Some(if enabled { "1" } else { "0" })).await
}

struct SyncingFlag;

impl SyncingFlag {
    fn raise() -> Self {
        SYNCING.store(true, Ordering::SeqCst);
        Self
    }
}

impl Drop for SyncingFlag {
    fn drop(&mut self) {
        SYNCING.store(false, Ordering::SeqCst);
    }
}

/// Run one ingest and record when it finished, or why it failed.
pub async fn sync(
    pool: &SqlitePool,
    app_pool: Option<&SqlitePool>,
) -> Result<BrainRecallIngestResponse, BrainRecallError> {
    let _flag = SyncingFlag::raise();
    let result = brain_recall::ingest_all(pool, app_pool).await;
    match &result {
        Ok(_) => {
            meta_set(pool, META_LAST_SYNCED_AT, Some(&Utc::now().to_rfc3339())).await?;
            meta_set(pool, META_LAST_SYNC_ERROR, None).await?;
        }
        Err(err) => {
            meta_set(pool, META_LAST_SYNC_ERROR, Some(&err.to_string())).await?;
        }
    }
    result
}

/// What the loop remembers between ticks.
#[derive(Debug, Default)]
struct Schedule {
    /// The newest chat message seen so far.
    seen_activity: Option<String>,
    /// When new chat messages last showed up.
    last_activity: Option<DateTime<Utc>>,
    /// New messages arrived since the last sync.
    dirty: bool,
    /// After a failed sync, wait until then before trying again.
    retry_after: Option<DateTime<Utc>>,
}

impl Schedule {
    fn note_activity(&mut self, latest: Option<String>, now: DateTime<Utc>) {
        if latest.is_some() && latest != self.seen_activity {
            self.seen_activity = latest;
            self.last_activity = Some(now);
            self.dirty = true;
        }
    }

    /// Sync when the chat is quiet and either it changed or the last sync is
    /// old. A busy chat defers even the six-hour sync until it goes quiet.
    fn due(&self, last_synced_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
        if self.retry_after.is_some_and(|at| now < at) {
            return false;
        }
        let quiet = self
            .last_activity
            .is_none_or(|at| now - at >= Duration::minutes(QUIET_MINUTES));
        let stale = last_synced_at.is_none_or(|at| now - at >= Duration::hours(FALLBACK_HOURS));
        quiet && (self.dirty || stale)
    }
}

async fn latest_chat_activity(app_pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar::<_, Option<String>>("SELECT MAX(created_at) FROM chat_messages")
        .fetch_one(app_pool)
        .await
        .ok()
        .flatten()
}

async fn tick(app_pool: &SqlitePool, schedule: &mut Schedule) -> Result<(), BrainRecallError> {
    let now = Utc::now();
    schedule.note_activity(latest_chat_activity(app_pool).await, now);
    let pool = brain_recall::shared_recall_pool().await?;
    if !auto_sync_enabled(&pool).await? {
        return Ok(());
    }
    let last_synced_at = meta_get(&pool, META_LAST_SYNCED_AT)
        .await?
        .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
        .map(|at| at.with_timezone(&Utc));
    if !schedule.due(last_synced_at, now) {
        return Ok(());
    }
    schedule.dirty = false;
    match sync(&pool, Some(app_pool)).await {
        Ok(result) => {
            schedule.retry_after = None;
            tracing::debug!(
                "Brain Recall background sync added {} messages",
                result.messages_added
            );
        }
        Err(err) => {
            schedule.retry_after = Some(Utc::now() + Duration::minutes(RETRY_MINUTES));
            tracing::warn!("Brain Recall background sync failed: {err}");
        }
    }
    Ok(())
}

/// Start the background loop. Call once, at server start.
pub fn spawn(app_pool: SqlitePool) {
    tokio::spawn(async move {
        // Messages already there at start are not new activity.
        let mut schedule = Schedule {
            seen_activity: latest_chat_activity(&app_pool).await,
            ..Default::default()
        };
        tokio::time::sleep(START_DELAY).await;
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if let Err(err) = tick(&app_pool, &mut schedule).await {
                tracing::warn!("Brain Recall background check failed: {err}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: i64) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-18T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
            + Duration::minutes(minutes)
    }

    #[test]
    fn a_recent_sync_with_no_new_messages_is_not_due() {
        let schedule = Schedule::default();
        assert!(!schedule.due(Some(at(0)), at(60)));
        assert!(schedule.due(Some(at(0)), at(6 * 60)));
        assert!(schedule.due(None, at(0)));
    }

    #[test]
    fn new_messages_sync_after_five_quiet_minutes() {
        let mut schedule = Schedule::default();
        schedule.note_activity(Some("a".into()), at(10));
        assert!(!schedule.due(Some(at(0)), at(12)));
        schedule.note_activity(Some("b".into()), at(13));
        assert!(!schedule.due(Some(at(0)), at(17)));
        assert!(schedule.due(Some(at(0)), at(18)));
        // The same newest message again is not new activity.
        schedule.dirty = false;
        schedule.note_activity(Some("b".into()), at(19));
        assert!(!schedule.due(Some(at(18)), at(30)));
    }

    #[test]
    fn a_busy_chat_defers_the_six_hour_sync_and_a_failure_waits_to_retry() {
        let mut schedule = Schedule::default();
        schedule.note_activity(Some("a".into()), at(7 * 60));
        assert!(!schedule.due(Some(at(0)), at(7 * 60 + 1)));
        assert!(schedule.due(Some(at(0)), at(7 * 60 + 5)));
        schedule.retry_after = Some(at(8 * 60));
        assert!(!schedule.due(Some(at(0)), at(7 * 60 + 30)));
        assert!(schedule.due(Some(at(0)), at(8 * 60)));
    }
}
