//! Tells the user when a running member has shown no progress for a while.
//!
//! Only a reminder: the user stops the run or keeps waiting. Claude Code sends
//! a heartbeat every 30 seconds while a command runs, so a command that never
//! ends looks alive to the inactivity timeout. Here heartbeats do not count.

use std::{future::Future, time::Duration};

use db::models::inbox_item::{InboxItemSeverity, UpsertInboxItem};
use tokio::{sync::broadcast::error::RecvError, time::Instant};

use super::*;

/// How long without progress before each reminder.
const REMIND_AFTER: [Duration; 2] = [Duration::from_secs(10 * 60), Duration::from_secs(30 * 60)];

const SOURCE_TYPE: &str = "chat_run_stall";

/// The run a reminder is about.
#[derive(Debug, Clone)]
pub(super) struct StallWatch {
    pub(super) session_id: Uuid,
    pub(super) session_agent_id: Uuid,
    pub(super) run_id: Uuid,
    pub(super) member_name: String,
    pub(super) language_code: &'static str,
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
pub(super) enum Progress {
    /// No progress for this long.
    Silent(Duration),
    /// Progress again after a reminder.
    Resumed,
    /// The run ended.
    Ended,
}

/// Follow one run until it ends, reporting each change through `report`. For
/// [`Progress::Silent`], `report` returns false when the run is not expected
/// to progress (it waits for an approval); the clock then starts over.
pub(super) async fn watch_progress<F, R>(
    mut receiver: broadcast::Receiver<LogMsg>,
    remind_after: &[Duration],
    mut report: F,
) where
    F: FnMut(Progress) -> R,
    R: Future<Output = bool>,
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
                if report(Progress::Silent(next.unwrap_or_default())).await {
                    reminded += 1;
                } else {
                    last_progress = Instant::now();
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

/// The reminder's title and body in the language the member answers in.
fn reminder_text(code: &str, name: &str, minutes: u64) -> (String, &'static str) {
    match code {
        "zh-Hant" => (
            format!("{name} 已 {minutes} 分鐘沒有新進度"),
            "可能卡住了，也可能在等一個很久的指令。你可以停止它，或繼續等。",
        ),
        "zh-Hans" => (
            format!("{name} 已 {minutes} 分钟没有新进度"),
            "可能卡住了，也可能在等一个很久的命令。你可以停止它，或继续等。",
        ),
        "ja" => (
            format!("{name} は {minutes} 分間進捗がありません"),
            "止まっているか、長いコマンドを待っている可能性があります。停止するか、そのまま待てます。",
        ),
        "ko" => (
            format!("{name}: {minutes}분 동안 새로운 진행이 없습니다"),
            "멈췄거나 오래 걸리는 명령을 기다리는 중일 수 있습니다. 중지하거나 계속 기다릴 수 있습니다.",
        ),
        "fr" => (
            format!("{name} : aucun progrès depuis {minutes} minutes"),
            "Il est peut-être bloqué, ou attend une longue commande. Vous pouvez l’arrêter ou continuer d’attendre.",
        ),
        "es" => (
            format!("{name}: sin avances desde hace {minutes} minutos"),
            "Puede estar bloqueado o esperando un comando largo. Puedes detenerlo o seguir esperando.",
        ),
        _ => (
            format!("{name} has made no progress for {minutes} minutes"),
            "It may be stuck, or waiting for a long command. Stop it, or keep waiting.",
        ),
    }
}

async fn clear_reminders(pool: &sqlx::SqlitePool, run_id: Uuid) {
    if let Err(error) =
        InboxItem::archive_by_source(pool, SOURCE_TYPE, &run_id.to_string()).await
    {
        tracing::warn!(%run_id, %error, "failed to clear stall reminders");
    }
}

/// Remind the user about `watch`. False when the member is not running, such
/// as while it waits for an approval.
async fn remind(pool: &sqlx::SqlitePool, watch: &StallWatch, silent_for: Duration) -> bool {
    match ChatSessionAgent::find_by_id(pool, watch.session_agent_id).await {
        Ok(Some(member)) if member.state == ChatSessionAgentState::Running => {}
        Ok(_) => return false,
        Err(error) => {
            tracing::warn!(run_id = %watch.run_id, %error, "failed to check a silent member");
            return false;
        }
    }
    let project_id = ChatSession::find_by_id(pool, watch.session_id)
        .await
        .ok()
        .flatten()
        .and_then(|session| session.project_id);
    let name = watch.member_name.trim().trim_start_matches('@');
    let (title, body) = reminder_text(watch.language_code, name, silent_for.as_secs() / 60);
    // Only the newest reminder of a run stays.
    clear_reminders(pool, watch.run_id).await;
    InboxService::new()
        .upsert_item(
            pool,
            UpsertInboxItem {
                project_id,
                session_id: Some(watch.session_id),
                kind: InboxItem::CHAT_AGENT_STALLED.to_string(),
                severity: InboxItemSeverity::Warning,
                title,
                body: Some(body.to_string()),
                source_type: SOURCE_TYPE.to_string(),
                source_id: Some(watch.run_id.to_string()),
                // A key of its own each time: one already read stays read.
                dedupe_key: format!("agent_stalled:{}:{}", watch.run_id, Uuid::new_v4()),
            },
        )
        .await;
    true
}

impl ChatRunner {
    /// `receiver` must be subscribed before the run can finish.
    pub(super) fn spawn_stall_watch(
        &self,
        receiver: broadcast::Receiver<LogMsg>,
        watch: StallWatch,
    ) {
        let pool = self.db.pool.clone();
        tokio::spawn(async move {
            watch_progress(receiver, &REMIND_AFTER, |progress| {
                let (pool, watch) = (&pool, &watch);
                async move {
                    match progress {
                        Progress::Silent(silent_for) => remind(pool, watch, silent_for).await,
                        Progress::Resumed | Progress::Ended => {
                            clear_reminders(pool, watch.run_id).await;
                            true
                        }
                    }
                }
            })
            .await;
        });
    }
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
            reminder_text("zh-Hant", "claude", 10).0,
            "claude 已 10 分鐘沒有新進度"
        );
        assert_eq!(
            reminder_text("xx", "claude", 30).0,
            "claude has made no progress for 30 minutes"
        );
    }

    fn minutes(count: u64) -> Duration {
        Duration::from_secs(count * 60)
    }

    /// Runs a watch on a paused clock; `expects_progress` answers `Silent`.
    fn start_watch(
        expects_progress: bool,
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
                async move { expects_progress }
            })
            .await;
        });
        (sender, seen, watch)
    }

    #[tokio::test(start_paused = true)]
    async fn heartbeats_do_not_hide_a_stuck_command() {
        let (sender, seen, watch) = start_watch(true);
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
        let (sender, seen, watch) = start_watch(true);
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
        let (sender, seen, watch) = start_watch(false);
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
            "INSERT INTO chat_session_agents (id, session_id, agent_id, state, allowed_skill_ids) \
             VALUES (?1, ?2, ?3, 'running', '[]')",
        )
        .bind(member_id)
        .bind(session_id)
        .bind(agent_id)
        .execute(&pool)
        .await
        .unwrap();
        let watch = StallWatch {
            session_id,
            session_agent_id: member_id,
            run_id: Uuid::new_v4(),
            member_name: "@claude".to_string(),
            language_code: "zh-Hant",
        };
        let unread = || async {
            sqlx::query_as::<_, (String, String)>(
                "SELECT title, kind FROM inbox_items WHERE read_at IS NULL AND archived_at IS NULL",
            )
            .fetch_all(&pool)
            .await
            .unwrap()
        };

        assert!(remind(&pool, &watch, minutes(10)).await);
        assert!(remind(&pool, &watch, minutes(30)).await);
        assert_eq!(
            unread().await,
            [(
                "claude 已 30 分鐘沒有新進度".to_string(),
                InboxItem::CHAT_AGENT_STALLED.to_string()
            )]
        );
        clear_reminders(&pool, watch.run_id).await;
        assert!(unread().await.is_empty());

        // Waiting for the user's approval is not being stuck.
        sqlx::query("UPDATE chat_session_agents SET state = 'waitingapproval'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(!remind(&pool, &watch, minutes(10)).await);
        assert!(unread().await.is_empty());
    }
}
