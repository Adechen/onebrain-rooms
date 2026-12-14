//! A short per-turn note on members who are close to or over their usage
//! limits, so an agent handing out work can pick someone who can still run.
//! Switching a blocked member is still failover's job; this only informs.

use std::time::Duration;

use db::models::chat_session_agent::ChatSessionAgentState;
use uuid::Uuid;

use super::{SessionAgentSummary, failover::find_matching_quotas};
use crate::services::quota::{QuotaSource, QuotaWindow, RuntimeQuota};

/// Usage at or above this share of a window is worth mentioning.
pub(super) const NEAR_LIMIT_PERCENT: f64 = 70.0;

/// The quota snapshot is skipped rather than holding up the turn.
pub(super) const QUOTA_LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

fn window_label(minutes: i64) -> String {
    match minutes {
        300 => "5-hour".to_string(),
        10_080 => "weekly".to_string(),
        m if m > 0 && m % 1_440 == 0 => format!("{}-day", m / 1_440),
        m if m > 0 && m % 60 == 0 => format!("{}-hour", m / 60),
        m => format!("{m}-minute"),
    }
}

fn duration_label(seconds: i64) -> String {
    let minutes = ((seconds + 59) / 60).max(1);
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

fn resets_note(resets_at: Option<i64>, now_unix: i64) -> String {
    resets_at
        .filter(|&at| at > now_unix)
        .map(|at| format!(", resets in {}", duration_label(at - now_unix)))
        .unwrap_or_default()
}

/// The fullest window that has not reset yet.
fn fullest_window(quota: &RuntimeQuota, now_unix: i64) -> Option<&QuotaWindow> {
    [quota.primary.as_ref(), quota.secondary.as_ref()]
        .into_iter()
        .flatten()
        .filter(|window| window.resets_at.is_none_or(|at| at > now_unix))
        .filter(|window| window.used_percent.is_finite())
        .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
}

/// One line about a member's limits, or `None` when nothing is close.
fn describe(quotas: &[&RuntimeQuota], now_unix: i64) -> Option<String> {
    if let Some(until) = quotas
        .iter()
        .filter_map(|quota| quota.cooldown_until)
        .filter(|&until| until > now_unix)
        .max()
    {
        return Some(format!(
            "paused after hitting a rate limit, about {} left",
            duration_label(until - now_unix)
        ));
    }
    // A reached limit outranks a fuller window that still has room.
    let fullest = quotas
        .iter()
        .filter(|quota| quota.source != QuotaSource::ObservedCooldown)
        .filter_map(|quota| fullest_window(quota, now_unix).map(|window| (*quota, window)))
        .max_by(|(qa, a), (qb, b)| {
            qa.limit_reached
                .cmp(&qb.limit_reached)
                .then(a.used_percent.total_cmp(&b.used_percent))
        });
    let Some((quota, window)) = fullest else {
        // A rejection only counts while one of its windows is still open.
        return None;
    };
    let label = window_label(window.window_minutes);
    let resets = resets_note(window.resets_at, now_unix);
    if quota.limit_reached {
        return Some(format!("limit reached ({label} window){resets}"));
    }
    (window.used_percent >= NEAR_LIMIT_PERCENT).then(|| {
        format!(
            "{}% of the {label} window used{resets}",
            window.used_percent.round()
        )
    })
}

/// Quotas that describe this member. When the model has exact numbers of
/// its own, the runner-wide exact numbers belong to another group (for
/// Antigravity, the Gemini group) and are left out; runner-wide cooldowns
/// and learned limits still apply.
fn member_quotas<'a>(
    runner: &str,
    model: Option<&str>,
    quotas: &'a [RuntimeQuota],
) -> Vec<&'a RuntimeQuota> {
    let matches = find_matching_quotas(runner, model, quotas);
    let exact = |quota: &RuntimeQuota| {
        matches!(quota.source, QuotaSource::ExactLocal | QuotaSource::ExactApi)
    };
    let has_own_exact = matches
        .iter()
        .any(|quota| quota.model_name.is_some() && exact(quota));
    matches
        .into_iter()
        .filter(|quota| !(has_own_exact && quota.model_name.is_none() && exact(quota)))
        .collect()
}

/// The "Member Usage" section for an agent that can hand work to others, or
/// `None` when it works alone or every member has room.
pub(super) fn render_member_usage(
    members: &[SessionAgentSummary],
    self_agent_id: Uuid,
    quotas: &[RuntimeQuota],
    now_unix: i64,
) -> Option<String> {
    if !members.iter().any(|member| member.agent_id != self_agent_id) {
        return None;
    }
    let lines: Vec<String> = members
        .iter()
        .filter(|member| member.state != ChatSessionAgentState::Dead)
        .filter_map(|member| {
            let (runner, model) = member.usage_scope.as_ref()?;
            let matches = member_quotas(runner, model.as_deref(), quotas);
            let note = describe(&matches, now_unix)?;
            let you = if member.agent_id == self_agent_id {
                " (you)"
            } else {
                ""
            };
            Some(format!("- {}{you}: {note}", member.name))
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "Members close to or over their usage limits. Prefer handing new work to \
             others; OneBrain switches a blocked member's runner on its own when failover \
             is set up. Members not listed have no known limit problem, though some \
             runners report no usage at all.\n{}\n",
            lines.join("\n")
        )
    })
}

impl super::ChatRunner {
    /// The usage note for this turn. A slow quota read leaves it out.
    pub(super) async fn member_usage_note(
        &self,
        members: &[SessionAgentSummary],
        self_agent_id: Uuid,
    ) -> Option<String> {
        if !members.iter().any(|member| member.agent_id != self_agent_id) {
            return None;
        }
        let quotas = tokio::time::timeout(
            QUOTA_LOOKUP_TIMEOUT,
            crate::services::quota::all_quotas_with_db(&self.db.pool),
        )
        .await
        .ok()?;
        render_member_usage(members, self_agent_id, &quotas, chrono::Utc::now().timestamp())
    }
}

#[cfg(test)]
mod tests {
    use db::models::runtime_quota_state::scope_key;

    use super::*;
    use crate::services::quota::compute_severity;

    const NOW: i64 = 1_765_000_000;

    fn member(name: &str, agent_id: Uuid, runner: &str, model: Option<&str>) -> SessionAgentSummary {
        SessionAgentSummary {
            session_agent_id: Uuid::new_v4(),
            agent_id,
            name: name.to_string(),
            runner_type: runner.to_string(),
            state: ChatSessionAgentState::Idle,
            description: None,
            system_prompt: None,
            tools_enabled: serde_json::Value::Null,
            skills_used: Vec::new(),
            usage_scope: Some((runner.to_string(), model.map(str::to_string))),
        }
    }

    fn quota(
        runner: &str,
        model: Option<&str>,
        windows: &[(f64, i64, i64)],
        limit_reached: bool,
        cooldown_until: Option<i64>,
        source: QuotaSource,
    ) -> RuntimeQuota {
        let mut windows = windows.iter().map(|&(used, minutes, resets_in)| QuotaWindow {
            used_percent: used,
            window_minutes: minutes,
            resets_at: Some(NOW + resets_in),
        });
        let primary = windows.next();
        let secondary = windows.next();
        RuntimeQuota {
            scope_key: scope_key(runner, model),
            runner: runner.to_string(),
            model_name: model.map(str::to_string),
            source,
            plan: None,
            severity_percent: compute_severity(
                primary.as_ref(),
                secondary.as_ref(),
                limit_reached,
                cooldown_until,
                NOW,
            ),
            primary,
            secondary,
            limit_reached,
            learned_samples: 0,
            cooldown_until,
            last_hit_kind: None,
            observed_at: None,
        }
    }

    #[test]
    fn lists_only_members_near_their_limits() {
        let me = Uuid::new_v4();
        let members = vec![
            member("claude", me, "CLAUDE_CODE", None),
            member("codex", Uuid::new_v4(), "CODEX", None),
            member("agy", Uuid::new_v4(), "ANTIGRAVITY", Some("gemini-3-pro")),
            member("omp", Uuid::new_v4(), "OMP", None),
        ];
        let quotas = vec![
            quota(
                "CLAUDE_CODE",
                None,
                &[(20.0, 300, 3_600)],
                false,
                None,
                QuotaSource::ExactLocal,
            ),
            quota(
                "CODEX",
                None,
                &[(40.0, 300, 600), (85.4, 10_080, 6 * 3_600)],
                false,
                None,
                QuotaSource::ExactLocal,
            ),
            quota(
                "ANTIGRAVITY",
                Some("gemini-3-pro"),
                &[],
                false,
                Some(NOW + 25 * 60),
                QuotaSource::ObservedCooldown,
            ),
        ];

        let section = render_member_usage(&members, me, &quotas, NOW).unwrap();
        assert!(section.contains("- codex: 85% of the weekly window used, resets in 6h\n"));
        assert!(section.contains("- agy: paused after hitting a rate limit, about 25m left"));
        assert!(!section.contains("- claude"));
        assert!(!section.contains("- omp"));
    }

    #[test]
    fn a_reached_limit_names_the_window_and_marks_the_reader() {
        let me = Uuid::new_v4();
        let members = vec![
            member("claude", me, "CLAUDE_CODE", None),
            member("codex", Uuid::new_v4(), "CODEX", None),
        ];
        let quotas = vec![quota(
            "CLAUDE_CODE",
            None,
            &[(100.0, 300, 90 * 60)],
            true,
            None,
            QuotaSource::ExactLocal,
        )];
        let section = render_member_usage(&members, me, &quotas, NOW).unwrap();
        assert!(section.contains("- claude (you): limit reached (5-hour window), resets in 1h 30m"));
    }

    #[test]
    fn a_partner_model_is_judged_by_its_own_group() {
        let me = Uuid::new_v4();
        let members = vec![
            member("claude", me, "CLAUDE_CODE", None),
            member("agy-claude", Uuid::new_v4(), "ANTIGRAVITY", Some("claude-sonnet-4-6")),
            member("agy-gemini", Uuid::new_v4(), "ANTIGRAVITY", Some("gemini-4-neon")),
        ];
        let quotas = vec![
            // The runner-wide entry is the Gemini group.
            quota(
                "ANTIGRAVITY",
                None,
                &[(27.0, 300, 3_600), (87.0, 10_080, 22 * 3_600)],
                false,
                None,
                QuotaSource::ExactLocal,
            ),
            quota(
                "ANTIGRAVITY",
                Some("claude-sonnet-4-6"),
                &[(10.0, 300, 3_600), (10.0, 10_080, 22 * 3_600)],
                false,
                None,
                QuotaSource::ExactLocal,
            ),
        ];
        let section = render_member_usage(&members, me, &quotas, NOW).unwrap();
        assert!(!section.contains("- agy-claude"));
        assert!(section.contains("- agy-gemini: 87% of the weekly window used, resets in 22h"));

        // A runner-wide cooldown still covers the partner model.
        let mut cooled = quotas.clone();
        cooled.push(quota(
            "ANTIGRAVITY",
            None,
            &[],
            false,
            Some(NOW + 600),
            QuotaSource::ObservedCooldown,
        ));
        let section = render_member_usage(&members, me, &cooled, NOW).unwrap();
        assert!(section.contains("- agy-claude: paused after hitting a rate limit, about 10m left"));
    }

    #[test]
    fn a_reached_limit_wins_over_a_fuller_window() {
        let me = Uuid::new_v4();
        let members = vec![
            member("claude", me, "CLAUDE_CODE", None),
            member("codex", Uuid::new_v4(), "CODEX", Some("gpt-5")),
        ];
        let quotas = vec![
            quota(
                "CODEX",
                Some("gpt-5"),
                &[(98.0, 300, 600)],
                false,
                None,
                QuotaSource::Learned,
            ),
            quota(
                "CODEX",
                None,
                &[(96.0, 10_080, 3_600)],
                true,
                None,
                QuotaSource::Learned,
            ),
        ];
        let section = render_member_usage(&members, me, &quotas, NOW).unwrap();
        assert!(section.contains("- codex: limit reached (weekly window), resets in 1h"));
    }

    #[test]
    fn nothing_is_added_when_alone_or_everyone_has_room() {
        let me = Uuid::new_v4();
        let full = vec![quota(
            "CODEX",
            None,
            &[(95.0, 300, 600)],
            false,
            None,
            QuotaSource::ExactLocal,
        )];
        assert!(render_member_usage(&[member("codex", me, "CODEX", None)], me, &full, NOW).is_none());

        let members = vec![
            member("codex", me, "CODEX", None),
            member("claude", Uuid::new_v4(), "CLAUDE_CODE", None),
        ];
        let roomy = vec![quota(
            "CODEX",
            None,
            &[(50.0, 300, 600)],
            false,
            None,
            QuotaSource::ExactLocal,
        )];
        assert!(render_member_usage(&members, me, &roomy, NOW).is_none());

        // A window that already reset no longer counts.
        let reset = vec![quota(
            "CODEX",
            None,
            &[(99.0, 300, -60)],
            false,
            None,
            QuotaSource::ExactLocal,
        )];
        assert!(render_member_usage(&members, me, &reset, NOW).is_none());
    }
}
