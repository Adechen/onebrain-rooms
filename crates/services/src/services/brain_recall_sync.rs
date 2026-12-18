//! Keeps the Brain Recall index fresh without anyone pressing the button.
//!
//! One background loop checks once a minute, starting five minutes after the
//! app opens. It syncs when the last sync is six hours old, or once new
//! messages have come in and every agent run has been over for five minutes
//! (a run that writes no message for a while still counts as busy). Times are wall
//! clock, so a Mac that slept through a check catches up once on wake. Manual
//! and background ingests share `sync`, and the ingest lock in
//! `brain_recall` runs them one at a time. Only local files are read: no model
//! is called, so a sync costs no tokens.

use std::sync::atomic::{AtomicUsize, Ordering};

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

/// How many syncs are running or waiting for the ingest lock.
static SYNCING: AtomicUsize = AtomicUsize::new(0);

pub fn is_syncing() -> bool {
    SYNCING.load(Ordering::SeqCst) > 0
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
        SYNCING.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for SyncingFlag {
    fn drop(&mut self) {
        SYNCING.fetch_sub(1, Ordering::SeqCst);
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
    /// When new chat messages last showed up or a run was last seen going.
    last_activity: Option<DateTime<Utc>>,
    /// Something changed since the last successful sync.
    dirty: bool,
    /// A run was going at the last check.
    was_running: bool,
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

    /// A running agent is activity even while it writes nothing, so the
    /// five quiet minutes start when the last run ends.
    fn note_running(&mut self, running: bool, now: DateTime<Utc>) {
        // The first check that sees no run is when it ended, as far as a
        // once-a-minute check can tell; the quiet minutes count from there.
        if running || self.was_running {
            self.last_activity = Some(now);
            self.dirty = true;
        }
        self.was_running = running;
    }

    fn succeeded(&mut self) {
        self.dirty = false;
        self.retry_after = None;
    }

    /// `dirty` stays set, so the sync runs again once the wait is over even
    /// when the last success is recent.
    fn failed(&mut self, now: DateTime<Utc>) {
        self.retry_after = Some(now + Duration::minutes(RETRY_MINUTES));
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

/// Whether any agent run is going. Waiting for an approval is not counted:
/// that can last hours and the run writes nothing meanwhile. A state set
/// before this server started is left over from a crash (no run outlives the
/// server) and would otherwise hold every sync back until that member is
/// touched again.
async fn any_run_active(app_pool: &SqlitePool, started_at: &str) -> bool {
    sqlx::query_scalar::<_, i64>(
        "SELECT EXISTS(SELECT 1 FROM chat_session_agents
         WHERE state IN ('running', 'stopping') AND updated_at >= ?)",
    )
    .bind(started_at)
    .fetch_one(app_pool)
    .await
    .map(|active| active != 0)
    .unwrap_or(false)
}

async fn tick(
    app_pool: &SqlitePool,
    started_at: &str,
    schedule: &mut Schedule,
) -> Result<(), BrainRecallError> {
    let now = Utc::now();
    schedule.note_activity(latest_chat_activity(app_pool).await, now);
    schedule.note_running(any_run_active(app_pool, started_at).await, now);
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
    match sync(&pool, Some(app_pool)).await {
        Ok(result) => {
            schedule.succeeded();
            tracing::debug!(
                "Brain Recall background sync added {} messages",
                result.messages_added
            );
        }
        Err(err) => {
            schedule.failed(Utc::now());
            tracing::warn!("Brain Recall background sync failed: {err}");
        }
    }
    Ok(())
}

/// Start the background loop. Call once, at server start.
pub fn spawn(app_pool: SqlitePool) {
    // In the format SQLite's datetime('now', 'subsec') writes.
    let started_at = Utc::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string();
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
            if let Err(err) = tick(&app_pool, &started_at, &mut schedule).await {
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

    #[tokio::test]
    async fn a_run_left_running_by_a_crash_is_not_busy() {
        let app = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE chat_session_agents (state TEXT NOT NULL, updated_at TEXT NOT NULL)",
        )
        .execute(&app)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO chat_session_agents VALUES ('running', '2026-12-18 01:00:00.000')",
        )
        .execute(&app)
        .await
        .unwrap();
        assert!(!any_run_active(&app, "2026-12-18 02:00:00.000").await);
        sqlx::query(
            "INSERT INTO chat_session_agents VALUES ('running', '2026-12-18 02:30:00.000')",
        )
        .execute(&app)
        .await
        .unwrap();
        assert!(any_run_active(&app, "2026-12-18 02:00:00.000").await);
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

    #[test]
    fn a_failed_sync_retries_after_30_minutes_even_after_a_recent_success() {
        let mut schedule = Schedule::default();
        schedule.note_activity(Some("a".into()), at(10));
        assert!(schedule.due(Some(at(0)), at(15)));
        schedule.failed(at(15));
        assert!(!schedule.due(Some(at(0)), at(30)));
        assert!(schedule.due(Some(at(0)), at(45)));
        schedule.succeeded();
        assert!(!schedule.due(Some(at(45)), at(60)));
    }

    #[test]
    fn a_silent_run_keeps_the_sync_waiting_until_five_minutes_after_it_ends() {
        let mut schedule = Schedule::default();
        schedule.note_activity(Some("a".into()), at(0));
        // The run compiles for 20 minutes without writing a message.
        for minute in 1..=20 {
            schedule.note_running(true, at(minute));
            assert!(!schedule.due(Some(at(0)), at(minute)));
        }
        // First seen idle at 21: five full minutes from there.
        schedule.note_running(false, at(21));
        assert!(!schedule.due(Some(at(0)), at(25)));
        schedule.note_running(false, at(26));
        assert!(schedule.due(Some(at(0)), at(26)));
        // A run also holds back the six-hour sync.
        let mut busy = Schedule::default();
        busy.note_running(true, at(7 * 60));
        assert!(!busy.due(Some(at(0)), at(7 * 60)));
    }
}
