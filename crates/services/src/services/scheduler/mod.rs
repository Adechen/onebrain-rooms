//! Sends scheduled messages to groups, so agents can work while nobody is at
//! the keyboard.
//!
//! The loop sleeps until the earliest due schedule (or until a schedule is
//! changed), claims each due run with a compare-and-set on `next_run_at` so it
//! fires once even if two loops race, and then posts the prompt through the
//! normal message path: mentions, queues and approvals work exactly as if you
//! had typed it. Nothing is auto-approved. Runs missed while the app was
//! closed are either skipped or run once, never replayed one by one. On macOS
//! the Mac is kept awake (idle sleep only) while any schedule is waiting and
//! the Mac is plugged in. A schedule can also pause itself, without waking an
//! agent, once the work list it was made for has nothing left to do.

pub mod cron;

use std::{path::PathBuf, sync::LazyLock, time::Duration as StdDuration};

use chrono::{DateTime, Duration, Local, Utc};
use db::models::{
    chat_message::ChatSenderType,
    chat_schedule::{
        ChatSchedule, ChatScheduleInput, ChatScheduleKind, ChatScheduleMisfire,
        ChatScheduleRunStatus,
    },
    chat_session::ChatSession,
    chat_session_agent::{ChatSessionAgent, ChatSessionAgentState},
};
use sqlx::SqlitePool;
use tokio::sync::{Notify, watch};
use uuid::Uuid;

use self::cron::CronSpec;
use super::{chat_runner::ChatRunner, work_list};

/// A run is "missed" when the app wakes up this long after it was due.
const MISSED_AFTER: i64 = 120;
/// Upper bound on one sleep, so clock changes are noticed.
const MAX_SLEEP_SECONDS: u64 = 300;
/// How often to look whether the Mac is still plugged in.
const POWER_CHECK: StdDuration = StdDuration::from_secs(30);

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Call after creating, editing or deleting a schedule.
pub fn wake_scheduler() {
    WAKE.notify_one();
}

/// Check a schedule and work out its first run after `now`.
pub fn validate(
    input: &ChatScheduleInput,
    now: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>, String> {
    if input.title.trim().is_empty() {
        return Err("Give the schedule a name.".into());
    }
    if input.prompt.trim().is_empty() {
        return Err("Write the message to send.".into());
    }
    if let Some(file) = &input.work_list_file {
        work_list::validate_file(file)?;
    }
    match input.kind {
        ChatScheduleKind::Cron => {
            let expr = input
                .cron_expr
                .as_deref()
                .ok_or("A cron schedule needs an expression.")?;
            CronSpec::parse(expr)?;
        }
        ChatScheduleKind::Every => {
            if input.every_seconds.is_none_or(|seconds| seconds < 60) {
                return Err("Repeat at most once a minute.".into());
            }
        }
        ChatScheduleKind::Once => {
            input.run_at.ok_or("A one-time schedule needs a time.")?;
        }
    }
    Ok(next_run(
        input.kind,
        input.cron_expr.as_deref(),
        input.every_seconds,
        input.run_at,
        now,
    ))
}

/// Next run strictly after `now`. Cron times are read in this Mac's time zone.
pub fn next_run(
    kind: ChatScheduleKind,
    cron_expr: Option<&str>,
    every_seconds: Option<i64>,
    run_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    match kind {
        ChatScheduleKind::Cron => CronSpec::parse(cron_expr?)
            .ok()?
            .next_after(&now.with_timezone(&Local))
            .map(|time| time.with_timezone(&Utc)),
        ChatScheduleKind::Every => Some(now + Duration::seconds(every_seconds?.max(60))),
        ChatScheduleKind::Once => run_at.filter(|at| *at > now),
    }
}

/// The next few run times, for showing in the editor.
pub fn preview(input: &ChatScheduleInput, now: DateTime<Utc>, count: usize) -> Vec<DateTime<Utc>> {
    let mut times = Vec::new();
    let mut cursor = now;
    while times.len() < count {
        match next_run(
            input.kind,
            input.cron_expr.as_deref(),
            input.every_seconds,
            input.run_at,
            cursor,
        ) {
            Some(next) => {
                times.push(next);
                cursor = next;
            }
            None => break,
        }
    }
    times
}

pub struct Scheduler {
    pool: SqlitePool,
    runner: ChatRunner,
}

impl Scheduler {
    pub fn start(pool: SqlitePool, runner: ChatRunner) {
        let scheduler = Self { pool, runner };
        tokio::spawn(async move { scheduler.run().await });
    }

    async fn run(self) {
        let (awake, wanted) = watch::channel(false);
        if cfg!(target_os = "macos") {
            tokio::spawn(keep_awake(wanted));
        }
        loop {
            let now = Utc::now();
            match ChatSchedule::due(&self.pool, now).await {
                Ok(due) => {
                    for schedule in due {
                        self.fire(schedule, now).await;
                    }
                }
                Err(err) => tracing::warn!(error = %err, "failed to read due schedules"),
            }
            awake.send_replace(ChatSchedule::count_enabled(&self.pool).await.unwrap_or(0) > 0);

            let sleep = match ChatSchedule::earliest_next(&self.pool).await {
                Ok(Some(next)) => (next - Utc::now())
                    .to_std()
                    .unwrap_or(StdDuration::ZERO)
                    .min(StdDuration::from_secs(MAX_SLEEP_SECONDS)),
                _ => StdDuration::from_secs(MAX_SLEEP_SECONDS),
            };
            tokio::select! {
                _ = tokio::time::sleep(sleep) => {}
                _ = WAKE.notified() => {}
            }
        }
    }

    async fn fire(&self, schedule: ChatSchedule, now: DateTime<Utc>) {
        let Some(due_at) = schedule.next_run_at else {
            return;
        };
        let new_next = next_run(
            schedule.kind,
            schedule.cron_expr.as_deref(),
            schedule.every_seconds,
            schedule.run_at,
            now,
        );
        match ChatSchedule::claim(&self.pool, schedule.id, due_at, new_next, now).await {
            Ok(true) => {}
            Ok(false) => return, // someone else took it, or it was edited
            Err(err) => {
                tracing::warn!(schedule_id = %schedule.id, error = %err, "failed to claim schedule");
                return;
            }
        }
        let status = self.send(&schedule, due_at, now).await;
        if let Ok((ChatScheduleRunStatus::ListDone, _)) = status
            && let Err(err) = ChatSchedule::pause_claimed(&self.pool, schedule.id, new_next).await
        {
            tracing::warn!(schedule_id = %schedule.id, error = %err, "failed to pause schedule");
        }
        let (status, message_id) = match status {
            Ok(outcome) => outcome,
            Err(err) => {
                tracing::warn!(schedule_id = %schedule.id, error = %err, "scheduled message failed");
                (ChatScheduleRunStatus::Failed, None)
            }
        };
        let _ = ChatSchedule::record_result(&self.pool, schedule.id, status, message_id).await;
    }

    async fn send(
        &self,
        schedule: &ChatSchedule,
        due_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<(ChatScheduleRunStatus, Option<Uuid>), String> {
        if schedule.misfire == ChatScheduleMisfire::Skip
            && (now - due_at).num_seconds() > MISSED_AFTER
        {
            return Ok((ChatScheduleRunStatus::SkippedMissed, None));
        }
        let busy = ChatSessionAgent::find_all_for_session(&self.pool, schedule.session_id)
            .await
            .map_err(|err| err.to_string())?
            .iter()
            .any(|member| {
                matches!(
                    member.state,
                    ChatSessionAgentState::Running | ChatSessionAgentState::Stopping
                )
            });
        if busy {
            // Do not pile up work on a group that is still busy with the last run.
            return Ok((ChatScheduleRunStatus::SkippedBusy, None));
        }
        let session = ChatSession::find_by_id(&self.pool, schedule.session_id)
            .await
            .map_err(|err| err.to_string())?
            .ok_or("the group no longer exists")?;
        if let Some(file) = &schedule.work_list_file {
            // Checked before anything is sent, so a finished list costs no
            // tokens. An unreadable list fails here instead of waking an
            // agent every time for nothing.
            let finished = work_list::is_finished(PathBuf::from(file))
                .await
                .map_err(|problem| format!("the work list cannot be used: {problem:?}"))?;
            if finished {
                return Ok((ChatScheduleRunStatus::ListDone, None));
            }
        }
        let meta = serde_json::json!({
            // Same key for the same due time, so a retry never sends twice.
            "opKey": format!("schedule-{}-{}", schedule.id, due_at.timestamp()),
            "scheduled": { "schedule_id": schedule.id, "title": schedule.title },
        });
        let result = self
            .runner
            .persist_and_dispatch_message(
                &session,
                ChatSenderType::User,
                None,
                schedule.prompt.clone(),
                Some(meta),
                Uuid::new_v4(),
            )
            .await
            .map_err(|err| err.to_string())?;
        Ok((ChatScheduleRunStatus::Sent, Some(result.message.id)))
    }
}

/// Keeps the Mac from idle-sleeping while schedules are waiting *and* it is
/// plugged in, by holding a `caffeinate` child tied to this process. On
/// battery the Mac sleeps as usual, so a forgotten schedule cannot drain it.
/// Ends when the scheduler drops its side of `wanted`.
async fn keep_awake(mut wanted: watch::Receiver<bool>) {
    let mut child: Option<tokio::process::Child> = None;
    loop {
        let waiting = *wanted.borrow_and_update();
        if let Some(running) = &mut child
            && running.try_wait().ok().flatten().is_some()
        {
            child = None;
        }
        match (waiting && on_ac_power().await, child.is_some()) {
            (true, false) => {
                child = tokio::process::Command::new("/usr/bin/caffeinate")
                    .args(["-i", "-w", &std::process::id().to_string()])
                    .kill_on_drop(true)
                    .spawn()
                    .ok();
            }
            (false, true) => {
                if let Some(mut running) = child.take() {
                    let _ = running.kill().await;
                }
            }
            _ => {}
        }
        let changed = if waiting {
            tokio::select! {
                changed = wanted.changed() => changed,
                _ = tokio::time::sleep(POWER_CHECK) => Ok(()),
            }
        } else {
            wanted.changed().await
        };
        if changed.is_err() {
            return;
        }
    }
}

async fn on_ac_power() -> bool {
    let output = tokio::process::Command::new("/usr/bin/pmset")
        .args(["-g", "batt"])
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(StdDuration::from_secs(5), output).await {
        Ok(Ok(output)) => reports_ac_power(&String::from_utf8_lossy(&output.stdout)),
        _ => false,
    }
}

/// Anything but a clear "AC Power" counts as battery.
fn reports_ac_power(pmset: &str) -> bool {
    pmset
        .lines()
        .next()
        .is_some_and(|line| line.contains("'AC Power'"))
}

#[cfg(test)]
mod tests {
    use db::models::chat_work_list::ChatWorkList;

    use super::*;

    fn input(kind: ChatScheduleKind) -> ChatScheduleInput {
        ChatScheduleInput {
            title: "Nightly review".into(),
            prompt: "@codex review today's changes".into(),
            kind,
            cron_expr: None,
            every_seconds: None,
            run_at: None,
            misfire: None,
            work_list_file: None,
            enabled: None,
        }
    }

    #[test]
    fn validation_explains_what_is_missing() {
        let now = Utc::now();
        let mut every = input(ChatScheduleKind::Every);
        every.every_seconds = Some(30);
        assert!(validate(&every, now).unwrap_err().contains("minute"));
        every.every_seconds = Some(3600);
        assert_eq!(
            validate(&every, now).unwrap(),
            Some(now + Duration::hours(1))
        );

        every.work_list_file = Some("TODO.md".into());
        assert!(validate(&every, now).unwrap_err().contains("full path"));

        let mut cron = input(ChatScheduleKind::Cron);
        cron.cron_expr = Some("61 * * * *".into());
        assert!(validate(&cron, now).is_err());

        let mut once = input(ChatScheduleKind::Once);
        once.run_at = Some(now - Duration::minutes(1));
        assert_eq!(
            validate(&once, now).unwrap(),
            None,
            "a time in the past never runs"
        );
    }

    #[tokio::test]
    async fn a_finished_list_pauses_the_schedule_without_sending() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("TODO.md");
        let session_id = Uuid::new_v4();
        ChatSession::create(
            &pool,
            &db::models::chat_session::CreateChatSession {
                title: None,
                workspace_path: Some(folder.path().display().to_string()),
                project_id: None,
                worktree_mode: None,
                skip_default_members: None,
            },
            session_id,
        )
        .await
        .unwrap();
        let scheduler = Scheduler {
            pool: pool.clone(),
            runner: ChatRunner::new(db::DBService { pool: pool.clone() }),
        };
        let mut every = input(ChatScheduleKind::Every);
        every.every_seconds = Some(3600);
        every.work_list_file = Some(file.display().to_string());
        let now = Utc::now();
        let schedule = ChatSchedule::create(&pool, session_id, &every, Some(now))
            .await
            .unwrap();
        let run = async || {
            ChatSchedule::run_now(&pool, schedule.id, now)
                .await
                .unwrap();
            let due = ChatSchedule::due(&pool, now).await.unwrap().remove(0);
            scheduler.fire(due, now).await;
            let messages: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM chat_messages WHERE sender_type = 'user'")
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            let after = ChatSchedule::find_by_id(&pool, schedule.id)
                .await
                .unwrap()
                .unwrap();
            (after.last_status.unwrap(), after.enabled, messages)
        };

        // The chat now shows another, finished list. This schedule still goes
        // by the file its prompt names.
        let other = folder.path().join("B.md");
        std::fs::write(&other, "- [x] b\n").unwrap();
        ChatWorkList::set_path(&pool, session_id, other.to_str())
            .await
            .unwrap();

        // No list yet: nothing is sent, and the schedule stays on.
        assert_eq!(run().await, (ChatScheduleRunStatus::Failed, true, 0));
        // Work left: the same due time would be sent only once, so this is
        // the one message that goes out.
        std::fs::write(&file, "- [x] a\n- [ ] b\n").unwrap();
        assert_eq!(run().await, (ChatScheduleRunStatus::Sent, true, 1));
        // The other way round: work left in the shown list does not keep a
        // schedule going whose own list is finished.
        std::fs::write(&other, "- [ ] b\n").unwrap();
        std::fs::write(&file, "- [x] a\n- [!] b\n").unwrap();
        assert_eq!(run().await, (ChatScheduleRunStatus::ListDone, false, 1));
    }

    #[test]
    fn only_a_plugged_in_mac_counts_as_ac_power() {
        assert!(reports_ac_power(
            "Now drawing from 'AC Power'\n -InternalBattery-0\t100%; charged;"
        ));
        assert!(!reports_ac_power(
            "Now drawing from 'Battery Power'\n -InternalBattery-0\t80%; discharging;"
        ));
        assert!(!reports_ac_power(""));
    }

    #[test]
    fn preview_lists_upcoming_runs_in_order() {
        let mut every = input(ChatScheduleKind::Every);
        every.every_seconds = Some(600);
        let now = Utc::now();
        let times = preview(&every, now, 3);
        assert_eq!(
            times,
            vec![
                now + Duration::minutes(10),
                now + Duration::minutes(20),
                now + Duration::minutes(30)
            ]
        );
        let mut cron = input(ChatScheduleKind::Cron);
        cron.cron_expr = Some("0 9 * * *".into());
        let days = preview(&cron, now, 3);
        assert_eq!(days.len(), 3);
        assert!(days.windows(2).all(|w| w[1] - w[0] >= Duration::hours(23)));
    }
}
