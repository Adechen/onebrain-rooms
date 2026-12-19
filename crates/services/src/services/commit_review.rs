//! Commit review status: agents attach a `review` to the messages in which
//! they ask for or give a review, and this turns those into one status per
//! commit that is not pushed yet. Once all of them passed, the user can push.
//!
//! Nothing here pushes on its own; only an explicit request does.

use std::{
    collections::HashMap,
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
use tokio::{process::Command, sync::Mutex};
use ts_rs::TS;
use uuid::Uuid;

/// The name the user's own verdicts are stored under.
pub const USER_REVIEWER: &str = "you";
/// Commits listed of a branch without an upstream, only to look at.
const MAX_RECENT_COMMITS: usize = 100;
/// Commits to push that are listed and checked. A branch further ahead than
/// this is pushed from a terminal.
const MAX_UNPUSHED_COMMITS: usize = 1000;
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
    Git(&'static str),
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
    /// False for a pass nobody else asked this member for: worth knowing,
    /// but it does not make the commit pass.
    pub counted: bool,
}

/// Why the branch cannot be pushed from here, whatever the reviews say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum CommitPushBlock {
    NoUpstream,
    /// The remote pushes to several places at once.
    SeveralDestinations,
    /// The remote pushes to another repository than it fetches from, so the
    /// commits missing there are not known.
    OtherDestination,
    TooManyCommits,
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
    /// The repository that push reaches, such as `github.com/owner/repo`:
    /// what Git resolves the remote to, without credentials. No two
    /// repositories share it, so a push is checked against it too.
    pub destination: Option<String>,
    pub push_block: Option<CommitPushBlock>,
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
    pub expected_destination: String,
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
    // Nobody reviews for themselves.
    if note.verdict == CommitReviewVerdict::Requested && reviewer.eq_ignore_ascii_case(sender) {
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
/// it. A member's pass counts only when another member asked them for it
/// before, and never for a member who asked for a review of the commit: else
/// whoever wrote a commit could pass it alone.
pub fn summarize(rows: &[&CommitReview]) -> (CommitReviewStatus, Vec<CommitReviewerState>) {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let asked = |name: &str| {
        rows.iter().any(|row| {
            row.verdict == CommitReviewVerdict::Requested && same(&row.recorded_by, name)
        })
    };
    let mut reviewers: Vec<CommitReviewerState> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let by_user = same(&row.reviewer, USER_REVIEWER);
        let counted = by_user
            || row.verdict != CommitReviewVerdict::Passed
            || (!asked(&row.reviewer)
                && rows[..index].iter().any(|earlier| {
                    earlier.verdict == CommitReviewVerdict::Requested
                        && same(&earlier.reviewer, &row.reviewer)
                }));
        if by_user {
            reviewers.clear();
        } else if !counted
            && reviewers
                .iter()
                .any(|state| state.counted && same(&state.reviewer, &row.reviewer))
        {
            // It does not take back an open request or a finding either.
            continue;
        }
        reviewers.retain(|state| !same(&state.reviewer, &row.reviewer));
        reviewers.push(CommitReviewerState {
            reviewer: row.reviewer.clone(),
            verdict: row.verdict,
            message_id: row.message_id,
            at: row.created_at.clone(),
            counted,
        });
    }
    let any = |verdict| {
        reviewers
            .iter()
            .any(|state| state.counted && state.verdict == verdict)
    };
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
    match upstream(&workspace).await {
        Some(upstream) => {
            match destination(&workspace, &upstream.remote).await {
                Ok(destination) => overview.destination = Some(destination),
                Err(block) => overview.push_block = Some(block),
            }
            overview.upstream = Some(upstream.name);
        }
        None => overview.push_block = Some(CommitPushBlock::NoUpstream),
    }
    overview.dirty = !git(
        &workspace,
        &["--no-optional-locks", "status", "--porcelain"],
        GIT_TIME_LIMIT,
    )
    .await?
    .trim()
    .is_empty();

    let (range, max_commits) = match overview.upstream {
        Some(_) => (format!("@{{upstream}}..{head}"), MAX_UNPUSHED_COMMITS),
        None => (head.clone(), MAX_RECENT_COMMITS),
    };
    let limit = format!("--max-count={}", max_commits + 1);
    let log = git(
        &workspace,
        &["log", "--format=%H%x1f%cI%x1f%s", &limit, &range, "--"],
        GIT_TIME_LIMIT,
    )
    .await?;
    overview.head_sha = Some(head);

    let rows = CommitReview::list_for_session(pool, session.id).await?;
    let mut by_commit: HashMap<&str, Vec<&CommitReview>> = HashMap::new();
    for row in &rows {
        by_commit.entry(&row.commit_sha).or_default().push(row);
    }
    for line in log.lines() {
        let mut fields = line.splitn(3, '\u{1f}');
        let (Some(sha), Some(at), Some(subject)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (status, reviewers) = summarize(by_commit.get(sha).map_or(&[], Vec::as_slice));
        overview.commits.push(ReviewedCommit {
            sha: sha.to_string(),
            subject: subject.to_string(),
            committed_at: at.to_string(),
            status,
            reviewers,
        });
    }
    overview.truncated = overview.commits.len() > max_commits;
    overview.commits.truncate(max_commits);
    if overview.truncated && overview.push_block.is_none() {
        overview.push_block = Some(CommitPushBlock::TooManyCommits);
    }
    overview.ready_to_push = overview.push_block.is_none()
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
    /// One push at a time; the next one then sees what this one did.
    static PUSHING: Mutex<()> = Mutex::const_new(());

    let workspace = session_workspace(session).ok_or(CommitReviewError::NoWorkspace)?;
    let _pushing = PUSHING.lock().await;
    // Hooks and credential helpers are found where the user's terminal does.
    // Asking the shell is slow, so only a push does it, and before the checks
    // so that nothing slow comes between them and the push.
    let path = utils::shell::user_path().await;
    let overview = overview(pool, session).await?;
    let upstream = upstream(&workspace)
        .await
        .ok_or(CommitReviewError::NoUpstream)?;
    let destination = destination(&workspace, &upstream.remote).await.ok();
    if overview.head_sha.as_deref() != Some(request.expected_head_sha.as_str())
        || upstream.name != request.expected_upstream
        || destination.as_deref() != Some(request.expected_destination.as_str())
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
    // Only that commit: the user's settings may add tags or submodules.
    let args = [
        "push",
        "--no-follow-tags",
        "--recurse-submodules=check",
        "--",
        &upstream.remote,
        &refspec,
    ];
    git_with_path(
        &workspace,
        &args,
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

/// The one repository a push to `remote` reaches. Its name alone does not
/// tell: `pushurl` and `pushInsteadOf` may send a push elsewhere.
async fn destination(workspace: &Path, remote: &str) -> Result<String, CommitPushBlock> {
    let urls = |push: bool| async move {
        let mut args = vec!["remote", "get-url", "--all"];
        if push {
            args.push("--push");
        }
        args.extend(["--", remote]);
        read(workspace, &args).await.unwrap_or_default()
    };
    let (push, fetch) = (urls(true).await, urls(false).await);
    let mut push = push.lines();
    let push_url = push.next().unwrap_or_default();
    if push.next().is_some() {
        return Err(CommitPushBlock::SeveralDestinations);
    }
    // Git fetches from the first URL only, and reads a relative path from the
    // top of the working tree.
    let fetch_url = fetch.lines().next().unwrap_or_default();
    let top = read(workspace, &["rev-parse", "--show-toplevel"]).await;
    let top = top.as_deref().map_or(workspace, Path::new);
    match repository_of(push_url, top) {
        Some(to) if repository_of(fetch_url, top).as_ref() == Some(&to) => Ok(to),
        _ => Err(CommitPushBlock::OtherDestination),
    }
}

/// Hosts where `owner/repo` is one repository, over HTTPS or SSH, with or
/// without `.git`. Elsewhere any of these may lead to another one.
const FORGES: [&str; 3] = ["github.com", "gitlab.com", "bitbucket.org"];

/// The repository a remote URL names, as shown to the user: `host/owner/repo`
/// on a known forge, else the URL; a local one by its real path. Different
/// repositories never read the same. Holds no password or token. `None` when
/// it cannot be told, and then nothing is pushed there from here.
fn repository_of(url: &str, top: &Path) -> Option<String> {
    let url = url.trim();
    // `helper::address` runs a remote helper; what it reaches is unknown.
    if url.is_empty() || url.contains("::") {
        return None;
    }
    let local = |path: &str| {
        let path = std::fs::canonicalize(top.join(path)).ok()?;
        Some(path.to_string_lossy().into_owned())
    };
    let (scheme, authority, path) = if let Some((scheme, rest)) = url.split_once("://") {
        // A query may hold a token, and may choose the repository.
        if rest.contains(['?', '#']) {
            return None;
        }
        let (authority, path) = rest.split_at(rest.find('/')?);
        let scheme = scheme.to_ascii_lowercase();
        if scheme == "file" {
            let here = authority.is_empty() || authority.eq_ignore_ascii_case("localhost");
            return (here && !path.contains('%')).then(|| local(path)).flatten();
        }
        (scheme, authority, path.to_string())
    } else {
        // `user@host:path`, but not a local path or a Windows drive.
        match url.split_once(':') {
            Some((authority, path)) if authority.len() > 1 && !authority.contains(['/', '\\']) => {
                // Without a leading slash it starts at the user's home.
                let path = if path.starts_with('/') {
                    path.to_string()
                } else if path.starts_with('~') {
                    format!("/{path}")
                } else {
                    format!("/~/{path}")
                };
                ("ssh".to_string(), authority, path)
            }
            _ => return local(url),
        }
    };
    let (user, host) = match authority.rsplit_once('@') {
        Some((user, host)) => (user.split(':').next().unwrap_or_default(), host),
        None => ("", authority),
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let path = path.trim_end_matches('/');
    if FORGES.contains(&host.as_str()) && matches!(scheme.as_str(), "https" | "ssh") {
        let path = path.strip_prefix("/~/").unwrap_or(path);
        let path = path.strip_suffix(".git").unwrap_or(path);
        return Some(format!("{host}/{}", path.trim_start_matches('/')));
    }
    // Over SSH the user decides whose home the path is in; in an HTTPS URL
    // this place may hold a token.
    let user = match scheme.as_str() {
        "ssh" if !user.is_empty() => format!("{user}@"),
        _ => String::new(),
    };
    Some(format!("{scheme}://{user}{host}{path}"))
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
        // `failure` reads the English messages.
        .env("LC_MESSAGES", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| CommitReviewError::Git("it took too long and was stopped"))?
        .map_err(|err| {
            tracing::warn!(error = %err, "git did not start");
            CommitReviewError::Git("it could not be started")
        })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(CommitReviewError::Git(failure(&stderr)))
}

/// What went wrong, in words of our own: hooks and credential helpers write
/// to stderr too, and what they print may be private.
fn failure(stderr: &str) -> &'static str {
    let stderr = stderr.to_ascii_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| stderr.contains(part));
    if has(&["(non-fast-forward)", "(fetch first)", "(stale info)"]) {
        "the remote branch has commits this one lacks; pull them first"
    } else if has(&["[remote rejected]", "protected branch"]) {
        "the remote refused the branch, for example because it is protected"
    } else if has(&[
        "authentication failed",
        "could not read username",
        "could not read password",
        "permission denied",
        "permission to ",
        "error: 403",
        "host key verification failed",
    ]) {
        "the remote did not accept this Mac's credentials"
    } else if has(&[
        "could not resolve host",
        "failed to connect",
        "couldn't connect",
        "connection refused",
        "connection timed out",
        "network is unreachable",
    ]) {
        "the remote could not be reached"
    } else if has(&[
        "repository not found",
        "does not appear to be a git repository",
    ]) {
        "the remote repository was not found, or this Mac may not see it"
    } else {
        "the command failed; run it in a terminal to see why"
    }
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
    fn a_pass_nobody_else_asked_for_is_shown_but_does_not_count() {
        use CommitReviewVerdict::*;
        // Whoever wrote the commit passes it, alone or by asking themselves.
        for rows in [
            vec![row("claude", "claude", Passed)],
            vec![
                row("claude", "claude", Requested),
                row("claude", "claude", Passed),
            ],
            // The request has to come first.
            vec![
                row("codex", "codex", Passed),
                row("codex", "claude", Requested),
            ],
        ] {
            assert_ne!(status(&rows), CommitReviewStatus::Passed, "{rows:?}");
        }
        let alone = row("claude", "claude", Passed);
        let (status_alone, states) = summarize(&[&alone]);
        assert_eq!(status_alone, CommitReviewStatus::Unreviewed);
        assert!(!states[0].counted);
        // Nor does it take back a finding.
        let rows = [
            row("codex", "codex", ChangesRequested),
            row("codex", "codex", Passed),
        ];
        assert_eq!(status(&rows), CommitReviewStatus::ChangesRequested);
    }

    #[test]
    fn a_destination_names_one_repository_and_no_credentials() {
        let root = tempfile::tempdir().unwrap();
        let top = root.path().canonicalize().unwrap();
        let of = |url: &str| repository_of(url, &top);
        for url in [
            "https://github.com/o/r.git",
            "https://me:secret@GitHub.com/o/r/",
            "ssh://git@github.com/o/r.git",
            "git@github.com:o/r.git",
        ] {
            assert_eq!(of(url).as_deref(), Some("github.com/o/r"), "{url}");
        }
        // On any other host these may all be different repositories.
        let others = [
            "https://me:secret@git.example/o/r.git",
            "https://git.example/o/r",
            "ssh://git@git.example/o/r.git",
            "git@git.example:o/r.git",
            "ssh://bob:secret@git.example/~/o/r.git",
            "git@git.example:o/r",
        ]
        .map(|url| of(url).unwrap());
        assert_eq!(others[0], "https://git.example/o/r.git");
        assert!(others.iter().all(|name| !name.contains("secret")));
        let distinct: std::collections::HashSet<_> = others.iter().collect();
        assert_eq!(distinct.len(), others.len(), "{others:?}");
        assert_eq!(of("git@git.example:o/r"), of("ssh://git@git.example/~/o/r"));

        // Local ones go by their real path, which keeps `.git`.
        for name in ["r", "r.git", "github.com/o/r"] {
            std::fs::create_dir_all(top.join(name)).unwrap();
        }
        let path = |name: &str| Some(top.join(name).to_string_lossy().into_owned());
        assert_eq!(of("r"), path("r"));
        assert_eq!(of("./r.git/"), path("r.git"));
        assert_eq!(
            of(&format!("file://{}", top.join("r.git").display())),
            path("r.git")
        );
        assert_ne!(of("github.com/o/r"), of("https://github.com/o/r"));
        for unknown in [
            "ext::sh -c x",
            "gone",
            "https://git.example/r?token=secret",
            "file://elsewhere/r",
        ] {
            assert_eq!(of(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn a_git_failure_never_repeats_what_was_printed() {
        assert!(failure("! [rejected] a -> b (fetch first)").contains("pull"));
        assert!(failure("fatal: Authentication failed for 'https://x'").contains("credentials"));
        assert!(!failure("hook: private thing").contains("private"));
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
        let asked = ReviewNote {
            commits: vec![one.clone()],
            verdict: CommitReviewVerdict::Requested,
        };
        for (target, count) in [("codex", 1), ("claude", 0)] {
            let recorded = record_note(
                &pool, session_id, &places, "claude", target, &asked, message,
            );
            assert_eq!(recorded.await.unwrap(), count);
        }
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
            expected_destination: remote
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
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
        // The same remote name, but a push would go elsewhere.
        // Only `.git` tells the two apart.
        let other = root.path().join("remote");
        let other_path = other.to_str().unwrap();
        run_git(root.path(), &["init", "-q", "--bare", other_path]).await;
        let set_push_url = ["remote", "set-url", "--push", "fork", other_path];
        run_git(&work, &set_push_url).await;
        let seen = overview(&pool, &session).await.unwrap();
        assert_eq!(seen.push_block, Some(CommitPushBlock::OtherDestination));
        assert!(!seen.ready_to_push && seen.destination.is_none());
        let add_push_url = ["remote", "set-url", "--add", "--push", "fork", remote_path];
        run_git(&work, &add_push_url).await;
        let seen = overview(&pool, &session).await.unwrap();
        assert_eq!(seen.push_block, Some(CommitPushBlock::SeveralDestinations));
        assert!(matches!(
            push(&pool, &session, &request(&two, "fork/shared")).await,
            Err(CommitReviewError::Stale)
        ));
        assert_eq!(run_git(&other, &["for-each-ref"]).await, "");
        run_git(&work, &["config", "--unset-all", "remote.fork.pushurl"]).await;

        // Tags stay here, even when the user's settings push them along.
        run_git(&work, &["config", "push.followTags", "true"]).await;
        run_git(&work, &["tag", "-a", "v1", "-m", "v1"]).await;
        push(&pool, &session, &request(&two, "fork/shared"))
            .await
            .unwrap();
        assert_eq!(run_git(&remote, &["tag"]).await, "");
        assert_eq!(run_git(&remote, &["rev-parse", "shared"]).await, two);
        let seen = overview(&pool, &session).await.unwrap();
        assert!(seen.commits.is_empty() && !seen.ready_to_push);
    }
}
