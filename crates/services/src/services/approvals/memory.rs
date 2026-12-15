//! Remembered approvals.
//!
//! A person can let the same call through for the rest of a chat, or for a
//! workspace across restarts. OneBrain keeps those rules itself instead of
//! relying on each agent's own "always allow": it checks them on every
//! request, re-runs the risk check first, and answers the agent with a
//! one-time allow. So every agent behaves the same, revoking a rule works at
//! once, and every call that went through is in the activity log.
//!
//! What a rule matches is deliberately narrow. When OneBrain cannot tell
//! exactly what a call runs, it offers no remembered choice at all:
//! - a shell command matches only the exact same command line, from the
//!   same agent and runner, in the same working directory; never a prefix;
//! - the command must be the call's own command field, not a display hint
//!   such as a permission pattern;
//! - network access, extra sandbox permissions, and commands that look like
//!   they carry a credential are never remembered;
//! - a workspace-wide rule needs a command whose effect is pinned: a script
//!   run as `interpreter script` or `./script`, pinned by the SHA-256 of
//!   that script (not of what it imports), or one of a short list of
//!   programs in a known argument form (`safaridriver -p PORT`, `ls`, ...).
//!   Anything else, compound commands, inline code, and a working directory
//!   other than the workspace stay in the chat. When the call does not say
//!   its working directory, only an absolute script path is pinned. A call
//!   wrapped as `/bin/zsh -lc "..."` (Codex) is judged by what it wraps;
//! - a workspace-wide rule is re-checked against the current policy every
//!   time it would let a call through, so tightening the policy also
//!   retires rules stored under an older one;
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

pub const KIND_COMMAND: &str = "command";
pub const KIND_FILE: &str = "file";

/// Programs that run a script named on the command line.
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
    "php",
    "bun",
    "deno",
    "tsx",
    "ts-node",
];
const SECRET_HINTS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "api_key",
    "apikey",
    "api-key",
    "authorization",
    "bearer ",
    "private_key",
];
const MAX_SCRIPT_BYTES: u64 = 16 * 1024 * 1024;

/// What a remembered rule for one call would match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: &'static str,
    pub tool_name: String,
    pub match_key: String,
    /// The working directory the call names, when it names one.
    pub cwd: Option<String>,
    /// Whether "remember for this project" may be offered.
    pub project_allowed: bool,
    /// The script the command runs, and its content hash.
    pub script: Option<(String, String)>,
}

/// The rule a call could be remembered as, or `None` when it cannot be
/// remembered at all. `command` must be the call's own command field.
pub fn candidate(
    tool_name: &str,
    command: Option<&str>,
    input: &Value,
    root: Option<&Path>,
) -> Option<Candidate> {
    if widens_access(input) {
        return None;
    }
    let cwd = call_cwd(input);
    if let Some(command) = command.map(str::trim).filter(|c| !c.is_empty()) {
        let lower = command.to_ascii_lowercase();
        if SECRET_HINTS.iter().any(|hint| lower.contains(hint)) {
            return None;
        }
        let pinned = root
            .filter(|root| cwd.as_deref().is_none_or(|cwd| same_dir(cwd, root)))
            .and_then(|root| pin_command(command, root, cwd.is_some()));
        let (project_allowed, script) = match pinned {
            Some(Pin::Plain) => (true, None),
            Some(Pin::Script(path, hash)) => (true, Some((path, hash))),
            None => (false, None),
        };
        return Some(Candidate {
            kind: KIND_COMMAND,
            tool_name: tool_name.to_string(),
            match_key: command.to_string(),
            cwd,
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
            kind: KIND_FILE,
            tool_name: tool_name.to_string(),
            match_key: path.to_string(),
            cwd,
            project_allowed: false,
            script: None,
        })
}

/// Network access and extra sandbox permissions are granted wider than the
/// command they come with, so they are asked about every time.
fn widens_access(input: &Value) -> bool {
    let present = |value: Option<&Value>| value.is_some_and(|value| !value.is_null());
    [input, input.get("params").unwrap_or(&Value::Null)]
        .into_iter()
        .any(|level| {
            present(level.get("networkApprovalContext"))
                || present(level.get("network_approval_context"))
                || present(level.get("additionalPermissions"))
                || present(level.get("additional_permissions"))
        })
}

fn call_cwd(input: &Value) -> Option<String> {
    [input.get("cwd"), input.pointer("/params/cwd")]
        .into_iter()
        .flatten()
        .find_map(Value::as_str)
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .map(str::to_string)
}

fn same_dir(cwd: &str, root: &Path) -> bool {
    match (Path::new(cwd).canonicalize(), root.canonicalize()) {
        (Ok(cwd), Ok(root)) => cwd == root,
        _ => false,
    }
}

enum Pin {
    /// A single program that is not a launcher; nothing on disk to pin.
    Plain,
    /// Runs this script (path as written, SHA-256 of its content).
    Script(String, String),
}

/// Whether a command may be remembered for the whole workspace, and what
/// script to pin if it runs one. `None` means not workspace-wide.
/// `cwd_known`: the call says it runs in the workspace. Otherwise (an agent
/// shell may have changed directory) a relative script path could name
/// another file, so only an absolute one is pinned.
fn pin_command(command: &str, root: &Path, cwd_known: bool) -> Option<Pin> {
    if command.contains("$(")
        || command
            .chars()
            .any(|c| matches!(c, ';' | '&' | '|' | '`' | '>' | '<' | '\n' | '\r'))
    {
        return None;
    }
    let words = shlex::split(command)?;
    // Codex sends `/bin/zsh -lc "<command>"`: judge the command it wraps by
    // the same rules, one level only.
    if let Some(inner) = shell_wrapped(&words) {
        if shell_wrapped(&shlex::split(inner)?).is_some() {
            return None;
        }
        return pin_command(inner, root, cwd_known);
    }
    let program = words.first()?;
    let pinnable = |script: &str| cwd_known || Path::new(script).is_absolute();
    // `./run.sh`, `scripts/run.sh`: the program is itself the script.
    if program.contains('/') {
        if !pinnable(program) {
            return None;
        }
        let hash = script_hash(root, program)?;
        return Some(Pin::Script(program.clone(), hash));
    }
    let name = program.as_str();
    if is_interpreter(name) {
        // Only `interpreter script ...`: a flag before the script may load
        // other code (`-r`, `--require`, `-m`) or run inline code (`-e`).
        let script = words.get(1).filter(|word| !word.starts_with('-'))?;
        if !pinnable(script) {
            return None;
        }
        let hash = script_hash(root, script)?;
        return Some(Pin::Script(script.clone(), hash));
    }
    plain_allowed(&words, root, cwd_known).then_some(Pin::Plain)
}

/// The command inside `sh -c "..."` or `/bin/zsh -lc "..."` when that is the
/// whole call. Only the system shells, by bare name or in `/bin` or
/// `/usr/bin`: a shell anywhere else could be any program.
fn shell_wrapped(words: &[String]) -> Option<&str> {
    let [shell, flag, inner] = words else {
        return None;
    };
    let name = shell
        .strip_prefix("/bin/")
        .or_else(|| shell.strip_prefix("/usr/bin/"))
        .unwrap_or(shell);
    (matches!(name, "sh" | "bash" | "zsh") && matches!(flag.as_str(), "-c" | "-lc"))
        .then_some(inner.as_str())
}

/// Programs that may be remembered for a whole workspace without a script
/// to pin: they run no code from the command line or the project, and only
/// in the argument form listed. Everything else stays in the chat.
fn plain_allowed(words: &[String], root: &Path, cwd_known: bool) -> bool {
    let is_port = |port: &String| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit());
    match (words[0].as_str(), &words[1..]) {
        ("safaridriver", [flag, port]) => matches!(flag.as_str(), "-p" | "--port") && is_port(port),
        ("pwd" | "whoami" | "date", []) => true,
        ("ls", args) => args.iter().all(|arg| ls_arg_allowed(arg, root, cwd_known)),
        _ => false,
    }
}

/// `ls` stays project-wide only with short letter flags (`-la`) and paths
/// relative to the workspace that don't climb out of it or expand anything.
/// A path needs a call that says it runs in the workspace, and must resolve,
/// symlinks followed, to something inside it.
fn ls_arg_allowed(arg: &str, root: &Path, cwd_known: bool) -> bool {
    if let Some(flags) = arg.strip_prefix('-') {
        // Display flags only: no -R (walks the tree) or -L/-H (follows
        // symlinks, possibly out of the workspace).
        return !flags.is_empty() && flags.chars().all(|c| "aAlhtrSdFGp1".contains(c));
    }
    cwd_known
        && !arg.is_empty()
        && !arg.starts_with('/')
        && !arg.starts_with('~')
        && !arg.contains("..")
        && !arg.contains(['$', '`', '*', '?', '[', '{', '\\'])
        && resolve_inside(root, arg).is_some()
}

/// `python3.12`, `node22` and the like count as their interpreter.
fn is_interpreter(name: &str) -> bool {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    INTERPRETERS.contains(&name) || INTERPRETERS.contains(&base)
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
    runner: &str,
    session_id: Uuid,
    root: Option<&Path>,
    candidate: &Candidate,
) -> Option<ApprovalRule> {
    let workspace = workspace_key(root);
    let rules = ApprovalRule::find_matching(
        pool,
        &db::models::approval_rule::RuleKey {
            agent_id,
            runner,
            request_kind: candidate.kind,
            tool_name: &candidate.tool_name,
            match_key: &candidate.match_key,
            cwd: candidate.cwd.as_deref(),
        },
        session_id,
        workspace.as_deref(),
    )
    .await
    .ok()?;
    rules.into_iter().find(|rule| match rule.scope {
        // Re-checked against today's policy: the call must still qualify,
        // and must run the very script the rule pinned, unchanged.
        ApprovalRuleScope::Project => {
            candidate.project_allowed
                && match (&candidate.script, &rule.script_path, &rule.script_sha256) {
                    (None, None, None) => true,
                    (Some((path, hash)), Some(rule_path), Some(rule_hash)) => {
                        path == rule_path && hash == rule_hash
                    }
                    _ => false,
                }
        }
        ApprovalRuleScope::Session => match (&rule.script_sha256, root) {
            (None, _) => true,
            (Some(pinned), Some(root)) => rule
                .script_path
                .as_deref()
                .and_then(|script| script_hash(root, script))
                .is_some_and(|now| &now == pinned),
            (Some(_), None) => false,
        },
    })
}

fn is_native_always(option: &ExecutorApprovalOption) -> bool {
    option.kind.starts_with("allow") && option.kind.contains("always")
}

/// The agent's own options without its "always allow" ones, which the agent
/// would keep in its own cache where OneBrain cannot revoke them. Left as is
/// when "always allow" is the only way to allow.
pub fn without_native_always(options: &[ExecutorApprovalOption]) -> Vec<ExecutorApprovalOption> {
    if !options.iter().any(|option| option.kind == "allow_once") {
        return options.to_vec();
    }
    options
        .iter()
        .filter(|option| !is_native_always(option))
        .cloned()
        .collect()
}

/// The options to show: the agent's own without its "always" choices, plus
/// OneBrain's remembered ones right after its one-time allow.
pub fn offered_options(
    options: &[ExecutorApprovalOption],
    candidate: &Candidate,
) -> Vec<ExecutorApprovalOption> {
    let mut offered = without_native_always(options);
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
        request_kind: candidate.kind.to_string(),
        tool_name: candidate.tool_name.clone(),
        match_key: candidate.match_key.clone(),
        cwd: candidate.cwd.clone(),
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

    /// A call that says it runs in the workspace.
    fn for_command(command: &str, root: &Path) -> Candidate {
        candidate(
            "bash",
            Some(command),
            &json!({"cwd": root.to_string_lossy()}),
            Some(root),
        )
        .unwrap()
    }

    /// A call that does not say where it runs.
    fn without_cwd(command: &str, root: &Path) -> Candidate {
        candidate("bash", Some(command), &json!({}), Some(root)).unwrap()
    }

    #[test]
    fn a_plain_program_can_be_remembered_for_the_project() {
        let dir = project();
        let plain = for_command("safaridriver -p 48763", dir.path());
        assert!(plain.project_allowed);
        assert_eq!(plain.kind, KIND_COMMAND);
        assert!(plain.script.is_none());
        assert!(for_command("ls -la", dir.path()).project_allowed);
        assert!(for_command("ls -la scripts", dir.path()).project_allowed);
        // Plain programs do not depend on the working directory.
        assert!(without_cwd("safaridriver --port 4444", dir.path()).project_allowed);
        assert!(without_cwd("ls -la", dir.path()).project_allowed);
    }

    #[test]
    fn ls_with_a_path_needs_a_known_cwd_and_a_path_inside_the_workspace() {
        let dir = project();
        // Where a relative path points depends on the shell's directory.
        assert!(!without_cwd("ls scripts", dir.path()).project_allowed);
        // A path that does not exist (yet) is not known to be inside.
        assert!(!for_command("ls missing", dir.path()).project_allowed);
        // A symlink inside the workspace that leads out of it.
        let outside = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), dir.path().join("out")).unwrap();
            assert!(!for_command("ls out", dir.path()).project_allowed);
            assert!(!for_command("ls -la out", dir.path()).project_allowed);
        }
        for command in ["ls -R", "ls -laR", "ls -L scripts", "ls -H"] {
            assert!(
                !for_command(command, dir.path()).project_allowed,
                "{command} must not be project-wide"
            );
        }
        assert!(for_command("ls -lah1", dir.path()).project_allowed);
    }

    #[test]
    fn only_listed_programs_in_their_listed_form_are_project_wide() {
        let dir = project();
        for command in [
            "safaridriver -p abc",
            "safaridriver --enable",
            "safaridriver -p 48763 --diagnose",
            "some-tool --flag",
            "curl https://example.com",
            "ls ../..",
            "ls /etc",
            "ls ~",
            "ls --color=always",
            "ls src/*",
            "date -s 2020-01-01",
        ] {
            assert!(
                !for_command(command, dir.path()).project_allowed,
                "{command} must not be project-wide"
            );
        }
    }

    #[test]
    fn without_a_working_directory_only_an_absolute_script_is_pinned() {
        let dir = project();
        assert!(!without_cwd("node scripts/review.mjs", dir.path()).project_allowed);
        assert!(!without_cwd("./scripts/review.mjs", dir.path()).project_allowed);
        let absolute = dir.path().join("scripts/review.mjs");
        let c = without_cwd(&format!("node {}", absolute.display()), dir.path());
        assert!(c.project_allowed);
        assert!(c.script.is_some());
    }

    #[test]
    fn what_the_command_line_does_not_show_stays_in_the_chat() {
        let dir = project();
        for command in [
            "node scripts/review.mjs && rm -rf build",
            "git status; ls",
            "cat a | sh",
            "echo $(whoami)",
            "echo `id`",
            "ls > out.txt",
            "node -e 'process.exit(0)'",
            "node --require ./hook.js scripts/review.mjs",
            "python3 -m http.server",
            "osascript -e 'do shell script \"id\"'",
            "python3",
            "python3.12 -c 'print(1)'",
            "node scripts/missing.mjs",
            "node ../outside.mjs",
            "bash 'unbalanced",
            "env node scripts/review.mjs",
            "npx some-tool",
            "pnpm test",
            "make deploy",
            "git status",
            "sudo ls",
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
        assert!(for_command("node22 scripts/review.mjs", dir.path()).project_allowed);
    }

    #[test]
    fn a_shell_wrapper_is_judged_by_the_command_it_wraps() {
        let dir = project();
        let c = for_command(r#"/bin/zsh -lc "node scripts/review.mjs""#, dir.path());
        assert!(c.project_allowed);
        assert_eq!(c.script.unwrap().0, "scripts/review.mjs");
        // The rule still matches the whole command line as sent.
        assert_eq!(
            for_command("/bin/zsh -lc 'safaridriver -p 48763'", dir.path()).match_key,
            "/bin/zsh -lc 'safaridriver -p 48763'"
        );
        assert!(for_command("/bin/zsh -lc 'safaridriver -p 48763'", dir.path()).project_allowed);
        assert!(for_command("bash -c pwd", dir.path()).project_allowed);
        for command in [
            "/bin/zsh -lc 'curl https://example.com'",
            r#"/bin/zsh -lc "node -e 'x'""#,
            r#"/bin/zsh -lc "bash -c pwd""#,
            "/tmp/zsh -lc pwd",
            "/bin/zsh -x -c pwd",
            "/bin/zsh -lc pwd extra",
            r#"/bin/zsh -lc "pwd; rm -rf x""#,
        ] {
            assert!(
                !for_command(command, dir.path()).project_allowed,
                "{command} must not be project-wide"
            );
        }
    }

    #[test]
    fn another_working_directory_stays_in_the_chat() {
        let dir = project();
        let sub = dir.path().join("scripts");
        let elsewhere = candidate(
            "bash",
            Some("ls"),
            &json!({"params": {"cwd": sub.to_string_lossy()}}),
            Some(dir.path()),
        )
        .unwrap();
        assert!(!elsewhere.project_allowed);
        assert_eq!(elsewhere.cwd.as_deref(), Some(&*sub.to_string_lossy()));
        let at_root = candidate(
            "bash",
            Some("ls"),
            &json!({"cwd": dir.path().to_string_lossy()}),
            Some(dir.path()),
        )
        .unwrap();
        assert!(at_root.project_allowed);
    }

    #[test]
    fn network_extra_permissions_and_credentials_are_never_remembered() {
        let dir = project();
        let network = json!({"params": {"networkApprovalContext": {"host": "x.com"}}});
        assert!(candidate("bash", Some("curl x.com"), &network, Some(dir.path())).is_none());
        let extra = json!({"params": {"additionalPermissions": {}}});
        assert!(candidate("bash", Some("ls"), &extra, Some(dir.path())).is_none());
        let null_extra = json!({"params": {"additionalPermissions": null}});
        assert!(candidate("bash", Some("ls"), &null_extra, Some(dir.path())).is_some());
        assert!(
            candidate(
                "bash",
                Some("curl -H 'Authorization: Bearer abc' x"),
                &json!({}),
                None
            )
            .is_none()
        );
        assert!(candidate("bash", Some("export API_KEY=abc"), &json!({}), None).is_none());
    }

    #[tokio::test]
    async fn a_project_rule_from_an_older_policy_no_longer_lets_calls_through() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let agent_id = Uuid::new_v4();
        sqlx::query("INSERT INTO chat_agents (id, name, runner_type) VALUES (?1, 'c', 'CODEX')")
            .bind(agent_id)
            .execute(&pool)
            .await
            .unwrap();
        let dir = project();
        let root = dir.path();
        let session = Uuid::new_v4();
        // Stored as if an older, looser policy had allowed it.
        let mut loose = for_command("some-tool --flag", root);
        loose.project_allowed = true;
        let rule = new_rule(
            ApprovalRuleScope::Project,
            &loose,
            agent_id,
            "CODEX",
            session,
            Some(root),
        )
        .unwrap();
        ApprovalRule::remember(&pool, rule).await.unwrap();

        let today = for_command("some-tool --flag", root);
        assert!(!today.project_allowed);
        assert!(
            matching_rule(&pool, agent_id, "CODEX", session, Some(root), &today)
                .await
                .is_none()
        );

        // A pinned script: allowed while unchanged, not after an edit.
        let script = for_command("node scripts/review.mjs", root);
        let rule = new_rule(
            ApprovalRuleScope::Project,
            &script,
            agent_id,
            "CODEX",
            session,
            Some(root),
        )
        .unwrap();
        ApprovalRule::remember(&pool, rule).await.unwrap();
        assert!(
            matching_rule(&pool, agent_id, "CODEX", session, Some(root), &script)
                .await
                .is_some()
        );
        std::fs::write(root.join("scripts/review.mjs"), "console.log(2)").unwrap();
        let edited = for_command("node scripts/review.mjs", root);
        assert!(
            matching_rule(&pool, agent_id, "CODEX", session, Some(root), &edited)
                .await
                .is_none()
        );
    }

    #[test]
    fn a_file_tool_is_remembered_by_path_and_only_for_the_chat() {
        let c = candidate("edit", None, &json!({"file_path": "src/a.rs"}), None).unwrap();
        assert_eq!(c.kind, KIND_FILE);
        assert_eq!(c.match_key, "src/a.rs");
        assert!(!c.project_allowed);
        assert!(candidate("fetch", None, &json!({"url": "https://x"}), None).is_none());
    }

    fn options() -> [ExecutorApprovalOption; 4] {
        [
            ("allow", "allow_once"),
            ("always", "allow_always"),
            ("never", "reject_always"),
            ("deny", "reject_once"),
        ]
        .map(|(id, kind)| ExecutorApprovalOption {
            option_id: id.to_string(),
            kind: kind.to_string(),
            label: id.to_string(),
        })
    }

    #[test]
    fn remembered_options_replace_the_agents_always_choices() {
        let options = options();
        let dir = project();
        let ids = |c: &Candidate| -> Vec<String> {
            offered_options(&options, c)
                .into_iter()
                .map(|option| option.option_id)
                .collect()
        };
        assert_eq!(
            ids(&for_command("ls -la", dir.path())),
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
    fn native_always_is_dropped_unless_it_is_the_only_allow() {
        let ids: Vec<_> = without_native_always(&options())
            .into_iter()
            .map(|option| option.option_id)
            .collect();
        assert_eq!(ids, ["allow", "never", "deny"]);
        let only_always = [ExecutorApprovalOption {
            option_id: "always".to_string(),
            kind: "allow_always".to_string(),
            label: "always".to_string(),
        }];
        assert_eq!(without_native_always(&only_always).len(), 1);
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
        assert_eq!(rule.request_kind, KIND_COMMAND);
        assert!(rule.workspace_root.is_none());
    }
}
