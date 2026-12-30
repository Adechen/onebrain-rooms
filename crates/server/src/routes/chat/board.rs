//! The work of every chat at a glance: read only, and only what has a definite
//! state. Ordinary messages never become cards. It reads the database, Git and
//! the checklists itself, so looking at it wakes no agent and costs no tokens.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use axum::{extract::State, response::Json as ResponseJson};
use chrono::{DateTime, Utc};
use db::models::{
    chat_schedule::ChatSchedule,
    chat_session::{ChatSession, ChatSessionStatus},
    chat_session_agent::{ChatSessionAgent, ChatSessionAgentState},
    chat_work_item::ChatWorkItem,
    commit_review::{CommitReview, CommitReviewVerdict},
    inbox_item::InboxItem,
    workflow_transcript::{OpenWorkflowDecision, WorkflowTranscript},
};
use deployment::Deployment;
use futures_util::{StreamExt, stream};
use serde::Serialize;
use services::services::{
    commit_review::{self, CommitReviewOverview, CommitReviewStatus, ReviewedCommit},
    work_list::{self, WorkList, WorkListItemStatus, WorkListProblem},
};
use sqlx::SqlitePool;
use ts_rs::TS;
use utils::response::ApiResponse;
use uuid::Uuid;

use super::workflow::{WorkflowSidebarState, session_workflow_status};
use crate::{DeploymentImpl, error::ApiError};

/// Commits of one state listed for a chat; the rest are only counted.
const MAX_COMMITS: usize = 5;
const MAX_RESULTS: u32 = 3;
/// Older conclusions, and lists finished longer ago, are history.
const RECENT_DAYS: u32 = 7;
/// Chats read at once, as each one with reviews runs several Git commands.
const CHATS_AT_ONCE: usize = 4;
/// One unreachable disk must not hold up the whole board.
const CHAT_TIME_LIMIT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize, TS)]
pub struct BoardMember {
    pub name: String,
    pub state: ChatSessionAgentState,
    /// When its current run began.
    #[ts(type = "string | null")]
    pub since: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BoardTodo {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub body: Option<String>,
    #[ts(type = "string")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BoardCommit {
    pub sha: String,
    pub subject: String,
    pub status: CommitReviewStatus,
    /// Who still has to answer, or who asked for changes.
    pub reviewers: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
pub struct BoardCommits {
    pub total: u32,
    /// The first few, those with requested changes before the others.
    pub commits: Vec<BoardCommit>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BoardResult {
    pub id: Uuid,
    pub member: Option<String>,
    pub text: String,
    #[ts(type = "string")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BoardSchedule {
    pub id: Uuid,
    pub title: String,
    #[ts(type = "string")]
    pub next_run_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BoardWorkList {
    pub file: Option<String>,
    /// The chats working through this file, in the order of the chat list.
    pub session_ids: Vec<Uuid>,
    pub done: u32,
    pub total: u32,
    pub doing: Vec<String>,
    /// Items that wait for the user.
    pub blocked: Vec<String>,
    /// The file is there but could not be read.
    pub problem: Option<WorkListProblem>,
    /// When a schedule tied to this very file runs next.
    #[ts(type = "string | null")]
    pub next_run_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BoardGroup {
    pub session_id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: Option<String>,
    pub working: Vec<BoardMember>,
    pub workflow: WorkflowSidebarState,
    pub todos: Vec<BoardTodo>,
    /// Waiting for a review, or sent back by one.
    pub in_review: BoardCommits,
    /// Passed but not pushed yet.
    pub passed: BoardCommits,
    /// Every unpushed commit passed, and the branch can be pushed.
    pub ready_to_push: bool,
    /// The commits could not be read, so the two lists above say nothing.
    pub commits_unknown: bool,
    pub results: Vec<BoardResult>,
    /// Schedules that work through none of the lists shown.
    pub schedules: Vec<BoardSchedule>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WorkBoard {
    /// Every active chat, in the order of the chat list.
    pub groups: Vec<BoardGroup>,
    /// One entry per file: chats of one workspace share its `TODO.md`.
    pub work_lists: Vec<BoardWorkList>,
}

pub async fn get_board(
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<WorkBoard>>, ApiError> {
    Ok(ResponseJson(ApiResponse::success(
        load(&deployment.db().pool).await?,
    )))
}

async fn load(pool: &SqlitePool) -> Result<WorkBoard, sqlx::Error> {
    let sessions = ChatSession::find_all(pool, Some(ChatSessionStatus::Active), None).await?;
    let reviewed: HashSet<Uuid> = CommitReview::session_ids(pool).await?.into_iter().collect();

    let mut working: HashMap<Uuid, Vec<BoardMember>> = HashMap::new();
    for agent in ChatSessionAgent::find_all_active(pool).await? {
        let since = run_started_at(pool, agent.id).await?;
        working
            .entry(agent.session_id)
            .or_default()
            .push(BoardMember {
                name: agent.member_name,
                state: agent.state,
                since,
            });
    }
    let mut todos: HashMap<Uuid, Vec<BoardTodo>> = HashMap::new();
    for decision in WorkflowTranscript::open_decisions(pool).await? {
        todos
            .entry(decision.session_id)
            .or_default()
            .push(workflow_todo(decision));
    }
    for item in InboxItem::pending_for_all_sessions(pool).await? {
        // Of a workflow decision only the workflow knows whether it is open.
        if item.awaits_user_decision() && item.kind.starts_with("workflow_") {
            continue;
        }
        if let Some(session_id) = item.session_id {
            todos.entry(session_id).or_default().push(BoardTodo {
                id: item.id,
                kind: item.kind,
                title: item.title,
                body: item.body,
                created_at: item.created_at,
            });
        }
    }
    let mut results: HashMap<Uuid, Vec<BoardResult>> = HashMap::new();
    let mut names: HashMap<Uuid, Option<String>> = HashMap::new();
    for item in ChatWorkItem::recent_conclusions(pool, RECENT_DAYS, MAX_RESULTS).await? {
        let member = match names.get(&item.session_agent_id) {
            Some(name) => name.clone(),
            None => {
                let name = ChatSessionAgent::find_by_id(pool, item.session_agent_id)
                    .await?
                    .map(|agent| agent.member_name);
                names.insert(item.session_agent_id, name.clone());
                name
            }
        };
        results
            .entry(item.session_id)
            .or_default()
            .push(BoardResult {
                id: item.id,
                member,
                text: item.content.trim().to_string(),
                created_at: item.created_at,
            });
    }

    // `buffered` keeps the order of the chat list.
    let read: Vec<_> = stream::iter(sessions.clone())
        .map(|session| {
            let pool = pool.clone();
            let has_reviews = reviewed.contains(&session.id);
            async move {
                tokio::join!(
                    read_commits(&pool, &session, has_reviews),
                    read_work_list(&pool, &session),
                )
            }
        })
        .buffered(CHATS_AT_ONCE)
        .collect()
        .await;

    let mut groups = Vec::with_capacity(sessions.len());
    let mut work_lists = Vec::new();
    for (session, (commits, work_list)) in sessions.into_iter().zip(read) {
        let id = session.id;
        let workflow = session_workflow_status(pool, id)
            .await?
            .sidebar_workflow_state;
        if let Some(list) = work_list {
            add_work_list(&mut work_lists, id, list);
        }
        let commits_unknown = commits.is_none();
        let commits = commits.unwrap_or_default();
        let (in_review, passed) = sort_commits(&commits);
        groups.push(BoardGroup {
            session_id: id,
            project_id: session.project_id,
            title: session.title,
            working: working.remove(&id).unwrap_or_default(),
            workflow,
            todos: todos.remove(&id).unwrap_or_default(),
            in_review,
            passed,
            ready_to_push: commits.ready_to_push,
            commits_unknown,
            results: results.remove(&id).unwrap_or_default(),
            schedules: Vec::new(),
        });
    }
    place_schedules(
        ChatSchedule::upcoming(pool).await?,
        &mut groups,
        &mut work_lists,
    );
    Ok(WorkBoard { groups, work_lists })
}

async fn run_started_at(
    pool: &SqlitePool,
    session_agent_id: Uuid,
) -> Result<Option<DateTime<Utc>>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT created_at FROM chat_runs WHERE session_agent_id = ?1 \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(session_agent_id)
    .fetch_optional(pool)
    .await
}

/// `None` when Git gave no answer. A chat without reviews has no commit in a
/// definite state, so Git is not asked.
async fn read_commits(
    pool: &SqlitePool,
    session: &ChatSession,
    has_reviews: bool,
) -> Option<CommitReviewOverview> {
    if !has_reviews {
        return Some(CommitReviewOverview::default());
    }
    match tokio::time::timeout(CHAT_TIME_LIMIT, commit_review::overview(pool, session)).await {
        Ok(Ok(overview)) => Some(overview),
        Ok(Err(error)) => {
            tracing::warn!(session_id = %session.id, %error, "board: commits not read");
            None
        }
        Err(_) => {
            tracing::warn!(session_id = %session.id, "board: reading commits took too long");
            None
        }
    }
}

async fn read_work_list(pool: &SqlitePool, session: &ChatSession) -> Option<WorkList> {
    let unreadable = || WorkList {
        path: None,
        file: None,
        items: Vec::new(),
        modified_at: None,
        problem: Some(WorkListProblem::Unreadable),
    };
    match tokio::time::timeout(CHAT_TIME_LIMIT, work_list::load(pool, session)).await {
        Ok(Ok(list)) => Some(list),
        Ok(Err(error)) => {
            tracing::warn!(session_id = %session.id, %error, "board: work list not read");
            Some(unreadable())
        }
        Err(_) => Some(unreadable()),
    }
}

fn add_work_list(lists: &mut Vec<BoardWorkList>, session_id: Uuid, list: WorkList) {
    // Most chats have no list; that is not worth a card.
    if matches!(
        list.problem,
        Some(WorkListProblem::NoWorkspace | WorkListProblem::NotFound | WorkListProblem::NoItems)
    ) {
        return;
    }
    if let Some(known) = lists
        .iter_mut()
        .find(|known| known.file.is_some() && known.file == list.file)
    {
        known.session_ids.push(session_id);
        return;
    }
    let texts = |status| -> Vec<String> {
        list.items
            .iter()
            .filter(|item| item.status == status)
            .map(|item| item.text.clone())
            .collect()
    };
    let done = texts(WorkListItemStatus::Done).len();
    let recent = Utc::now() - chrono::Duration::days(RECENT_DAYS.into());
    let finished = list.problem.is_none() && done == list.items.len();
    if finished && list.modified_at.is_some_and(|at| at < recent) {
        return;
    }
    lists.push(BoardWorkList {
        done: done as u32,
        total: list.items.len() as u32,
        doing: texts(WorkListItemStatus::Doing),
        blocked: texts(WorkListItemStatus::Blocked),
        problem: list.problem,
        next_run_at: None,
        session_ids: vec![session_id],
        file: list.file,
    });
}

/// `schedules` come next run first. A schedule keeps the file it was set up
/// for, which need not be the list its chat shows now. Another chat may still
/// show that file, but the schedule stays with the chat it runs in.
fn place_schedules(
    schedules: Vec<ChatSchedule>,
    groups: &mut [BoardGroup],
    lists: &mut [BoardWorkList],
) {
    for schedule in schedules {
        let Some(next_run_at) = schedule.next_run_at else {
            continue;
        };
        // An archived chat is not on the board, nor are its schedules.
        let Some(group) = groups
            .iter_mut()
            .find(|group| group.session_id == schedule.session_id)
        else {
            continue;
        };
        let list = lists.iter_mut().find(|list| {
            schedule.work_list_file.is_some()
                && list.file == schedule.work_list_file
                && list.session_ids.contains(&schedule.session_id)
        });
        match list {
            Some(list) => {
                list.next_run_at.get_or_insert(next_run_at);
            }
            None => group.schedules.push(BoardSchedule {
                id: schedule.id,
                title: schedule.title,
                next_run_at,
            }),
        }
    }
}

fn workflow_todo(decision: OpenWorkflowDecision) -> BoardTodo {
    let kind = match decision.entry_type.as_str() {
        "input_request" => "workflow_input",
        "continue_confirmation" => "workflow_confirmation",
        "approval_request" => "workflow_approval",
        "permission_request" => "workflow_permission",
        _ => "workflow_review",
    };
    // Some reviews hold a text key for the chat page instead of a text.
    let detail = [decision.description, Some(decision.content)]
        .into_iter()
        .flatten()
        .find(|text| !text.trim().is_empty() && !text.starts_with("workflow."));
    BoardTodo {
        id: decision.id,
        kind: kind.to_string(),
        body: Some(match detail {
            Some(detail) => format!("{}: {}", decision.workflow_title, detail.trim()),
            None => decision.workflow_title.clone(),
        }),
        title: decision.workflow_title,
        created_at: decision.created_at,
    }
}

/// The commits under review and those that passed. Without an upstream the
/// overview lists old commits too, so what passed there is not "to push".
fn sort_commits(overview: &CommitReviewOverview) -> (BoardCommits, BoardCommits) {
    let pick = |statuses: &[CommitReviewStatus]| {
        let mut picked = BoardCommits::default();
        for status in statuses {
            for commit in overview.commits.iter().filter(|c| c.status == *status) {
                picked.total += 1;
                if picked.commits.len() < MAX_COMMITS {
                    picked.commits.push(board_commit(commit));
                }
            }
        }
        picked
    };
    let in_review = pick(&[
        CommitReviewStatus::ChangesRequested,
        CommitReviewStatus::Pending,
    ]);
    let passed = match overview.upstream {
        Some(_) => pick(&[CommitReviewStatus::Passed]),
        None => BoardCommits::default(),
    };
    (in_review, passed)
}

fn board_commit(commit: &ReviewedCommit) -> BoardCommit {
    let wanted = match commit.status {
        CommitReviewStatus::ChangesRequested => CommitReviewVerdict::ChangesRequested,
        CommitReviewStatus::Pending => CommitReviewVerdict::Requested,
        _ => CommitReviewVerdict::Passed,
    };
    BoardCommit {
        sha: commit.sha.clone(),
        subject: commit.subject.clone(),
        status: commit.status,
        reviewers: commit
            .reviewers
            .iter()
            .filter(|state| state.counted && state.verdict == wanted)
            .map(|state| state.reviewer.clone())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, process::Command};

    use axum::{
        Router,
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use db::DBService;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    fn commit(dir: &Path, subject: &str) -> String {
        git(dir, &["commit", "-q", "--allow-empty", "-m", subject]);
        git(dir, &["rev-parse", "HEAD"])
    }

    async fn run(pool: &SqlitePool, sql: &str, ids: &[Uuid]) {
        let mut query = sqlx::query(sql);
        for id in ids {
            query = query.bind(id);
        }
        query.execute(pool).await.unwrap();
    }

    async fn chat(pool: &SqlitePool, title: &str, workspace: Option<&Path>, status: &str) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, status, default_workspace_path) \
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(id)
        .bind(title)
        .bind(status)
        .bind(workspace.map(|path| path.display().to_string()))
        .execute(pool)
        .await
        .unwrap();
        id
    }

    async fn verdict(pool: &SqlitePool, chat: Uuid, sha: &str, by: &str, verdict: &str) {
        sqlx::query(
            "INSERT INTO commit_reviews (id, session_id, commit_sha, reviewer, recorded_by, verdict) \
             VALUES (?1, ?2, ?3, 'codex', ?4, ?5)",
        )
        .bind(Uuid::new_v4())
        .bind(chat)
        .bind(sha)
        .bind(by)
        .bind(verdict)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn notice(pool: &SqlitePool, chat: Uuid, kind: &str, read: bool) {
        sqlx::query(
            "INSERT INTO inbox_items (id, session_id, kind, title, source_type, dedupe_key, read_at) \
             VALUES (?1, ?2, ?3, ?3, ?3, ?4, CASE WHEN ?5 THEN datetime('now') END)",
        )
        .bind(Uuid::new_v4())
        .bind(chat)
        .bind(kind)
        .bind(Uuid::new_v4().to_string())
        .bind(read)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn board(pool: &SqlitePool) -> Value {
        let deployment =
            local_deployment::LocalDeployment::new_for_test_pool(DBService { pool: pool.clone() })
                .await
                .unwrap();
        let app = Router::new()
            .merge(crate::routes::chat::router(&deployment))
            .with_state(deployment);
        let request = Request::builder()
            .uri("/chat/board")
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["data"].take()
    }

    fn group<'a>(board: &'a Value, title: &str) -> &'a Value {
        board["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["title"] == title)
            .unwrap_or_else(|| panic!("no group {title}"))
    }

    fn column<'a>(value: &'a Value, key: &str) -> Vec<&'a str> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item[key].as_str().unwrap())
            .collect()
    }

    async fn pool() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn commits_are_sorted_by_review_state_and_shared_lists_shown_once() {
        let pool = pool().await;
        let root = tempfile::tempdir().unwrap();
        let (remote, work) = (root.path().join("remote.git"), root.path().join("work"));
        std::fs::create_dir(&work).unwrap();
        git(root.path(), &["init", "-q", "--bare", "remote.git"]);
        git(&work, &["init", "-q", "-b", "main"]);
        git(
            &work,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        let pushed = commit(&work, "pushed");
        git(&work, &["push", "-q", "-u", "origin", "main"]);
        let passed = commit(&work, "passed");
        let pending = commit(&work, "pending");
        let sent_back = commit(&work, "sent back");
        commit(&work, "nobody asked");
        std::fs::write(work.join("TODO.md"), "- [x] a\n- [~] b\n- [!] c\n- [ ] d\n").unwrap();

        let one = chat(&pool, "one", Some(&work), "active").await;
        let two = chat(&pool, "two", Some(&work), "active").await;
        chat(&pool, "old", Some(&work), "archived").await;
        for sha in [&pushed, &passed, &pending, &sent_back] {
            verdict(&pool, one, sha, "claude", "requested").await;
        }
        verdict(&pool, one, &pushed, "codex", "passed").await;
        verdict(&pool, one, &passed, "codex", "passed").await;
        verdict(&pool, one, &sent_back, "codex", "changes_requested").await;

        let board = board(&pool).await;
        assert_eq!(board["groups"].as_array().unwrap().len(), 2);
        let first = group(&board, "one");
        assert_eq!(first["in_review"]["total"], 2);
        assert_eq!(
            column(&first["in_review"]["commits"], "subject"),
            ["sent back", "pending"]
        );
        assert_eq!(first["in_review"]["commits"][0]["reviewers"][0], "codex");
        assert_eq!(column(&first["passed"]["commits"], "subject"), ["passed"]);
        assert_eq!(first["ready_to_push"], false);
        assert_eq!(first["commits_unknown"], false);
        assert_eq!(group(&board, "two")["in_review"]["total"], 0);

        let lists = board["work_lists"].as_array().unwrap();
        assert_eq!(lists.len(), 1, "{lists:?}");
        assert_eq!(
            (&lists[0]["done"], &lists[0]["total"]),
            (&1.into(), &4.into())
        );
        assert_eq!(lists[0]["blocked"][0], "c");
        let shared: HashSet<_> = lists[0]["session_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().parse::<Uuid>().unwrap())
            .collect();
        assert_eq!(shared, HashSet::from([one, two]));
    }

    #[tokio::test]
    async fn only_open_questions_running_members_and_recent_results_are_shown() {
        let pool = pool().await;
        let id = chat(&pool, "busy", None, "active").await;
        let (agent, member, run_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        run(
            &pool,
            "INSERT INTO chat_agents (id, name, runner_type) VALUES (?1, 'claude', 'CLAUDE_CODE')",
            &[agent],
        )
        .await;
        run(
            &pool,
            "INSERT INTO chat_session_agents (id, session_id, agent_id, member_name, state) \
             VALUES (?1, ?2, ?3, 'claude', 'running')",
            &[member, id, agent],
        )
        .await;
        run(
            &pool,
            "INSERT INTO chat_runs (id, session_id, session_agent_id, run_index, run_dir) \
             VALUES (?1, ?2, ?3, 1, '/tmp/run')",
            &[run_id, id, member],
        )
        .await;
        for (text, age) in [("d", 9), ("c", 3), ("b", 2), ("a", 1), ("now", 0)] {
            run(
                &pool,
                &format!(
                    "INSERT INTO chat_work_items (id, session_id, run_id, session_agent_id, \
                     agent_id, item_type, content, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'conclusion', '{text}', \
                     datetime('now', 'subsec', '-{age} days'))"
                ),
                &[Uuid::new_v4(), id, run_id, member, agent],
            )
            .await;
        }
        notice(&pool, id, "chat_message", false).await;
        notice(&pool, id, "chat_agent_failed", false).await;
        notice(&pool, id, "worktree_conflict", true).await;
        // Looked at, but still waiting for an answer.
        notice(&pool, id, "executor_approval", true).await;
        // No workflow waits for it, so this was answered in the chat.
        notice(&pool, id, "workflow_review", false).await;

        let board = board(&pool).await;
        let busy = group(&board, "busy");
        let mut kinds = column(&busy["todos"], "kind");
        kinds.sort();
        assert_eq!(kinds, ["chat_agent_failed", "executor_approval"]);
        assert_eq!(busy["working"][0]["name"], "claude");
        assert!(busy["working"][0]["since"].is_string());
        assert_eq!(column(&busy["results"], "text"), ["now", "a", "b"]);
        assert_eq!(busy["results"][0]["member"], "claude");
        assert_eq!(busy["workflow"], "idle");
        assert_eq!(board["work_lists"].as_array().unwrap().len(), 0);
    }

    /// A workflow with one step for each `(step status, questions)`; returns
    /// the ids of the questions, given as `(entry type, resolved)`.
    async fn workflow(
        pool: &SqlitePool,
        chat: Uuid,
        status: &str,
        steps: &[(&str, &[(&str, bool)])],
    ) -> Vec<Uuid> {
        let (plan, revision, execution) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        run(
            pool,
            "INSERT INTO chat_workflow_plans (id, session_id, title, plan_json, plan_hash, \
             validation_status) VALUES (?1, ?2, '', '{}', '', 'valid')",
            &[plan, chat],
        )
        .await;
        run(
            pool,
            "INSERT INTO chat_workflow_plan_revisions (id, plan_id, revision_no, plan_json, \
             plan_hash, validation_status) VALUES (?1, ?2, 1, '{}', '', 'valid')",
            &[revision, plan],
        )
        .await;
        run(
            pool,
            &format!(
                "INSERT INTO chat_workflow_executions (id, session_id, plan_id, \
                 active_revision_id, status, title) VALUES (?1, ?2, ?3, ?4, '{status}', 'Ship')"
            ),
            &[execution, chat, plan, revision],
        )
        .await;
        let round = Uuid::new_v4();
        run(
            pool,
            "INSERT INTO chat_workflow_rounds (id, execution_id, round_index, \
             source_revision_id, status) VALUES (?1, ?2, 1, ?3, 'running')",
            &[round, execution, revision],
        )
        .await;
        let mut ids = Vec::new();
        for (number, (step_status, questions)) in steps.iter().enumerate() {
            let step = Uuid::new_v4();
            run(
                pool,
                &format!(
                    "INSERT INTO chat_workflow_steps (id, execution_id, round_id, \
                     compiled_revision_id, step_key, step_type, title, instructions, status) \
                     VALUES (?1, ?2, ?3, ?4, 's{number}', 'task', '', '', '{step_status}')"
                ),
                &[step, execution, round, revision],
            )
            .await;
            for (entry_type, resolved) in *questions {
                let id = Uuid::new_v4();
                run(
                    pool,
                    &format!(
                        "INSERT INTO chat_workflow_transcripts (id, execution_id, step_id, \
                         entry_type, content, meta_json) VALUES (?1, ?2, ?3, '{entry_type}', \
                         'ask', '{{\"resolved\":{resolved}}}')"
                    ),
                    &[id, execution, step],
                )
                .await;
                ids.push(id);
            }
        }
        ids
    }

    #[tokio::test]
    async fn a_workflow_decision_is_shown_until_it_is_made_whatever_was_read() {
        let pool = pool().await;
        let asked = chat(&pool, "asked", None, "active").await;
        let ids = workflow(
            &pool,
            asked,
            "waiting",
            &[
                ("waiting_review", &[("approval_request", false)]),
                ("waiting_review", &[("permission_request", false)]),
                // Left behind when the step ran again and asked once more.
                (
                    "waiting_input",
                    &[("input_request", false), ("continue_confirmation", false)],
                ),
                ("waiting_input", &[("step_review", false)]),
                // Answered, and a step that went on without the answer.
                ("waiting_review", &[("approval_request", true)]),
                ("running", &[("permission_request", false)]),
            ],
        )
        .await;
        // The notices were read, or are left over: neither decides anything.
        notice(&pool, asked, "workflow_approval", true).await;
        notice(&pool, asked, "workflow_permission", false).await;

        let paused = chat(&pool, "paused", None, "active").await;
        workflow(
            &pool,
            paused,
            "paused",
            &[("waiting_review", &[("approval_request", false)])],
        )
        .await;

        let board = board(&pool).await;
        let todos = &group(&board, "asked")["todos"];
        assert_eq!(
            column(todos, "kind"),
            [
                "workflow_approval",
                "workflow_permission",
                "workflow_confirmation",
                "workflow_review"
            ]
        );
        assert_eq!(todos[0]["id"], ids[0].to_string());
        assert_eq!(todos[0]["body"], "Ship: ask");
        // It cannot be answered before the workflow goes on.
        assert_eq!(group(&board, "paused")["workflow"], "paused");
        assert_eq!(
            group(&board, "paused")["todos"].as_array().unwrap().len(),
            0
        );
    }

    #[tokio::test]
    async fn a_schedule_stays_with_its_chat_when_another_shows_the_file() {
        let pool = pool().await;
        let work = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = work.path().join(name);
            std::fs::write(&path, "- [ ] a\n").unwrap();
            path.display().to_string()
        };
        let (a, b) = (file("A.md"), file("B.md"));
        let moved = chat(&pool, "moved", Some(work.path()), "active").await;
        let stayed = chat(&pool, "stayed", Some(work.path()), "active").await;
        let show = async |chat: Uuid, path: &str| {
            db::models::chat_work_list::ChatWorkList::set_path(&pool, chat, Some(path))
                .await
                .unwrap();
        };
        sqlx::query(
            "INSERT INTO chat_schedules (id, session_id, title, prompt, kind, misfire, \
             work_list_file, enabled, next_run_at) \
             VALUES (?1, ?2, 'for A', 'p', 'every', 'skip', ?3, 1, ?4)",
        )
        .bind(Uuid::new_v4())
        .bind(moved)
        .bind(&a)
        .bind(Utc::now() + chrono::Duration::hours(1))
        .execute(&pool)
        .await
        .unwrap();
        show(moved, &b).await;
        show(stayed, &a).await;

        let shown = board(&pool).await;
        let lists = shown["work_lists"].as_array().unwrap();
        assert_eq!(lists.len(), 2);
        assert!(lists.iter().all(|list| list["next_run_at"].is_null()));
        assert_eq!(
            column(&group(&shown, "moved")["schedules"], "title"),
            ["for A"]
        );
        assert_eq!(
            column(&group(&shown, "stayed")["schedules"], "title"),
            Vec::<&str>::new()
        );

        // Both show it: the shared card carries the time.
        show(moved, &a).await;
        let shown = board(&pool).await;
        assert_eq!(shown["work_lists"].as_array().unwrap().len(), 1);
        assert!(shown["work_lists"][0]["next_run_at"].is_string());
        assert_eq!(
            column(&group(&shown, "moved")["schedules"], "title"),
            Vec::<&str>::new()
        );
    }

    #[tokio::test]
    async fn a_list_shows_only_the_schedules_set_up_for_it() {
        let pool = pool().await;
        let work = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = work.path().join(name);
            std::fs::write(&path, "- [ ] a\n").unwrap();
            path.display().to_string()
        };
        let (a, b) = (file("A.md"), file("B.md"));
        let id = chat(&pool, "one", Some(work.path()), "active").await;
        let schedule = async |title: &str, list: Option<&str>, hours: i64, enabled: bool| {
            sqlx::query(
                "INSERT INTO chat_schedules (id, session_id, title, prompt, kind, misfire, \
                 work_list_file, enabled, next_run_at) \
                 VALUES (?1, ?2, ?3, 'p', 'every', 'skip', ?4, ?5, ?6)",
            )
            .bind(Uuid::new_v4())
            .bind(id)
            .bind(title)
            .bind(list)
            .bind(enabled)
            .bind(Utc::now() + chrono::Duration::hours(hours))
            .execute(&pool)
            .await
            .unwrap();
        };
        schedule("off", Some(&b), 1, false).await;
        schedule("message", None, 2, true).await;
        schedule("for A", Some(&a), 3, true).await;

        // The chat worked through A, and shows B now.
        let show = async |path: &str| {
            db::models::chat_work_list::ChatWorkList::set_path(&pool, id, Some(path))
                .await
                .unwrap();
            board(&pool).await
        };
        let shown = show(&b).await;
        assert_eq!(shown["work_lists"][0]["file"], b);
        assert!(shown["work_lists"][0]["next_run_at"].is_null());
        assert_eq!(
            column(&group(&shown, "one")["schedules"], "title"),
            ["message", "for A"]
        );

        let shown = show(&a).await;
        assert!(shown["work_lists"][0]["next_run_at"].is_string());
        assert_eq!(
            column(&group(&shown, "one")["schedules"], "title"),
            ["message"]
        );

        schedule("for B, later", Some(&b), 9, true).await;
        schedule("for B", Some(&b), 5, true).await;
        let shown = show(&b).await;
        let next: DateTime<Utc> = shown["work_lists"][0]["next_run_at"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!((next - Utc::now()).num_hours(), 4);
    }
}
