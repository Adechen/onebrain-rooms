//! Remembered approvals.
//!
//! A person can let the same call through for the rest of a chat, or for a
//! workspace across restarts. OneBrain keeps those rules itself instead of
//! relying on each agent's own "always allow": it checks them on every
//! request, re-runs the risk check first, and answers the agent with a
//! one-time allow. So every agent behaves the same, revoking a rule works at
//! once, and every call that went through is in the activity log.
//!
//! What a rule matches is deliberately narrow:
//! - a shell command matches only the exact same command line, never a
//!   prefix, so `node a.mjs && rm -rf ~` does not ride on `node a.mjs`;
//! - a workspace-wide rule is not offered for a compound command (`;`, `&&`,
//!   `|`, `$(`, backticks, redirects) or for inline code (`node -e`);
//! - a command that runs a script pins the script's SHA-256, so an edited
//!   script, by a person or an agent, is asked about again;
//! - a file tool matches its path, and only for the rest of the chat;
//! - a dangerous call is never remembered and never let through by a rule.

use std::path::{Path, PathBuf};

use db::models::approval_rule::{ApprovalRule, ApprovalRuleScope, NewApprovalRule};
use executors::approvals::ExecutorApprovalOption;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use uuid::Uuid;

pub const REMEMBER_SESSION_OPTION_ID: &str = "onebrain:remember_session";
pub const REMEMBER_PROJECT_OPTION_ID: &str = "onebrain:remember_project";
pub const REMEMBER_SESSION_KIND: &str = "remember_session";
pub const REMEMBER_PROJECT_KIND: &str = "remember_project";

const INTERPRETERS: &[&str] = &[
    "node",
    "python",
    "python3",
    "bash",
    "sh",
    "zsh",
    "osascript",
    "ruby",
    "perl",
    "bun",
    "deno",
    "tsx",
    "ts-node",
];
const INLINE_CODE_FLAGS: &[&str] = &["-e", "-c", "-p", "--eval", "--print", "-"];
const MAX_SCRIPT_BYTES: u64 = 16 * 1024 * 1024;

/// What a remembered rule for one call would match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub tool_name: String,
    pub match_key: String,
    /// Whether "remember for this project" may be offered.
    pub project_allowed: bool,
    /// The script the command runs, and its content hash.
    pub script: Option<(String, String)>,
}

/// The rule a call could be remembered as, or `None` when it cannot be
/// remembered at all (no command and no file path to pin it to).
pub fn candidate(
    tool_name: &str,
    command: Option<&str>,
    input: &Value,
    root: Option<&Path>,
) -> Option<Candidate> {
    if let Some(command) = command.map(str::trim).filter(|c| !c.is_empty()) {
        let pinned = root.and_then(|root| pin_command(command, root));
        let (project_allowed, script) = match pinned {
            Some(Pin::Plain) => (true, None),
            Some(Pin::Script(path, hash)) => (true, Some((path, hash))),
            None => (false, None),
        };
        return Some(Candidate {
            tool_name: tool_name.to_string(),
            match_key: command.to_string(),
            project_allowed,
            script,
        });
    }
    ["file_path", "path", "notebook_path"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| Candidate {
            tool_name: tool_name.to_string(),
            match_key: path.to_string(),
            project_allowed: false,
            script: None,
        })
}

enum Pin {
    /// A single program with arguments; nothing on disk to pin.
    Plain,
    /// Runs this script (path as written, SHA-256 of its content).
    Script(String, String),
}

/// Whether a command may be remembered for the whole workspace, and what
/// script to pin if it runs one. `None` means not workspace-wide.
fn pin_command(command: &str, root: &Path) -> Option<Pin> {
    if command.contains("$(")
        || command
            .chars()
            .any(|c| matches!(c, ';' | '&' | '|' | '`' | '>' | '<' | '\n' | '\r'))
    {
        return None;
    }
    let words = shlex::split(command)?;
    let program = words.first()?;
    let name = Path::new(program).file_name()?.to_str()?;
    if INTERPRETERS.contains(&name) {
        let mut rest = words[1..].iter();
        let script = loop {
            let word = rest.next()?;
            if INLINE_CODE_FLAGS.contains(&word.as_str()) {
                return None;
            }
            if !word.starts_with('-') {
                break word;
            }
        };
        let hash = script_hash(root, script)?;
        return Some(Pin::Script(script.clone(), hash));
    }
    if program.contains('/') {
        let hash = script_hash(root, program)?;
        return Some(Pin::Script(program.clone(), hash));
    }
    Some(Pin::Plain)
}

/// SHA-256 of a script inside the workspace, or `None` when it is not a
/// regular file there.
fn script_hash(root: &Path, script: &str) -> Option<String> {
    let path = resolve_inside(root, script)?;
    let metadata = std::fs::metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_SCRIPT_BYTES {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}

fn resolve_inside(root: &Path, script: &str) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let path = root.join(script).canonicalize().ok()?;
    path.starts_with(&root).then_some(path)
}

/// The workspace key rules are stored under.
pub fn workspace_key(root: Option<&Path>) -> Option<String> {
    let root = root?;
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    Some(root.to_string_lossy().into_owned())
}

/// The first stored rule that still covers this call. A rule whose script
/// changed since it was remembered no longer counts.
pub async fn matching_rule(
    pool: &SqlitePool,
    agent_id: Uuid,
    session_id: Uuid,
    root: Option<&Path>,
    candidate: &Candidate,
) -> Option<ApprovalRule> {
    let workspace = workspace_key(root);
    let rules = ApprovalRule::find_matching(
        pool,
        agent_id,
        session_id,
        workspace.as_deref(),
        &candidate.tool_name,
        &candidate.match_key,
    )
    .await
    .ok()?;
    rules
        .into_iter()
        .find(|rule| match (&rule.script_sha256, root) {
            (None, _) => true,
            (Some(pinned), Some(root)) => rule
                .script_path
                .as_deref()
                .and_then(|script| script_hash(root, script))
                .is_some_and(|now| &now == pinned),
            (Some(_), None) => false,
        })
}

/// The options to show: the agent's own, with its "always" choices replaced
/// by OneBrain's remembered ones, which come right after its one-time allow.
pub fn offered_options(
    options: &[ExecutorApprovalOption],
    candidate: &Candidate,
) -> Vec<ExecutorApprovalOption> {
    let mut offered: Vec<_> = options
        .iter()
        .filter(|option| !(option.kind.starts_with("allow") && option.kind.contains("always")))
        .cloned()
        .collect();
    let at = offered
        .iter()
        .position(|option| option.kind == "allow_once")
        .map_or(offered.len(), |index| index + 1);
    let mut remember = vec![ExecutorApprovalOption {
        option_id: REMEMBER_SESSION_OPTION_ID.to_string(),
        kind: REMEMBER_SESSION_KIND.to_string(),
        label: "Allow in this chat".to_string(),
    }];
    if candidate.project_allowed {
        remember.push(ExecutorApprovalOption {
            option_id: REMEMBER_PROJECT_OPTION_ID.to_string(),
            kind: REMEMBER_PROJECT_KIND.to_string(),
            label: "Always allow in this project".to_string(),
        });
    }
    offered.splice(at..at, remember);
    offered
}

/// The scope a selected option asks to remember, if any.
pub fn remembered_scope(option_id: &str) -> Option<ApprovalRuleScope> {
    match option_id {
        REMEMBER_SESSION_OPTION_ID => Some(ApprovalRuleScope::Session),
        REMEMBER_PROJECT_OPTION_ID => Some(ApprovalRuleScope::Project),
        _ => None,
    }
}

pub fn new_rule(
    scope: ApprovalRuleScope,
    candidate: &Candidate,
    agent_id: Uuid,
    runner: &str,
    session_id: Uuid,
    root: Option<&Path>,
) -> Option<NewApprovalRule> {
    let (session_id, workspace_root) = match scope {
        ApprovalRuleScope::Session => (Some(session_id), None),
        ApprovalRuleScope::Project => {
            if !candidate.project_allowed {
                return None;
            }
            (None, Some(workspace_key(root)?))
        }
    };
    let (script_path, script_sha256) = candidate.script.clone().unzip();
    Some(NewApprovalRule {
        scope,
        session_id,
        workspace_root,
        agent_id,
        runner: runner.to_string(),
        tool_name: candidate.tool_name.clone(),
        match_key: candidate.match_key.clone(),
        script_path,
        script_sha256,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("scripts")).unwrap();
        std::fs::write(dir.path().join("scripts/review.mjs"), "console.log(1)").unwrap();
        dir
    }

    fn for_command(command: &str, root: &Path) -> Candidate {
        candidate("bash", Some(command), &json!({}), Some(root)).unwrap()
    }

    #[test]
    fn a_plain_command_can_be_remembered_for_the_project() {
        let dir = project();
        let plain = for_command("pnpm test", dir.path());
        assert!(plain.project_allowed);
        assert_eq!(plain.match_key, "pnpm test");
        assert!(plain.script.is_none());
        assert!(for_command("safaridriver -p 48763", dir.path()).project_allowed);
    }

    #[test]
    fn compound_commands_and_inline_code_stay_in_the_chat() {
        let dir = project();
        for command in [
            "node scripts/review.mjs && rm -rf build",
            "git status; ls",
            "cat a | sh",
            "echo $(whoami)",
            "echo `id`",
            "ls > out.txt",
            "node -e 'process.exit(0)'",
            "osascript -e 'do shell script \"id\"'",
            "python3",
            "node scripts/missing.mjs",
            "node ../outside.mjs",
            "bash 'unbalanced",
        ] {
            let c = for_command(command, dir.path());
            assert!(!c.project_allowed, "{command} must not be project-wide");
        }
    }

    #[test]
    fn a_script_is_pinned_by_its_content() {
        let dir = project();
        let c = for_command("node scripts/review.mjs --fast", dir.path());
        assert!(c.project_allowed);
        let (path, hash) = c.script.clone().unwrap();
        assert_eq!(path, "scripts/review.mjs");
        assert_eq!(hash.len(), 64);
        assert_eq!(
            for_command("./scripts/review.mjs", dir.path())
                .script
                .unwrap()
                .0,
            "./scripts/review.mjs"
        );
    }

    #[test]
    fn a_file_tool_is_remembered_by_path_and_only_for_the_chat() {
        let c = candidate("edit", None, &json!({"file_path": "src/a.rs"}), None).unwrap();
        assert_eq!(c.match_key, "src/a.rs");
        assert!(!c.project_allowed);
        assert!(candidate("fetch", None, &json!({"url": "https://x"}), None).is_none());
    }

    #[test]
    fn remembered_options_replace_the_agents_always_choices() {
        let options = [
            ("allow", "allow_once"),
            ("always", "allow_always"),
            ("never", "reject_always"),
            ("deny", "reject_once"),
        ]
        .map(|(id, kind)| ExecutorApprovalOption {
            option_id: id.to_string(),
            kind: kind.to_string(),
            label: id.to_string(),
        });
        let dir = project();
        let ids = |c: &Candidate| -> Vec<String> {
            offered_options(&options, c)
                .into_iter()
                .map(|option| option.option_id)
                .collect()
        };
        assert_eq!(
            ids(&for_command("pnpm test", dir.path())),
            [
                "allow",
                REMEMBER_SESSION_OPTION_ID,
                REMEMBER_PROJECT_OPTION_ID,
                "never",
                "deny"
            ]
        );
        assert_eq!(
            ids(&for_command("git status; ls", dir.path())),
            ["allow", REMEMBER_SESSION_OPTION_ID, "never", "deny"]
        );
    }

    #[test]
    fn a_project_rule_needs_a_project_wide_candidate() {
        let dir = project();
        let chat_only = for_command("git status; ls", dir.path());
        let session = Uuid::new_v4();
        let agent = Uuid::new_v4();
        assert!(
            new_rule(
                ApprovalRuleScope::Project,
                &chat_only,
                agent,
                "CODEX",
                session,
                Some(dir.path())
            )
            .is_none()
        );
        let rule = new_rule(
            ApprovalRuleScope::Session,
            &chat_only,
            agent,
            "CODEX",
            session,
            None,
        )
        .unwrap();
        assert_eq!(rule.session_id, Some(session));
        assert!(rule.workspace_root.is_none());
    }
}
