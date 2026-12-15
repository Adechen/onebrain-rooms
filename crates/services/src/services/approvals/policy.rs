//! Enforced project-level deny rules evaluated before remembered approvals or
//! interactive prompts.

use std::path::Path;

use db::models::project_deny_rule::{ProjectDenyRule, ProjectDenyRuleMatchKind};
use regex::RegexBuilder;
use serde_json::Value;
use sqlx::SqlitePool;
use uuid::Uuid;

const MAX_SHELL_DEPTH: usize = 3;
const MAX_REGEX_SIZE_BYTES: usize = 1 << 20;
const SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash", "ksh"];

/// Validate a rule pattern before persisting it.
pub fn validate_pattern(match_kind: ProjectDenyRuleMatchKind, pattern: &str) -> Result<(), String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err("Pattern cannot be empty".to_string());
    }
    if match_kind == ProjectDenyRuleMatchKind::CommandRegex {
        compile_regex(trimmed).map_err(|err| format!("Invalid regex pattern: {err}"))?;
    }
    Ok(())
}

fn compile_regex(pattern: &str) -> Result<regex::Regex, regex::Error> {
    RegexBuilder::new(pattern)
        .size_limit(MAX_REGEX_SIZE_BYTES)
        .build()
}

/// Format the refusal reason sent back to the agent when a rule blocks a call.
pub fn format_block_reason(rule: &ProjectDenyRule) -> String {
    let reason = rule.reason.trim();
    if reason.is_empty() {
        format!(
            "Blocked by project rule \"{}\": matches forbidden pattern `{}`.",
            rule.name.trim(),
            rule.pattern.trim()
        )
    } else {
        format!("Blocked by project rule \"{}\": {reason}", rule.name.trim())
    }
}

/// The enforced rules as a prompt section, so agents whose tool calls never
/// reach OneBrain for approval still know what is forbidden.
pub fn prompt_section(rules: &[ProjectDenyRule]) -> Option<String> {
    let lines: Vec<String> = rules
        .iter()
        .filter(|rule| rule.enabled)
        .map(|rule| {
            let target = match rule.match_kind {
                ProjectDenyRuleMatchKind::ToolName => "tool",
                ProjectDenyRuleMatchKind::CommandContains => "command containing",
                ProjectDenyRuleMatchKind::CommandRegex => "command matching",
            };
            format!(
                "- {}: never use a {target} `{}`. {}",
                rule.name.trim(),
                rule.pattern.trim(),
                rule.reason.trim()
            )
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "Enforced project rules (calls that match are refused):\n{}",
            lines.join("\n")
        )
    })
}

/// Combine the team protocol with the enforced rules section.
pub fn with_rules_section(
    team_protocol: Option<String>,
    rules: &[ProjectDenyRule],
) -> Option<String> {
    let Some(section) = prompt_section(rules) else {
        return team_protocol;
    };
    Some(match team_protocol {
        Some(protocol) if !protocol.trim().is_empty() => {
            format!("{}\n\n{section}", protocol.trim_end())
        }
        _ => section,
    })
}

/// Load enabled deny rules for a run scope, preferring explicit `project_id`
/// and falling back to projects owning `workspace_root`.
pub async fn load_rules_for_scope(
    pool: &SqlitePool,
    project_id: Option<Uuid>,
    workspace_root: Option<&Path>,
) -> Vec<ProjectDenyRule> {
    if let Some(project_id) = project_id {
        return ProjectDenyRule::list_enabled_by_project(pool, project_id)
            .await
            .unwrap_or_default();
    }
    if let Some(root) = workspace_root {
        return ProjectDenyRule::list_enabled_for_workspace_path(pool, &root.to_string_lossy())
            .await
            .unwrap_or_default();
    }
    Vec::new()
}

/// Return the first enabled rule that matches `(tool_name, normalized_input)`.
pub fn find_matching_rule<'a>(
    rules: &'a [ProjectDenyRule],
    tool_name: &str,
    normalized_input: &Value,
) -> Option<&'a ProjectDenyRule> {
    let extracted = extract_commands(normalized_input);
    rules
        .iter()
        .filter(|rule| rule.enabled)
        .find(|rule| rule_matches(rule, tool_name, &extracted))
}

struct ExtractedCommands {
    /// Raw and recursively unwrapped shell strings (e.g. inside `bash -c "..."`).
    raw_commands: Vec<String>,
    /// Tokenized simple commands split across unquoted `;`, `&&`, `||`, `|`, `&`, `\n`.
    segments: Vec<Vec<String>>,
}

fn extract_commands(input: &Value) -> ExtractedCommands {
    let mut out = ExtractedCommands {
        raw_commands: Vec::new(),
        segments: Vec::new(),
    };
    if let Some(command) = command_text(input) {
        collect_shell_commands(&command, 0, &mut out);
    }
    out
}

fn command_text(input: &Value) -> Option<String> {
    let candidate = input.get("command").or_else(|| input.get("cmd"))?;
    match candidate {
        Value::String(command) => {
            let trimmed = command.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Array(parts) => {
            let words: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
            if words.is_empty() {
                None
            } else {
                Some(shlex::try_join(words.iter().copied()).unwrap_or_else(|_| words.join(" ")))
            }
        }
        _ => None,
    }
}

fn collect_shell_commands(line: &str, depth: usize, out: &mut ExtractedCommands) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    out.raw_commands.push(trimmed.to_string());
    for segment_text in split_shell_segments(trimmed) {
        let words = tokenize_segment(&segment_text);
        if words.is_empty() {
            continue;
        }
        if depth < MAX_SHELL_DEPTH
            && let Some(nested) = unwrap_nested_shell(&words)
        {
            collect_shell_commands(nested, depth + 1, out);
        }
        out.segments.push(words);
    }
}

fn unwrap_nested_shell(words: &[String]) -> Option<&str> {
    let mut idx = 0;
    while idx < words.len() {
        let token = words[idx].as_str();
        if token == "env" || token == "sudo" || token == "command" || token == "nohup" {
            idx += 1;
            continue;
        }
        if token.contains('=') && !token.starts_with('-') {
            idx += 1;
            continue;
        }
        break;
    }
    let program = words.get(idx)?;
    let basename = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program.as_str());
    if !SHELLS.contains(&basename) {
        return None;
    }
    let mut i = idx + 1;
    while i < words.len() {
        let arg = words[i].as_str();
        if arg == "-c" || arg == "-lc" || arg == "-cl" || arg == "-ec" || arg == "-ce" {
            return words.get(i + 1).map(String::as_str);
        }
        if arg.starts_with('-') && arg.contains('c') && !arg.starts_with("--") {
            return words.get(i + 1).map(String::as_str);
        }
        i += 1;
    }
    None
}

fn split_shell_segments(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();

    let flush = |buf: &mut String, out: &mut Vec<String>| {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
        buf.clear();
    };

    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => {
                quote = None;
                current.push(c);
            }
            // Only double quotes escape; a backslash inside single quotes is literal.
            (Some('"'), '\\') => {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            (Some(_), _) => current.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                current.push(c);
            }
            (None, '\\') => {
                current.push(c);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            (None, ';' | '\n') => flush(&mut current, &mut out),
            (None, '&') => {
                if chars.peek() == Some(&'&') {
                    chars.next();
                    flush(&mut current, &mut out);
                } else if current.ends_with('>') {
                    current.push('&');
                } else {
                    flush(&mut current, &mut out);
                }
            }
            (None, '|') => {
                if chars.peek() == Some(&'|') {
                    chars.next();
                }
                flush(&mut current, &mut out);
            }
            (None, _) => current.push(c),
        }
    }
    flush(&mut current, &mut out);
    out
}

fn tokenize_segment(segment: &str) -> Vec<String> {
    shlex::split(segment)
        .unwrap_or_else(|| segment.split_whitespace().map(str::to_string).collect())
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn rule_matches(rule: &ProjectDenyRule, tool_name: &str, commands: &ExtractedCommands) -> bool {
    let pattern = rule.pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    match rule.match_kind {
        ProjectDenyRuleMatchKind::ToolName => tool_name.trim().eq_ignore_ascii_case(pattern),
        ProjectDenyRuleMatchKind::CommandRegex => {
            let Ok(re) = compile_regex(pattern) else {
                return false;
            };
            commands.raw_commands.iter().any(|cmd| re.is_match(cmd))
        }
        ProjectDenyRuleMatchKind::CommandContains => {
            let normalized_pattern = collapse_whitespace(pattern);
            if commands
                .raw_commands
                .iter()
                .any(|cmd| collapse_whitespace(cmd).contains(&normalized_pattern))
            {
                return true;
            }
            let pattern_tokens: Vec<&str> = normalized_pattern.split_whitespace().collect();
            if pattern_tokens.len() < 2 {
                return false;
            }
            commands
                .segments
                .iter()
                .any(|words| tokens_match_in_order(words, &pattern_tokens))
        }
    }
}

/// Checks whether every pattern token appears in order inside a single shell
/// segment (e.g. `git -C /repo push -u origin main` matches `git push origin`),
/// while preventing cross-segment false positives (`git status && echo origin`).
fn tokens_match_in_order(words: &[String], pattern_tokens: &[&str]) -> bool {
    let mut pat_idx = 0;
    for word in words {
        let target = pattern_tokens[pat_idx];
        let matched = word == target
            || (pat_idx == 0
                && Path::new(word)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|base| base == target))
            || (target.starts_with("--") && word.starts_with(&format!("{target}=")));
        if matched {
            pat_idx += 1;
            if pat_idx == pattern_tokens.len() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn rule(
        name: &str,
        pattern: &str,
        match_kind: ProjectDenyRuleMatchKind,
        reason: &str,
    ) -> ProjectDenyRule {
        ProjectDenyRule {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            name: name.to_string(),
            pattern: pattern.to_string(),
            match_kind,
            reason: reason.to_string(),
            enabled: true,
            hit_count: 0,
            last_hit_at: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn command_contains_blocks_direct_and_flag_interleaved_and_nested_shell_commands() {
        let rules = vec![
            rule(
                "No origin push",
                "git push origin",
                ProjectDenyRuleMatchKind::CommandContains,
                "Never push directly to origin.",
            ),
            rule(
                "No force push",
                "git push --force",
                ProjectDenyRuleMatchKind::CommandContains,
                "Force pushing is prohibited.",
            ),
            rule(
                "No force branch delete",
                "git branch -D",
                ProjectDenyRuleMatchKind::CommandContains,
                "Do not force-delete branches.",
            ),
        ];

        // Direct match
        let hit = find_matching_rule(
            &rules,
            "bash",
            &json!({ "command": "git push origin main" }),
        )
        .expect("direct push to origin should match");
        assert_eq!(hit.name, "No origin push");
        assert!(format_block_reason(hit).contains("Never push directly to origin."));

        // Interleaved flags in same segment
        let hit = find_matching_rule(
            &rules,
            "bash",
            &json!({ "command": "git -C /tmp/repo push -u origin main" }),
        )
        .expect("git -C push origin should match");
        assert_eq!(hit.name, "No origin push");

        // Nested bash -c
        let hit = find_matching_rule(
            &rules,
            "bash",
            &json!({ "command": "bash -lc 'git status && git push --force fork feat'" }),
        )
        .expect("nested force push should match");
        assert_eq!(hit.name, "No force push");

        // Branch delete
        let hit = find_matching_rule(
            &rules,
            "bash",
            &json!({ "command": ["git", "branch", "-D", "old-branch"] }),
        )
        .expect("argv array branch delete should match");
        assert_eq!(hit.name, "No force branch delete");

        // Non-matching commands pass
        assert!(
            find_matching_rule(&rules, "bash", &json!({ "command": "git push fork feat" }))
                .is_none()
        );
        assert!(
            find_matching_rule(
                &rules,
                "bash",
                &json!({ "command": "git status && echo origin" })
            )
            .is_none()
        );
        assert!(
            find_matching_rule(&rules, "bash", &json!({ "command": "git branch -d feat" }))
                .is_none()
        );
    }

    #[test]
    fn regex_and_tool_name_rules_match_and_validate() {
        assert!(validate_pattern(ProjectDenyRuleMatchKind::CommandRegex, "[").is_err());
        assert!(
            validate_pattern(
                ProjectDenyRuleMatchKind::CommandRegex,
                r"git\s+push\s+(-f|--force)"
            )
            .is_ok()
        );

        let rules = vec![
            rule(
                "No force push regex",
                r"git\s+push\b.*(\s-f\b|--force\b)",
                ProjectDenyRuleMatchKind::CommandRegex,
                "Force push blocked by regex.",
            ),
            rule(
                "No GitHub merge tool",
                "mcp__github__merge_pr",
                ProjectDenyRuleMatchKind::ToolName,
                "Only humans may merge PRs.",
            ),
        ];

        assert_eq!(
            find_matching_rule(
                &rules,
                "bash",
                &json!({ "command": "git push fork main -f" })
            )
            .map(|r| r.name.as_str()),
            Some("No force push regex")
        );
        assert_eq!(
            find_matching_rule(&rules, "MCP__GITHUB__MERGE_PR", &json!({}))
                .map(|r| r.name.as_str()),
            Some("No GitHub merge tool")
        );
        assert!(find_matching_rule(&rules, "mcp__github__get_pr", &json!({})).is_none());
    }

    #[test]
    fn enabled_rules_are_appended_to_the_team_protocol() {
        let mut off = rule(
            "Off",
            "npm publish",
            ProjectDenyRuleMatchKind::CommandContains,
            "Off.",
        );
        off.enabled = false;
        let rules = vec![
            rule(
                "No origin push",
                "git push origin",
                ProjectDenyRuleMatchKind::CommandContains,
                "Push to the fork.",
            ),
            off,
        ];
        let combined = with_rules_section(Some("Be kind.".to_string()), &rules).unwrap();
        assert!(combined.starts_with("Be kind.\n\nEnforced project rules"));
        assert!(combined.contains(
            "- No origin push: never use a command containing `git push origin`. Push to the fork."
        ));
        assert!(!combined.contains("npm publish"));

        assert!(
            with_rules_section(None, &rules)
                .unwrap()
                .starts_with("Enforced project rules")
        );
        assert_eq!(
            with_rules_section(Some("Be kind.".to_string()), &[]).as_deref(),
            Some("Be kind.")
        );
        assert_eq!(with_rules_section(None, &[]), None);
    }

    #[test]
    fn a_backslash_inside_single_quotes_does_not_hide_the_next_command() {
        let rules = vec![rule(
            "No origin push",
            "git push origin",
            ProjectDenyRuleMatchKind::CommandContains,
            "Never push.",
        )];
        let hit = find_matching_rule(
            &rules,
            "bash",
            &json!({ "command": r"echo '\' && git -C /repo push origin main" }),
        );
        assert_eq!(hit.map(|r| r.name.as_str()), Some("No origin push"));
    }

    #[test]
    fn disabled_rules_are_ignored() {
        let mut r = rule(
            "No origin push",
            "git push origin",
            ProjectDenyRuleMatchKind::CommandContains,
            "Never push.",
        );
        r.enabled = false;
        assert!(
            find_matching_rule(&[r], "bash", &json!({ "command": "git push origin main" }))
                .is_none()
        );
    }
}
