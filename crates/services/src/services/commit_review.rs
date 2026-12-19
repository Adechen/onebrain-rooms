//! Commit review status: agents attach a `review` to the messages in which
//! they ask for or give a review, and this turns those into one status per
//! commit that is not pushed yet. Once all of them passed, the user can push.
//!
//! Nothing here pushes on its own; only an explicit request does.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use db::models::{
    chat_session::ChatSession,
    commit_review::{CommitReview, CommitReviewVerdict, NewCommitReview},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use thiserror::Error;
use tokio::process::Command;
use ts_rs::TS;
use uuid::Uuid;

/// The name the user's own verdicts are stored under.
pub const USER_REVIEWER: &str = "you";
/// Commits listed when the branch has that many to push.
const MAX_COMMITS: usize = 100;
/// Commits one message may name.
const MAX_COMMITS_PER_REVIEW: usize = 50;
/// Reading a repository never takes this long.
const GIT_TIME_LIMIT: Duration = Duration::from_secs(30);
/// A push waits on the network, and may run the repository's pre-push hook.
const PUSH_TIME_LIMIT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Error)]
pub enum CommitReviewError {
    #[error("the chat has no Git workspace")]
    NoWorkspace,
    #[error("the branch does not track a remote branch")]
    NoUpstream,
    #[error("no such commit: {0}")]
    UnknownCommit(String),
    #[error("the branch changed; check the list again")]
    Stale,
    #[error("there is nothing to push")]
    NothingToPush,
    #[error("not every commit has passed review")]
    NotReviewed,
    #[error("git: {0}")]
    Git(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum CommitReviewStatus {
    /// Nobody asked for a review or gave one.
    Unreviewed,
    Pending,
    ChangesRequested,
    Passed,
}

/// A reviewer's latest word on a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CommitReviewerState {
    pub reviewer: String,
    pub verdict: CommitReviewVerdict,
    pub message_id: Option<Uuid>,
    pub at: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ReviewedCommit {
    pub sha: String,
    pub subject: String,
    pub committed_at: String,
    pub status: CommitReviewStatus,
    pub reviewers: Vec<CommitReviewerState>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
pub struct CommitReviewOverview {
    /// False when the chat has no Git workspace; the rest is then empty.
    pub has_repository: bool,
    pub branch: Option<String>,
    /// The remote branch a push goes to, such as `origin/main`.
    pub upstream: Option<String>,
    pub head_sha: Option<String>,
    /// The workspace has changes that no commit holds.
    pub dirty: bool,
    /// Commits the upstream does not have, newest first. Without an
    /// upstream, the latest commits of the branch.
    pub commits: Vec<ReviewedCommit>,
    /// More commits than listed.
    pub truncated: bool,
    /// There are commits to push and each of them passed.
    pub ready_to_push: bool,
}

#[derive(Debug, Clone, Deserialize, TS)]
pub struct MarkCommitReviewRequest {
    pub commit_sha: String,
    /// `passed` or `changes_requested`.
    pub verdict: CommitReviewVerdict,
}

/// The head and destination the user saw; a push of anything else is refused.
#[derive(Debug, Clone, Deserialize, TS)]
pub struct PushReviewedCommitsRequest {
    pub expected_head_sha: String,
    pub expected_upstream: String,
}

/// The `review` of a protocol `send` item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewNote {
    pub commits: Vec<String>,
    pub verdict: CommitReviewVerdict,
}

impl ReviewNote {
    /// Read an agent's `review`. A malformed one is `None`: it must not cost
    /// the agent its reply.
    pub fn parse(value: &serde_json::Value) -> Option<Self> {
        let verdict = serde_json::from_value(value.get("verdict")?.clone()).ok()?;
        let mut commits: Vec<String> = value
            .get("commits")?
            .as_array()?
            .iter()
            .filter_map(|commit| commit.as_str())
            .map(|commit| commit.trim().to_ascii_lowercase())
            .filter(|commit| is_sha(commit))
            .collect();
        commits.dedup();
        commits.truncate(MAX_COMMITS_PER_REVIEW);
        (!commits.is_empty()).then_some(Self { commits, verdict })
    }
}

/// A full or abbreviated SHA: never a ref name or a Git option.
fn is_sha(text: &str) -> bool {
    (7..=64).contains(&text.len()) && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// Store what a message said about its commits. Commits that the workspaces
/// do not have are skipped.
pub async fn record_note(
    pool: &SqlitePool,
    session_id: Uuid,
    workspaces: &[PathBuf],
    sender: &str,
    target: &str,
    note: &ReviewNote,
    message_id: Uuid,
) -> Result<usize, sqlx::Error> {
    // A request names who should review; a verdict comes from its sender.
    let reviewer = match note.verdict {
        CommitReviewVerdict::Requested => target,
        _ => sender,
    };
    // Asking the user to look is not a review someone has to file, and only
    // the user may speak as the user.
    if reviewer.eq_ignore_ascii_case(USER_REVIEWER) {
        return Ok(0);
    }
    let mut recorded = 0;
    for commit in &note.commits {
        let mut sha = None;
        for workspace in workspaces {
            sha = resolve_commit(workspace, commit).await;
            if sha.is_some() {
                break;
            }
        }
        let Some(sha) = sha else {
            tracing::warn!(%session_id, commit, "review names a commit the workspace does not have");
            continue;
        };
        CommitReview::create(
            pool,
            NewCommitReview {
                session_id,
                commit_sha: &sha,
                reviewer,
                recorded_by: sender,
                verdict: note.verdict,
                message_id: Some(message_id),
            },
        )
        .await?;
        recorded += 1;
    }
    Ok(recorded)
}

/// One commit's status from its rows, oldest first.
///
/// Each reviewer's latest row counts, so asking again after a fix puts a
/// reviewer back to pending. The user's verdict settles everything before
/// it. A member who asked for the review cannot pass the commit.
pub fn summarize(rows: &[&CommitReview]) -> (CommitReviewStatus, Vec<CommitReviewerState>) {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let asked = |name: &str| {
        rows.iter().any(|row| {
            row.verdict == CommitReviewVerdict::Requested && same(&row.recorded_by, name)
        })
    };
    let mut reviewers: Vec<CommitReviewerState> = Vec::new();
    for row in rows {
        if same(&row.reviewer, USER_REVIEWER) {
            reviewers.clear();
        } else if row.verdict == CommitReviewVerdict::Passed && asked(&row.reviewer) {
            continue;
        }
        reviewers.retain(|state| !same(&state.reviewer, &row.reviewer));
        reviewers.push(CommitReviewerState {
            reviewer: row.reviewer.clone(),
            verdict: row.verdict,
            message_id: row.message_id,
            at: row.created_at.clone(),
        });
    }
    let any = |verdict| reviewers.iter().any(|state| state.verdict == verdict);
    let status = if any(CommitReviewVerdict::ChangesRequested) {
        CommitReviewStatus::ChangesRequested
    } else if any(CommitReviewVerdict::Requested) {
        CommitReviewStatus::Pending
    } else if any(CommitReviewVerdict::Passed) {
        CommitReviewStatus::Passed
    } else {
        CommitReviewStatus::Unreviewed
    };
    (status, reviewers)
}

pub async fn overview(
    pool: &SqlitePool,
    session: &ChatSession,
) -> Result<CommitReviewOverview, CommitReviewError> {
    let mut overview = CommitReviewOverview::default();
    let Some(workspace) = session_workspace(session) else {
        return Ok(overview);
    };
    let Some(head) = read(&workspace, &["rev-parse", "--verify", "--quiet", "HEAD"]).await else {
        return Ok(overview);
    };
    overview.has_repository = true;
    overview.branch = read(&workspace, &["symbolic-ref", "--short", "--quiet", "HEAD"]).await;
    overview.upstream = upstream(&workspace).await.map(|upstream| upstream.name);
    overview.dirty = !git(
        &workspace,
        &["--no-optional-locks", "status", "--porcelain"],
        GIT_TIME_LIMIT,
    )
    .await?
    .trim()
    .is_empty();

    let range = match overview.upstream {
        Some(_) => format!("@{{upstream}}..{head}"),
        None => head.clone(),
    };
    let limit = format!("--max-count={}", MAX_COMMITS + 1);
    let log = git(
        &workspace,
        &["log", "--format=%H%x1f%cI%x1f%s", &limit, &range, "--"],
        GIT_TIME_LIMIT,
    )
    .await?;
    overview.head_sha = Some(head);

    let rows = CommitReview::list_for_session(pool, session.id).await?;
    for line in log.lines() {
        let mut fields = line.splitn(3, '\u{1f}');
        let (Some(sha), Some(at), Some(subject)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let of_commit: Vec<&CommitReview> =
            rows.iter().filter(|row| row.commit_sha == sha).collect();
        let (status, reviewers) = summarize(&of_commit);
        overview.commits.push(ReviewedCommit {
            sha: sha.to_string(),
            subject: subject.to_string(),
            committed_at: at.to_string(),
            status,
            reviewers,
        });
    }
    overview.truncated = overview.commits.len() > MAX_COMMITS;
    overview.commits.truncate(MAX_COMMITS);
    overview.ready_to_push = overview.upstream.is_some()
        && !overview.truncated
        && !overview.commits.is_empty()
        && overview
            .commits
            .iter()
            .all(|commit| commit.status == CommitReviewStatus::Passed);
    Ok(overview)
}

/// The user's own verdict on a commit.
pub async fn mark(
    pool: &SqlitePool,
    session: &ChatSession,
    request: &MarkCommitReviewRequest,
) -> Result<(), CommitReviewError> {
    let workspace = session_workspace(session).ok_or(CommitReviewError::NoWorkspace)?;
    let unknown = || CommitReviewError::UnknownCommit(request.commit_sha.clone());
    // `requested` would leave the commit waiting on the user for good.
    if request.verdict == CommitReviewVerdict::Requested || !is_sha(&request.commit_sha) {
        return Err(unknown());
    }
    let sha = resolve_commit(&workspace, &request.commit_sha)
        .await
        .ok_or_else(unknown)?;
    CommitReview::create(
        pool,
        NewCommitReview {
            session_id: session.id,
            commit_sha: &sha,
            reviewer: USER_REVIEWER,
            recorded_by: USER_REVIEWER,
            verdict: request.verdict,
            message_id: None,
        },
    )
    .await?;
    Ok(())
}

/// Push the branch to the remote branch it tracks, when every commit passed
/// and nothing moved since the user looked. Never forces.
pub async fn push(
    pool: &SqlitePool,
    session: &ChatSession,
    request: &PushReviewedCommitsRequest,
) -> Result<(), CommitReviewError> {
    let workspace = session_workspace(session).ok_or(CommitReviewError::NoWorkspace)?;
    let overview = overview(pool, session).await?;
    let upstream = upstream(&workspace)
        .await
        .ok_or(CommitReviewError::NoUpstream)?;
    if overview.head_sha.as_deref() != Some(request.expected_head_sha.as_str())
        || upstream.name != request.expected_upstream
    {
        return Err(CommitReviewError::Stale);
    }
    if overview.commits.is_empty() {
        return Err(CommitReviewError::NothingToPush);
    }
    if !overview.ready_to_push {
        return Err(CommitReviewError::NotReviewed);
    }
    // The exact commit that was checked, not whatever HEAD is by now.
    let refspec = format!("{}:{}", request.expected_head_sha, upstream.remote_ref);
    // Hooks and credential helpers are found where the user's terminal does.
    // Asking the shell is slow, so only a push does it.
    let path = utils::shell::user_path().await;
    git_with_path(
        &workspace,
        &["push", "--", &upstream.remote, &refspec],
        PUSH_TIME_LIMIT,
        Some(&path)
            .filter(|path| !path.is_empty())
            .map(|path| path.as_os_str()),
    )
    .await?;
    Ok(())
}

fn session_workspace(session: &ChatSession) -> Option<PathBuf> {
    session
        .default_workspace_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
}

struct Upstream {
    /// `origin/main`
    name: String,
    /// `origin`
    remote: String,
    /// `refs/heads/main`
    remote_ref: String,
}

async fn upstream(workspace: &Path) -> Option<Upstream> {
    let branch = read(workspace, &["symbolic-ref", "--quiet", "HEAD"]).await?;
    let format = "--format=%(upstream:short)%1f%(upstream:remotename)%1f%(upstream:remoteref)";
    let fields = read(workspace, &["for-each-ref", format, &branch]).await?;
    let mut fields = fields.split('\u{1f}').map(str::to_string);
    let upstream = Upstream {
        name: fields.next()?,
        remote: fields.next()?,
        remote_ref: fields.next()?,
    };
    // A branch may track another local branch, whose remote is `.`.
    let pushable = !upstream.name.is_empty()
        && !upstream.remote.is_empty()
        && upstream.remote != "."
        && upstream.remote_ref.starts_with("refs/heads/");
    if !pushable {
        return None;
    }
    // The remote branch may be gone, and with it the range to compare.
    let tracked = ["rev-parse", "--verify", "--quiet", "@{upstream}"];
    read(workspace, &tracked).await?;
    Some(upstream)
}

async fn resolve_commit(workspace: &Path, sha: &str) -> Option<String> {
    let spec = format!("{sha}^{{commit}}");
    read(workspace, &["rev-parse", "--verify", "--quiet", &spec]).await
}

/// A Git answer that may be missing.
async fn read(workspace: &Path, args: &[&str]) -> Option<String> {
    git(workspace, args, GIT_TIME_LIMIT)
        .await
        .ok()
        .map(|out| out.trim().to_string())
        .filter(|out| !out.is_empty())
}

async fn git(
    workspace: &Path,
    args: &[&str],
    limit: Duration,
) -> Result<String, CommitReviewError> {
    git_with_path(workspace, args, limit, None).await
}

async fn git_with_path(
    workspace: &Path,
    args: &[&str],
    limit: Duration,
    path: Option<&std::ffi::OsStr>,
) -> Result<String, CommitReviewError> {
    let mut command = Command::new("git");
    command
        .args(args)
        .current_dir(workspace)
        // Never wait for a person at a prompt no one can see.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| CommitReviewError::Git("timed out".to_string()))?
        .map_err(|err| CommitReviewError::Git(err.to_string()))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (message, _) = crate::services::brain_redact::redact(stderr.trim());
    Err(CommitReviewError::Git(message))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn row(reviewer: &str, by: &str, verdict: CommitReviewVerdict) -> CommitReview {
        CommitReview {
            id: Uuid::new_v4(),
            session_id: Uuid::nil(),
            commit_sha: "a".repeat(40),
            reviewer: reviewer.to_string(),
            recorded_by: by.to_string(),
            verdict,
            message_id: None,
            created_at: String::new(),
        }
    }

    fn status(rows: &[CommitReview]) -> CommitReviewStatus {
        summarize(&rows.iter().collect::<Vec<_>>()).0
    }

    #[test]
    fn a_commit_passes_once_every_reviewer_asked_has_passed_it() {
        use CommitReviewVerdict::*;
        let mut rows = vec![];
        assert_eq!(status(&rows), CommitReviewStatus::Unreviewed);
        rows.push(row("codex", "claude", Requested));
        rows.push(row("antigravity", "claude", Requested));
        rows.push(row("codex", "codex", Passed));
        assert_eq!(status(&rows), CommitReviewStatus::Pending);
        rows.push(row("antigravity", "antigravity", ChangesRequested));
        assert_eq!(status(&rows), CommitReviewStatus::ChangesRequested);
        // Asked again after a fix, then passed.
        rows.push(row("antigravity", "claude", Requested));
        assert_eq!(status(&rows), CommitReviewStatus::Pending);
        rows.push(row("Antigravity", "Antigravity", Passed));
        assert_eq!(status(&rows), CommitReviewStatus::Passed);
    }

    #[test]
    fn the_member_who_asked_cannot_pass_but_the_user_can() {
        use CommitReviewVerdict::*;
        let mut rows = vec![
            row("codex", "claude", Requested),
            row("claude", "claude", Passed),
        ];
        assert_eq!(status(&rows), CommitReviewStatus::Pending);
        rows.push(row("you", "you", Passed));
        assert_eq!(status(&rows), CommitReviewStatus::Passed);
        // A later finding still counts.
        rows.push(row("codex", "codex", ChangesRequested));
        assert_eq!(status(&rows), CommitReviewStatus::ChangesRequested);
    }

    #[test]
    fn a_review_names_shas_and_a_known_verdict_or_is_ignored() {
        let note = ReviewNote::parse(&json!({
            "commits": ["6F9741D", "--all", "HEAD", "main", "f4133fa"], "verdict": "passed"
        }))
        .unwrap();
        assert_eq!(note.commits, ["6f9741d", "f4133fa"]);
        for bad in [
            json!({"commits": ["6f9741d"], "verdict": "fine"}),
            json!({"commits": ["HEAD"], "verdict": "passed"}),
            json!({"commits": "6f9741d", "verdict": "passed"}),
            json!("passed"),
        ] {
            assert_eq!(ReviewNote::parse(&bad), None, "{bad}");
        }
    }

    async fn run_git(dir: &Path, args: &[&str]) -> String {
        let mut full = vec!["-c", "user.name=t", "-c", "user.email=t@example.com"];
        full.extend(["-c", "commit.gpgsign=false"]);
        full.extend_from_slice(args);
        let out = git(dir, &full, GIT_TIME_LIMIT).await.unwrap();
        out.trim().to_string()
    }

    #[tokio::test]
    async fn only_reviewed_commits_are_pushed_and_only_to_the_branch_shown() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let root = tempfile::tempdir().unwrap();
        let remote = root.path().join("remote.git");
        let work = root.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let remote_path = remote.to_str().unwrap();
        run_git(root.path(), &["init", "-q", "--bare", remote_path]).await;
        run_git(&work, &["init", "-q", "-b", "topic"]).await;
        run_git(&work, &["commit", "-q", "--allow-empty", "-m", "base"]).await;
        run_git(&work, &["remote", "add", "fork", remote_path]).await;

        let session_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, status, default_workspace_path) \
             VALUES (?1, 't', 'active', ?2)",
        )
        .bind(session_id)
        .bind(work.to_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
        let session = ChatSession::find_by_id(&pool, session_id)
            .await
            .unwrap()
            .unwrap();

        // No upstream yet: commits are listed, nothing can be pushed.
        let seen = overview(&pool, &session).await.unwrap();
        assert_eq!((seen.commits.len(), seen.upstream), (1, None));
        assert!(!seen.ready_to_push);

        run_git(&work, &["push", "-q", "-u", "fork", "topic:shared"]).await;
        run_git(&work, &["commit", "-q", "--allow-empty", "-m", "one"]).await;
        let one = run_git(&work, &["rev-parse", "HEAD"]).await;
        run_git(&work, &["commit", "-q", "--allow-empty", "-m", "two"]).await;
        let two = run_git(&work, &["rev-parse", "HEAD"]).await;

        let passed = |commits: &[&str]| ReviewNote {
            commits: commits.iter().map(|commit| commit.to_string()).collect(),
            verdict: CommitReviewVerdict::Passed,
        };
        let places = [work.clone()];
        let message = Uuid::new_v4();
        // A commit this repository does not have is skipped.
        let note = passed(&[&one[..7], "0123456"]);
        let recorded = record_note(
            &pool, session_id, &places, "codex", "claude", &note, message,
        );
        assert_eq!(recorded.await.unwrap(), 1);
        // Nobody speaks for the user.
        let note = passed(&[&two]);
        let recorded = record_note(&pool, session_id, &places, "you", "claude", &note, message);
        assert_eq!(recorded.await.unwrap(), 0);

        let seen = overview(&pool, &session).await.unwrap();
        assert_eq!(seen.upstream.as_deref(), Some("fork/shared"));
        let listed: Vec<_> = seen
            .commits
            .iter()
            .map(|commit| (commit.subject.as_str(), commit.status))
            .collect();
        assert_eq!(
            listed,
            [
                ("two", CommitReviewStatus::Unreviewed),
                ("one", CommitReviewStatus::Passed)
            ]
        );

        let request = |head: &str, upstream: &str| PushReviewedCommitsRequest {
            expected_head_sha: head.to_string(),
            expected_upstream: upstream.to_string(),
        };
        assert!(matches!(
            push(&pool, &session, &request(&two, "fork/shared")).await,
            Err(CommitReviewError::NotReviewed)
        ));
        let by_user = MarkCommitReviewRequest {
            commit_sha: two.clone(),
            verdict: CommitReviewVerdict::Passed,
        };
        mark(&pool, &session, &by_user).await.unwrap();
        for stale in [request(&one, "fork/shared"), request(&two, "fork/topic")] {
            assert!(matches!(
                push(&pool, &session, &stale).await,
                Err(CommitReviewError::Stale)
            ));
        }
        push(&pool, &session, &request(&two, "fork/shared"))
            .await
            .unwrap();
        assert_eq!(run_git(&remote, &["rev-parse", "shared"]).await, two);
        let seen = overview(&pool, &session).await.unwrap();
        assert!(seen.commits.is_empty() && !seen.ready_to_push);
    }
}
