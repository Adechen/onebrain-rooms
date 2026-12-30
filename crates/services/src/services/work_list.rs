//! A chat's work list: a Markdown checklist the agents tick off themselves.
//!
//! The file is the only copy. It is read and parsed here, never by an agent,
//! so showing progress costs no tokens. Marks: `[ ]` to do, `[~]` or `[/]` in
//! progress, `[!]` blocked, `[x]` done. An unknown mark counts as to do, so
//! that a list is never taken for finished by mistake.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use db::models::{
    chat_session::{ChatSession, ChatSessionWorktreeMode},
    chat_work_list::ChatWorkList,
};
use serde::Serialize;
use sqlx::SqlitePool;
use ts_rs::TS;

use super::session_worktree::SessionWorktreeService;

const DEFAULT_FILE: &str = "TODO.md";
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum WorkListItemStatus {
    Todo,
    Doing,
    Blocked,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct WorkListItem {
    pub line: u32,
    pub status: WorkListItemStatus,
    pub text: String,
    /// Indented below another item.
    pub nested: bool,
}

/// Why there are no items to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(use_ts_enum)]
pub enum WorkListProblem {
    NoWorkspace,
    NotFound,
    TooLarge,
    Unreadable,
    NoItems,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct WorkList {
    /// The path as it was set; null while the default is used.
    pub path: Option<String>,
    /// The file that is read.
    pub file: Option<String>,
    pub items: Vec<WorkListItem>,
    #[ts(type = "string | null")]
    pub modified_at: Option<DateTime<Utc>>,
    pub problem: Option<WorkListProblem>,
}

/// Whether every item in this file is done or waits for the user.
pub async fn is_finished(file: PathBuf) -> Result<bool, WorkListProblem> {
    let (items, _) = read_items(file).await?;
    Ok(all_settled(&items))
}

fn all_settled(items: &[WorkListItem]) -> bool {
    items.iter().all(|item| {
        matches!(
            item.status,
            WorkListItemStatus::Done | WorkListItemStatus::Blocked
        )
    })
}

/// A schedule keeps its own list, so that path must stand on its own.
pub fn validate_file(file: &str) -> Result<(), String> {
    if normalize_path(file)?.as_deref() != Some(file) || !Path::new(file).is_absolute() {
        return Err("Give the full path of the work list.".to_string());
    }
    Ok(())
}

/// Check a path typed by the user; `None` means the default. The file need
/// not exist yet, because an agent may still have to write it.
pub fn normalize_path(input: &str) -> Result<Option<String>, String> {
    let path = input.trim().trim_matches(['"', '\'']).trim();
    if path.is_empty() {
        return Ok(None);
    }
    let is_markdown = Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
    if !is_markdown {
        return Err("The work list must be a .md file.".to_string());
    }
    Ok(Some(path.to_string()))
}

pub async fn load(pool: &SqlitePool, session: &ChatSession) -> Result<WorkList, String> {
    let path = ChatWorkList::path(pool, session.id)
        .await
        .map_err(|err| err.to_string())?;
    let wanted = path.as_deref().unwrap_or(DEFAULT_FILE);
    let file = match wanted.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().map(|home| home.join(rest)),
        None if Path::new(wanted).is_absolute() => Some(PathBuf::from(wanted)),
        None => workspace(pool, session)
            .await?
            .map(|root| root.join(wanted)),
    };
    let mut list = WorkList {
        path,
        file: file.as_ref().map(|file| file.display().to_string()),
        items: Vec::new(),
        modified_at: None,
        problem: None,
    };
    let Some(file) = file else {
        list.problem = Some(WorkListProblem::NoWorkspace);
        return Ok(list);
    };
    match read_items(file).await {
        Ok((items, modified_at)) => {
            list.items = items;
            list.modified_at = modified_at;
        }
        Err(problem) => list.problem = Some(problem),
    }
    Ok(list)
}

async fn read_items(
    file: PathBuf,
) -> Result<(Vec<WorkListItem>, Option<DateTime<Utc>>), WorkListProblem> {
    let (text, modified_at) = tokio::task::spawn_blocking(move || read(&file))
        .await
        .unwrap_or(Err(WorkListProblem::Unreadable))?;
    let items = parse(&text);
    if items.is_empty() {
        return Err(WorkListProblem::NoItems);
    }
    Ok((items, modified_at))
}

/// The folder the members work in: the chat's own worktree while it has one.
/// A failed lookup is an error, not "no worktree": the main workspace may hold
/// a different list.
async fn workspace(pool: &SqlitePool, session: &ChatSession) -> Result<Option<PathBuf>, String> {
    if session.worktree_mode == ChatSessionWorktreeMode::Isolated {
        let worktree = SessionWorktreeService::new(pool.clone())
            .get_latest_for_session(session.id)
            .await
            .map_err(|err| format!("Failed to inspect session worktree: {err}"))?;
        if let Some(worktree) = worktree
            && worktree.status.is_active_for_workspace()
        {
            return Ok(Some(PathBuf::from(worktree.worktree_path)));
        }
    }
    Ok(session
        .default_workspace_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from))
}

fn read(file: &Path) -> Result<(String, Option<DateTime<Utc>>), WorkListProblem> {
    let problem = |err: std::io::Error| match err.kind() {
        std::io::ErrorKind::NotFound => WorkListProblem::NotFound,
        _ => WorkListProblem::Unreadable,
    };
    // Looked at before opening: opening a pipe would wait for a writer.
    let metadata = std::fs::metadata(file).map_err(problem)?;
    if !metadata.is_file() {
        return Err(WorkListProblem::Unreadable);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(problem)?;
    // Part of a list could look finished, so a longer file is refused.
    if bytes.len() as u64 > MAX_BYTES {
        return Err(WorkListProblem::TooLarge);
    }
    let text = String::from_utf8(bytes).map_err(|_| WorkListProblem::Unreadable)?;
    Ok((text, metadata.modified().ok().map(DateTime::<Utc>::from)))
}

fn parse(text: &str) -> Vec<WorkListItem> {
    let mut items = Vec::new();
    // The marker that opened a code block: examples in there are not items.
    let mut fence: Option<(char, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let content = line.trim_start();
        if let Some(marker @ ('`' | '~')) = content.chars().next() {
            let length = content.chars().take_while(|c| *c == marker).count();
            match fence {
                Some((open, opened)) => {
                    if marker == open && length >= opened && content[length..].trim().is_empty() {
                        fence = None;
                    }
                    continue;
                }
                None if length >= 3 => {
                    fence = Some((marker, length));
                    continue;
                }
                None => {}
            }
        }
        if fence.is_some() {
            continue;
        }
        if let Some((status, text)) = parse_item(content) {
            items.push(WorkListItem {
                line: index as u32 + 1,
                status,
                text: text.to_string(),
                nested: content.len() < line.len(),
            });
        }
    }
    items
}

/// `- [x] text`, also with `*`, `+`, `1.` or `1)`.
fn parse_item(content: &str) -> Option<(WorkListItemStatus, &str)> {
    let rest = content.strip_prefix(['-', '*', '+']).or_else(|| {
        let number = content.trim_start_matches(|c: char| c.is_ascii_digit());
        (number.len() < content.len())
            .then(|| number.strip_prefix(['.', ')']))
            .flatten()
    })?;
    let rest = rest
        .strip_prefix([' ', '\t'])?
        .trim_start()
        .strip_prefix('[')?;
    let mut chars = rest.chars();
    let mark = chars.next()?;
    let text = chars.as_str().strip_prefix(']')?;
    // `[x](link)` is a link, not a checkbox.
    if !text.is_empty() && !text.starts_with([' ', '\t']) {
        return None;
    }
    let status = match mark {
        'x' | 'X' => WorkListItemStatus::Done,
        '!' => WorkListItemStatus::Blocked,
        '~' | '/' => WorkListItemStatus::Doing,
        _ => WorkListItemStatus::Todo,
    };
    Some((status, text.trim()))
}

#[cfg(test)]
mod tests {
    use super::{WorkListItemStatus::*, *};

    #[test]
    fn reads_every_mark_and_skips_what_is_not_an_item() {
        let items = parse(
            "# 規則\n- 不要 push\n- [x](https://example.com)\n```\n- [ ] example\n```\n\
             - [x] 1. 可以輸入 `tf`\r\n  - [ ] 子項目\n* [~] bode\n2. [!] 卡住：圖要放哪裡\n- [?] unknown\n- [ ]\n",
        );
        let seen: Vec<_> = items
            .iter()
            .map(|item| (item.line, item.status, item.text.as_str(), item.nested))
            .collect();
        assert_eq!(
            seen,
            vec![
                (7, Done, "1. 可以輸入 `tf`", false),
                (8, Todo, "子項目", true),
                (9, Doing, "bode", false),
                (10, Blocked, "卡住：圖要放哪裡", false),
                (11, Todo, "unknown", false),
                (12, Todo, "", false),
            ]
        );
    }

    #[test]
    fn a_fence_ends_only_with_its_own_marker() {
        let items = parse("````\n```\n- [ ] in\n~~~\n````\n- [x] out\n");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text, "out");
    }

    #[test]
    fn finished_means_only_done_or_blocked_items_are_left() {
        assert!(all_settled(&parse("- [x] a\n- [!] b")));
        assert!(!all_settled(&parse("- [x] a\n- [~] b")));
        assert!(!all_settled(&parse("- [x] a\n- [ ] b")));
    }

    #[tokio::test]
    async fn an_empty_list_is_a_problem_not_finished() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("TODO.md");
        std::fs::write(&file, "# nothing yet\n").unwrap();
        assert_eq!(is_finished(file).await, Err(WorkListProblem::NoItems));
    }

    #[tokio::test]
    async fn a_failed_worktree_lookup_does_not_fall_back_to_the_main_workspace() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let main = tempfile::tempdir().unwrap();
        std::fs::write(main.path().join("TODO.md"), "- [x] main\n").unwrap();
        let session = ChatSession::create(
            &pool,
            &db::models::chat_session::CreateChatSession {
                title: None,
                workspace_path: Some(main.path().display().to_string()),
                project_id: None,
                worktree_mode: Some(ChatSessionWorktreeMode::Isolated),
                skip_default_members: None,
            },
            uuid::Uuid::new_v4(),
        )
        .await
        .unwrap();

        // No worktree yet: members work in the main workspace.
        assert_eq!(load(&pool, &session).await.unwrap().items[0].text, "main");

        sqlx::query("ALTER TABLE chat_session_worktrees RENAME TO gone")
            .execute(&pool)
            .await
            .unwrap();
        assert!(load(&pool, &session).await.is_err());
    }

    #[test]
    fn only_markdown_files_are_accepted() {
        assert_eq!(normalize_path("  ").unwrap(), None);
        assert_eq!(
            normalize_path(" '/a b/TODO.MD' ").unwrap().as_deref(),
            Some("/a b/TODO.MD")
        );
        assert!(normalize_path("/etc/passwd").is_err());
        assert!(normalize_path(".md").is_err());
    }

    #[test]
    fn says_why_a_file_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("TODO.md");
        assert_eq!(read(&file).unwrap_err(), WorkListProblem::NotFound);
        assert_eq!(read(dir.path()).unwrap_err(), WorkListProblem::Unreadable);
        std::fs::write(&file, vec![b'a'; MAX_BYTES as usize + 1]).unwrap();
        assert_eq!(read(&file).unwrap_err(), WorkListProblem::TooLarge);
        std::fs::write(&file, "- [ ] a").unwrap();
        assert_eq!(read(&file).unwrap().0, "- [ ] a");
    }
}
