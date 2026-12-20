//! Tells the user when a running member has shown no progress for a while.
//!
//! Only a reminder: the user stops the run or keeps waiting. Claude Code sends
//! a heartbeat every 30 seconds while a command runs, so a command that never
//! ends looks alive to the inactivity timeout. Here heartbeats do not count.

use std::{future::Future, time::Duration};

use db::models::{
    inbox_item::{InboxItemSeverity, UpsertInboxItem},
    workflow_step::WorkflowStep,
};
use tokio::{sync::broadcast::error::RecvError, time::Instant};

use super::*;

/// How long without progress before each reminder.
const REMIND_AFTER: [Duration; 2] = [Duration::from_secs(10 * 60), Duration::from_secs(30 * 60)];

/// The run a reminder is about.
#[derive(Debug, Clone)]
pub(crate) struct StallWatch {
    pub(crate) session_id: Uuid,
    pub(crate) run_id: Uuid,
    pub(crate) member_name: String,
    pub(crate) work: StalledWork,
}

/// What the run does, which decides how the user can stop it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StalledWork {
    /// Answers in the chat.
    Reply { session_agent_id: Uuid },
    /// Works on a workflow step.
    WorkflowStep(Uuid),
    /// Writes a workflow plan, which nothing but its own end stops.
    WorkflowPlan,
}

impl StallWatch {
    /// The source of its inbox items: what the user would stop.
    fn source(&self) -> (&'static str, Uuid) {
        match self.work {
            StalledWork::Reply { .. } => ("chat_run_stall", self.run_id),
            StalledWork::WorkflowStep(step_id) => ("workflow_step_stall", step_id),
            StalledWork::WorkflowPlan => ("workflow_plan_stall", self.run_id),
        }
    }
}

/// Whether `msg` only says that a command is still running.
fn is_heartbeat(msg: &LogMsg) -> bool {
    let LogMsg::Stdout(text) = msg else {
        return false;
    };
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();
    lines.peek().is_some()
        && lines.all(|line| {
            // The prefix check keeps every other line from being parsed.
            line.starts_with(r#"{"type":"tool_progress""#)
                && serde_json::from_str::<serde_json::Value>(line)
                    .is_ok_and(|value| value["heartbeat"] == true)
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    /// No progress for this long.
    Silent(Duration),
    /// Progress again after a reminder.
    Resumed,
    /// The run ended.
    Ended,
}

/// Follow one run until it ends, reporting each change through `report`. For
/// [`Progress::Silent`], `report` returns how long the run has really been
/// expected to progress when that is shorter, as after waiting for an
/// approval; the clock then goes on from there. `None` leaves it as it is.
async fn watch_progress<F, R>(
    mut receiver: broadcast::Receiver<LogMsg>,
    remind_after: &[Duration],
    mut report: F,
) where
    F: FnMut(Progress) -> R,
    R: Future<Output = Option<Duration>>,
{
    let mut last_progress = Instant::now();
    let mut reminded = 0;
    loop {
        let next = remind_after.get(reminded).copied();
        let received = match next {
            Some(after) => tokio::time::timeout_at(last_progress + after, receiver.recv())
                .await
                .ok(),
            None => Some(receiver.recv().await),
        };
        match received {
            None => {
                match report(Progress::Silent(next.unwrap_or_default())).await {
                    None => reminded += 1,
                    Some(running_for) => {
                        let now = Instant::now();
                        last_progress = now.checked_sub(running_for).unwrap_or(now);
                        reminded = 0;
                    }
                }
            }
            Some(Ok(LogMsg::Finished) | Err(RecvError::Closed)) => {
                report(Progress::Ended).await;
                return;
            }
            Some(Ok(msg)) if is_heartbeat(&msg) => {}
            Some(Ok(_) | Err(RecvError::Lagged(_))) => {
                last_progress = Instant::now();
                if reminded > 0 {
                    reminded = 0;
                    report(Progress::Resumed).await;
                }
            }
        }
    }
}

/// The reminder's title and body in the language the member answers in. The
/// body offers to stop only what can be stopped.
fn reminder_text(code: &str, name: &str, minutes: u64, can_stop: bool) -> (String, String) {
    let (title, body, choice) = match code {
        "zh-Hant" => (
            format!("{name} 已 {minutes} 分鐘沒有新進度"),
            "可能卡住了，也可能在等一個很久的指令。",
            "你可以停止它，或繼續等。",
        ),
        "zh-Hans" => (
            format!("{name} 已 {minutes} 分钟没有新进度"),
            "可能卡住了，也可能在等一个很久的命令。",
            "你可以停止它，或继续等。",
        ),
        "ja" => (
            format!("{name} は {minutes} 分間進捗がありません"),
            "止まっているか、長いコマンドを待っている可能性があります。",
            "停止するか、そのまま待てます。",
        ),
        "ko" => (
            format!("{name}: {minutes}분 동안 새로운 진행이 없습니다"),
            "멈췄거나 오래 걸리는 명령을 기다리는 중일 수 있습니다.",
            " 중지하거나 계속 기다릴 수 있습니다.",
        ),
        "fr" => (
            format!("{name} : aucun progrès depuis {minutes} minutes"),
            "Il est peut-être bloqué, ou attend une longue commande.",
            " Vous pouvez l’arrêter ou continuer d’attendre.",
        ),
        "es" => (
            format!("{name}: sin avances desde hace {minutes} minutos"),
            "Puede estar bloqueado o esperando un comando largo.",
            " Puedes detenerlo o seguir esperando.",
        ),
        _ => (
            format!("{name} has made no progress for {minutes} minutes"),
            "It may be stuck, or waiting for a long command.",
            " Stop it, or keep waiting.",
        ),
    };
    let choice = if can_stop { choice } else { "" };
    (title, format!("{body}{choice}"))
}

async fn clear_reminders(pool: &sqlx::SqlitePool, watch: &StallWatch) {
    let (source_type, source_id) = watch.source();
    if let Err(error) =
        InboxItem::archive_by_source(pool, source_type, &source_id.to_string()).await
    {
        tracing::warn!(run_id = %watch.run_id, %error, "failed to clear stall reminders");
    }
}

/// How long the run has not been waiting for the user: zero while it waits
/// for an approval.
async fn running_for(
    pool: &sqlx::SqlitePool,
    watch: &StallWatch,
) -> Result<Duration, sqlx::Error> {
    let since = match watch.work {
        StalledWork::Reply { session_agent_id } => {
            ChatSessionAgent::find_by_id(pool, session_agent_id)
                .await?
                .filter(|member| member.state == ChatSessionAgentState::Running)
                // Set whenever the state changes, so also when an approval
                // is settled.
                .map(|member| member.updated_at)
        }
        // A workflow leaves the member's state alone, so ask for the
        // approvals themselves. Pending ones come first, without a time.
        StalledWork::WorkflowStep(_) | StalledWork::WorkflowPlan => {
            match sqlx::query_scalar::<_, Option<chrono::DateTime<Utc>>>(
                "SELECT CASE WHEN status = 'pending' THEN NULL ELSE resolved_at END \
                 FROM chat_executor_approval_requests WHERE run_id = ?1 \
                 ORDER BY status = 'pending' DESC, resolved_at DESC LIMIT 1",
            )
            .bind(watch.run_id)
            .fetch_optional(pool)
            .await?
            {
                None => return Ok(Duration::MAX),
                Some(settled_at) => settled_at,
            }
        }
    };
    Ok(since.map_or(Duration::ZERO, |since| {
        (Utc::now() - since).to_std().unwrap_or_default()
    }))
}

/// Remind the user about `watch`, unless it has not been running for all of
/// `silent_for`: it waits for an approval, or waited for one until recently.
/// Then returns how long it has been running.
async fn remind(
    pool: &sqlx::SqlitePool,
    watch: &StallWatch,
    language_code: &str,
    silent_for: Duration,
) -> Option<Duration> {
    let running_for = running_for(pool, watch).await.unwrap_or_else(|error| {
        tracing::warn!(run_id = %watch.run_id, %error, "failed to check a silent run");
        Duration::ZERO
    });
    if running_for < silent_for {
        clear_reminders(pool, watch).await;
        return Some(running_for);
    }
    let project_id = ChatSession::find_by_id(pool, watch.session_id)
        .await
        .ok()
        .flatten()
        .and_then(|session| session.project_id);
    let mut name = watch
        .member_name
        .trim()
        .trim_start_matches('@')
        .to_string();
    if let StalledWork::WorkflowStep(step_id) = watch.work
        && let Ok(Some(step)) = WorkflowStep::find_by_id(pool, step_id).await
    {
        name = format!("{name} · {}", step.title.trim());
    }
    let (title, body) = reminder_text(
        language_code,
        &name,
        silent_for.as_secs() / 60,
        watch.work != StalledWork::WorkflowPlan,
    );
    let (source_type, source_id) = watch.source();
    // Only the newest reminder of a run stays.
    clear_reminders(pool, watch).await;
    InboxService::new()
        .upsert_item(
            pool,
            UpsertInboxItem {
                project_id,
                session_id: Some(watch.session_id),
                kind: InboxItem::CHAT_AGENT_STALLED.to_string(),
                severity: InboxItemSeverity::Warning,
                title,
                body: Some(body),
                source_type: source_type.to_string(),
                source_id: Some(source_id.to_string()),
                // A key of its own each time: one already read stays read.
                dedupe_key: format!("agent_stalled:{}:{}", watch.run_id, Uuid::new_v4()),
            },
        )
        .await;
    None
}

/// Watch a run until it ends. `receiver` must be subscribed before the run can
/// finish. Without a `language_code`, reminders use the one for notices.
pub(crate) fn spawn_stall_watch(
    pool: sqlx::SqlitePool,
    receiver: broadcast::Receiver<LogMsg>,
    watch: StallWatch,
    language_code: Option<&'static str>,
) {
    tokio::spawn(async move {
        watch_progress(receiver, &REMIND_AFTER, |progress| {
            let (pool, watch) = (&pool, &watch);
            async move {
                match progress {
                    Progress::Silent(silent_for) => {
                        let language_code = match language_code {
                            Some(code) => code,
                            None => {
                                let language =
                                    config::load_config_from_file(&config_path()).await.language;
                                ChatRunner::notice_language_code(pool, &language).await
                            }
                        };
                        remind(pool, watch, language_code, silent_for).await
                    }
                    Progress::Resumed | Progress::Ended => {
                        clear_reminders(pool, watch).await;
                        None
                    }
                }
            }
        })
        .await;
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use super::*;

    const HEARTBEAT: &str = r#"{"type":"tool_progress","tool_use_id":"t-heartbeat-0","tool_name":"Bash","elapsed_time_seconds":30,"heartbeat":true}"#;

    fn stdout(text: &str) -> LogMsg {
        LogMsg::Stdout(text.to_string())
    }

    #[test]
    fn only_a_chunk_of_nothing_but_heartbeats_is_one() {
        assert!(is_heartbeat(&stdout(&format!("{HEARTBEAT}\n"))));
        assert!(is_heartbeat(&stdout(&format!("{HEARTBEAT}\n{HEARTBEAT}\n"))));
        assert!(!is_heartbeat(&stdout(&format!(
            "{HEARTBEAT}\n{{\"type\":\"assistant\"}}\n"
        ))));
        assert!(!is_heartbeat(&stdout(
            r#"{"type":"tool_progress","tool_name":"Bash"}"#
        )));
        assert!(!is_heartbeat(&stdout("\n")));
        assert!(!is_heartbeat(&LogMsg::Stderr(HEARTBEAT.to_string())));
    }

    #[test]
    fn the_reminder_speaks_the_members_language() {
        assert_eq!(
            reminder_text("zh-Hant", "claude", 10, true).0,
            "claude 已 10 分鐘沒有新進度"
        );
        assert_eq!(
            reminder_text("xx", "claude", 30, true),
            (
                "claude has made no progress for 30 minutes".to_string(),
                "It may be stuck, or waiting for a long command. Stop it, or keep waiting."
                    .to_string()
            )
        );
        // No offer to stop what cannot be stopped.
        assert_eq!(
            reminder_text("zh-Hant", "claude", 10, false).1,
            "可能卡住了，也可能在等一個很久的指令。"
        );
    }

    fn minutes(count: u64) -> Duration {
        Duration::from_secs(count * 60)
    }

    /// Runs a watch on a paused clock; `running_for` answers every report.
    fn start_watch(
        running_for: Option<Duration>,
    ) -> (
        broadcast::Sender<LogMsg>,
        Arc<StdMutex<Vec<Progress>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let (sender, receiver) = broadcast::channel(16);
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let log = seen.clone();
        let watch = tokio::spawn(async move {
            watch_progress(receiver, &REMIND_AFTER, |progress| {
                log.lock().unwrap().push(progress);
                async move { running_for }
            })
            .await;
        });
        (sender, seen, watch)
    }

    #[tokio::test(start_paused = true)]
    async fn heartbeats_do_not_hide_a_stuck_command() {
        let (sender, seen, watch) = start_watch(None);
        tokio::task::yield_now().await;
        for _ in 0..62 {
            tokio::time::sleep(Duration::from_secs(30)).await;
            sender.send(stdout(HEARTBEAT)).unwrap();
        }
        tokio::task::yield_now().await;
        // At 10 and at 30 minutes, then no more.
        assert_eq!(
            *seen.lock().unwrap(),
            [
                Progress::Silent(minutes(10)),
                Progress::Silent(minutes(30))
            ]
        );
        sender.send(LogMsg::Finished).unwrap();
        watch.await.unwrap();
        assert_eq!(seen.lock().unwrap().last(), Some(&Progress::Ended));
    }

    #[tokio::test(start_paused = true)]
    async fn progress_restarts_the_clock_and_takes_the_reminder_back() {
        let (sender, seen, watch) = start_watch(None);
        tokio::task::yield_now().await;
        tokio::time::sleep(minutes(9)).await;
        sender.send(stdout("working")).unwrap();
        tokio::time::sleep(minutes(9)).await;
        assert!(seen.lock().unwrap().is_empty());
        tokio::time::sleep(minutes(2)).await;
        sender.send(stdout("working")).unwrap();
        tokio::time::sleep(minutes(11)).await;
        assert_eq!(
            *seen.lock().unwrap(),
            [
                Progress::Silent(minutes(10)),
                Progress::Resumed,
                Progress::Silent(minutes(10)),
            ]
        );
        drop(sender);
        watch.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_for_an_approval_starts_the_clock_over() {
        let (sender, seen, watch) = start_watch(Some(Duration::ZERO));
        tokio::task::yield_now().await;
        tokio::time::sleep(minutes(25)).await;
        // Asked again after another 10 minutes, never the 30-minute one.
        assert_eq!(
            *seen.lock().unwrap(),
            [
                Progress::Silent(minutes(10)),
                Progress::Silent(minutes(10))
            ]
        );
        drop(sender);
        watch.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn the_clock_goes_on_from_when_the_approval_was_settled() {
        let (sender, seen, watch) = start_watch(Some(minutes(1)));
        tokio::task::yield_now().await;
        tokio::time::sleep(minutes(18)).await;
        assert_eq!(*seen.lock().unwrap(), [Progress::Silent(minutes(10))]);
        // Settled at 9 minutes, so 10 minutes of silence end at 19.
        tokio::time::sleep(minutes(1) + Duration::from_secs(1)).await;
        assert_eq!(
            *seen.lock().unwrap(),
            [
                Progress::Silent(minutes(10)),
                Progress::Silent(minutes(10))
            ]
        );
        drop(sender);
        watch.await.unwrap();
    }

    #[tokio::test]
    async fn a_reminder_is_kept_only_while_the_silence_lasts() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let (session_id, agent_id, member_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        sqlx::query("INSERT INTO chat_sessions (id, title, status) VALUES (?1, 'group', 'active')")
            .bind(session_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO chat_agents (id, name, runner_type) VALUES (?1, 'claude', 'CLAUDE_CODE')")
            .bind(agent_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO chat_session_agents \
             (id, session_id, agent_id, state, allowed_skill_ids, updated_at) \
             VALUES (?1, ?2, ?3, 'running', '[]', datetime('now', 'subsec', '-1 hour'))",
        )
        .bind(member_id)
        .bind(session_id)
        .bind(agent_id)
        .execute(&pool)
        .await
        .unwrap();
        let watch = StallWatch {
            session_id,
            run_id: Uuid::new_v4(),
            member_name: "@claude".to_string(),
            work: StalledWork::Reply {
                session_agent_id: member_id,
            },
        };
        let unread = || async {
            sqlx::query_as::<_, (String, String)>(
                "SELECT title, kind FROM inbox_items WHERE read_at IS NULL AND archived_at IS NULL",
            )
            .fetch_all(&pool)
            .await
            .unwrap()
        };

        assert_eq!(remind(&pool, &watch, "zh-Hant", minutes(10)).await, None);
        assert_eq!(remind(&pool, &watch, "zh-Hant", minutes(30)).await, None);
        assert_eq!(
            unread().await,
            [(
                "claude 已 30 分鐘沒有新進度".to_string(),
                InboxItem::CHAT_AGENT_STALLED.to_string()
            )]
        );
        clear_reminders(&pool, &watch).await;
        assert!(unread().await.is_empty());

        // Waiting for the user's approval is not being stuck.
        sqlx::query("UPDATE chat_session_agents SET state = 'waitingapproval'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            remind(&pool, &watch, "zh-Hant", minutes(10)).await,
            Some(Duration::ZERO)
        );
        assert!(unread().await.is_empty());

        // Approved a moment ago: the silence before that does not count.
        ChatSessionAgent::update_state(&pool, member_id, ChatSessionAgentState::Running)
            .await
            .unwrap();
        let running_for = remind(&pool, &watch, "zh-Hant", minutes(10)).await.unwrap();
        assert!(running_for < minutes(1));
        assert!(unread().await.is_empty());
    }

    #[tokio::test]
    async fn a_workflow_run_waits_for_its_own_approvals_only() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let (session_id, agent_id, member_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let (run_id, other_run_id, step_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        for statement in [
            "INSERT INTO chat_sessions (id, title, status) VALUES (?1, 'group', 'active')",
            "INSERT INTO chat_agents (id, name, runner_type) VALUES (?2, 'claude', 'CLAUDE_CODE')",
            "INSERT INTO chat_session_agents (id, session_id, agent_id, state, allowed_skill_ids) \
             VALUES (?3, ?1, ?2, 'idle', '[]')",
            "INSERT INTO chat_runs (id, session_id, session_agent_id, run_index, run_dir) \
             VALUES (?4, ?1, ?3, 1, ''), (?5, ?1, ?3, 2, '')",
        ] {
            sqlx::query(statement)
                .bind(session_id)
                .bind(agent_id)
                .bind(member_id)
                .bind(run_id)
                .bind(other_run_id)
                .execute(&pool)
                .await
                .unwrap();
        }
        let watch = StallWatch {
            session_id,
            run_id,
            member_name: "claude".to_string(),
            work: StalledWork::WorkflowStep(step_id),
        };
        let ask = |run_id: Uuid| {
            let pool = pool.clone();
            async move {
                sqlx::query(
                    "INSERT INTO chat_executor_approval_requests \
                     (id, session_id, session_agent_id, run_id, runner, tool_call_id, tool_name, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, 'CODEX', ?1, 'bash', datetime('now'))",
                )
                .bind(Uuid::new_v4())
                .bind(session_id)
                .bind(member_id)
                .bind(run_id)
                .execute(&pool)
                .await
                .unwrap();
            }
        };
        let settle = |ago: &'static str| {
            let (pool, run_id) = (pool.clone(), watch.run_id);
            async move {
                sqlx::query(
                    "UPDATE chat_executor_approval_requests \
                     SET status = 'selected', resolved_at = datetime('now', 'subsec', ?2) \
                     WHERE run_id = ?1 AND status = 'pending'",
                )
                .bind(run_id)
                .bind(ago)
                .execute(&pool)
                .await
                .unwrap();
            }
        };
        let sources = || async {
            sqlx::query_as::<_, (String, String)>(
                "SELECT source_type, source_id FROM inbox_items \
                 WHERE read_at IS NULL AND archived_at IS NULL",
            )
            .fetch_all(&pool)
            .await
            .unwrap()
        };

        // Another run's approval does not count, and stopping goes by step.
        ask(other_run_id).await;
        assert_eq!(remind(&pool, &watch, "en", minutes(10)).await, None);
        assert_eq!(
            sources().await,
            [("workflow_step_stall".to_string(), step_id.to_string())]
        );

        ask(watch.run_id).await;
        assert_eq!(
            remind(&pool, &watch, "en", minutes(10)).await,
            Some(Duration::ZERO)
        );
        assert!(sources().await.is_empty());

        settle("-1 hour").await;
        assert_eq!(remind(&pool, &watch, "en", minutes(10)).await, None);
        // The latest one counts, and a pending one more than any settled.
        ask(watch.run_id).await;
        assert_eq!(
            remind(&pool, &watch, "en", minutes(10)).await,
            Some(Duration::ZERO)
        );
        settle("-5 minutes").await;
        let running_for = remind(&pool, &watch, "en", minutes(10)).await.unwrap();
        assert!(running_for >= minutes(4) && running_for < minutes(6));
        clear_reminders(&pool, &watch).await;
        assert!(sources().await.is_empty());
    }
}
