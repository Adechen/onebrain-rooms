//! Team handoffs: what a member with no CLI session of its own needs to start:
//! one that is new to the chat, or whose context was reset.
//!
//! Built from data the session already stores (user requests, each member's
//! latest conclusion and changed files, shared records), so it costs no extra
//! model call. It replaces reading the whole history file on a first run; the
//! file stays available when the handoffs are not enough.

use super::*;

const HANDOFF_USER_REQUESTS: usize = 2;
const HANDOFF_REQUEST_CHARS: usize = 1_500;
const HANDOFF_CONCLUSION_CHARS: usize = 800;
/// The reader's own work gets its own, larger share.
const HANDOFF_OWN_CONCLUSION_CHARS: usize = 1_500;
const HANDOFF_MAX_FILES: usize = 20;
const HANDOFF_RECORDS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MemberHandoff {
    pub(super) name: String,
    pub(super) conclusion: Option<String>,
    pub(super) files: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct HandoffBrief {
    /// Latest user requests, oldest first, verbatim up to a length limit.
    pub(super) requests: Vec<String>,
    /// The reader's own latest work, for a member that lost its CLI session.
    pub(super) own: Option<MemberHandoff>,
    pub(super) members: Vec<MemberHandoff>,
    /// Latest shared records as `owner: content`, oldest first.
    pub(super) records: Vec<String>,
}

fn clip(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_string();
    }
    text.chars().take(limit).collect::<String>() + " [shortened; full text in the history file]"
}

/// `artifact` content is a JSON array of paths; keep plain text as one entry.
fn artifact_paths(content: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(content)
        .unwrap_or_else(|_| vec![content.trim().to_string()])
        .into_iter()
        .filter(|path| !path.trim().is_empty())
        .collect()
}

impl MemberHandoff {
    /// What one run of this member reported.
    fn from_run(
        name: &str,
        items: &[&ChatWorkItem],
        run_id: Uuid,
        conclusion_chars: usize,
    ) -> Self {
        let mut handoff = Self {
            name: name.to_string(),
            conclusion: None,
            files: Vec::new(),
        };
        for item in items.iter().filter(|item| item.run_id == run_id) {
            match item.item_type {
                ChatWorkItemType::Conclusion => {
                    handoff.conclusion = Some(clip(&item.content, conclusion_chars));
                }
                ChatWorkItemType::Artifact => handoff.files.extend(artifact_paths(&item.content)),
            }
        }
        handoff.files.sort();
        handoff.files.dedup();
        handoff.files.truncate(HANDOFF_MAX_FILES);
        handoff
    }

    fn render(&self, out: &mut String) {
        out.push_str(
            self.conclusion
                .as_deref()
                .unwrap_or("(no conclusion reported)"),
        );
        if !self.files.is_empty() {
            out.push_str("\n  files: ");
            out.push_str(&self.files.join(", "));
        }
        out.push('\n');
    }
}

fn latest_run(items: &[&ChatWorkItem], wanted: impl Fn(&ChatWorkItem) -> bool) -> Option<Uuid> {
    items
        .iter()
        .filter(|item| wanted(item))
        .max_by_key(|item| item.created_at)
        .map(|item| item.run_id)
}

impl HandoffBrief {
    pub(super) fn is_empty(&self) -> bool {
        self.requests.is_empty()
            && self.own.is_none()
            && self.members.is_empty()
            && self.records.is_empty()
    }

    pub(super) fn render(&self) -> String {
        let mut out = String::new();
        if !self.requests.is_empty() {
            out.push_str("### Requests from the user\n");
            for request in &self.requests {
                out.push_str("- ");
                out.push_str(&request.replace('\n', "\n  "));
                out.push('\n');
            }
        }
        if let Some(own) = &self.own {
            out.push_str("### Your own latest work in this chat\n- ");
            own.render(&mut out);
        }
        if !self.members.is_empty() {
            out.push_str("### Latest work by other members\n");
            for member in &self.members {
                out.push_str("- ");
                out.push_str(&member.name);
                out.push_str(": ");
                member.render(&mut out);
            }
        }
        if !self.records.is_empty() {
            out.push_str("### Shared records\n");
            for record in &self.records {
                out.push_str("- ");
                out.push_str(record);
                out.push('\n');
            }
        }
        out
    }

    /// Assemble a brief from session data. `members` maps session member ids
    /// to display names; `reader` is the member being prompted.
    pub(super) fn from_session(
        messages: &[ChatMessage],
        source_message_id: Uuid,
        work_items: &[ChatWorkItem],
        records: &[(String, String)],
        members: &[(Uuid, String)],
        reader: Uuid,
    ) -> Self {
        let mut requests = messages
            .iter()
            .rev()
            .filter(|message| {
                message.sender_type == ChatSenderType::User && message.id != source_message_id
            })
            .take(HANDOFF_USER_REQUESTS)
            .map(|message| clip(&message.content, HANDOFF_REQUEST_CHARS))
            .collect::<Vec<_>>();
        requests.reverse();

        let mut own = None;
        let mut member_handoffs = Vec::new();
        for (member_id, name) in members {
            let items = work_items
                .iter()
                .filter(|item| item.session_agent_id == *member_id)
                .collect::<Vec<_>>();
            if *member_id == reader {
                // A short last reply may report nothing: go back to the last
                // run that said where the work stands.
                own = latest_run(&items, |item| {
                    matches!(item.item_type, ChatWorkItemType::Conclusion)
                        && !item.content.trim().is_empty()
                })
                .or_else(|| latest_run(&items, |_| true))
                .map(|run| {
                    MemberHandoff::from_run(name, &items, run, HANDOFF_OWN_CONCLUSION_CHARS)
                });
            } else if let Some(run) = latest_run(&items, |_| true) {
                member_handoffs.push(MemberHandoff::from_run(
                    name,
                    &items,
                    run,
                    HANDOFF_CONCLUSION_CHARS,
                ));
            }
        }

        let skip = records.len().saturating_sub(HANDOFF_RECORDS);
        let records = records[skip..]
            .iter()
            .map(|(owner, content)| format!("{owner}: {}", clip(content, HANDOFF_CONCLUSION_CHARS)))
            .collect();

        Self {
            requests,
            own,
            members: member_handoffs,
            records,
        }
    }
}

impl ChatRunner {
    /// Shared records written by members through the `record` protocol item.
    async fn read_shared_records(
        session_id: Uuid,
        blind: Option<&super::blind_review::BlindReviewScope>,
    ) -> Vec<(String, String)> {
        let path = Self::session_shared_blackboard_path(session_id);
        let Ok(text) = fs::read_to_string(&path).await else {
            return Vec::new();
        };
        text.lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|entry| entry.get("message_type").and_then(|v| v.as_str()) == Some("record"))
            .filter(|entry| !blind.is_some_and(|blind| blind.hides_record(entry)))
            .filter_map(|entry| {
                Some((
                    entry.get("owner")?.as_str()?.to_string(),
                    entry.get("content")?.as_str()?.to_string(),
                ))
            })
            .collect()
    }

    pub(super) async fn build_handoff_brief(
        &self,
        messages: &[ChatMessage],
        source_message: &ChatMessage,
        members: &[(Uuid, String)],
        reader: Uuid,
        blind: Option<&super::blind_review::BlindReviewScope>,
    ) -> Option<String> {
        let mut work_items =
            ChatWorkItem::find_by_session_id(&self.db.pool, source_message.session_id, None)
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(error = %err, "handoff brief: failed to load work items");
                    Vec::new()
                });
        if let Some(blind) = blind {
            work_items.retain(|item| !blind.hides_work_item(item));
        }
        let records = Self::read_shared_records(source_message.session_id, blind).await;
        let brief = HandoffBrief::from_session(
            messages,
            source_message.id,
            &work_items,
            &records,
            members,
            reader,
        );
        (!brief.is_empty()).then(|| brief.render())
    }
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use serde_json::json;

    use super::*;

    fn message(sender_type: ChatSenderType, content: &str) -> ChatMessage {
        ChatMessage {
            client_op_key: None,
            id: Uuid::new_v4(),
            session_id: Uuid::nil(),
            sender_type,
            sender_id: None,
            sender_session_agent_id: None,
            content: content.to_string(),
            mentions: sqlx::types::Json(Vec::new()),
            meta: sqlx::types::Json(json!({})),
            created_at: Utc::now(),
        }
    }

    fn item(
        member: Uuid,
        run: Uuid,
        kind: ChatWorkItemType,
        content: &str,
        age_secs: i64,
    ) -> ChatWorkItem {
        ChatWorkItem {
            id: Uuid::new_v4(),
            session_id: Uuid::nil(),
            run_id: run,
            session_agent_id: member,
            agent_id: Uuid::new_v4(),
            item_type: kind,
            content: content.to_string(),
            created_at: Utc::now() - Duration::seconds(age_secs),
        }
    }

    #[test]
    fn brief_keeps_requests_latest_work_and_records() {
        let (coder, reviewer) = (Uuid::new_v4(), Uuid::new_v4());
        let (old_run, new_run) = (Uuid::new_v4(), Uuid::new_v4());
        let first = message(ChatSenderType::User, "@coder move login to OAuth");
        let current = message(ChatSenderType::User, "@reviewer check the change");
        let messages = vec![
            first,
            message(ChatSenderType::Agent, "done"),
            current.clone(),
        ];
        let items = vec![
            item(
                coder,
                old_run,
                ChatWorkItemType::Conclusion,
                "first attempt",
                60,
            ),
            item(
                coder,
                new_run,
                ChatWorkItemType::Conclusion,
                "OAuth callback added; tests pass",
                5,
            ),
            item(
                coder,
                new_run,
                ChatWorkItemType::Artifact,
                r#"["src/auth.rs","src/config.rs"]"#,
                5,
            ),
            item(
                reviewer,
                Uuid::new_v4(),
                ChatWorkItemType::Conclusion,
                "earlier review",
                30,
            ),
        ];
        let records = vec![(
            "coder".to_string(),
            "Callback URL comes from config only".to_string(),
        )];
        let members = vec![
            (coder, "coder".to_string()),
            (reviewer, "reviewer".to_string()),
        ];

        let brief =
            HandoffBrief::from_session(&messages, current.id, &items, &records, &members, reviewer);

        assert_eq!(
            brief.requests,
            vec!["@coder move login to OAuth".to_string()]
        );
        assert_eq!(
            brief.members,
            vec![MemberHandoff {
                name: "coder".to_string(),
                conclusion: Some("OAuth callback added; tests pass".to_string()),
                files: vec!["src/auth.rs".to_string(), "src/config.rs".to_string()],
            }]
        );
        let text = brief.render();
        assert!(text.contains("coder: Callback URL comes from config only"));
        assert!(text.contains("### Your own latest work in this chat\n- earlier review\n"));
        assert!(
            !text.contains("first attempt"),
            "only the latest run of each member is kept"
        );
    }

    #[test]
    fn a_reset_member_gets_its_last_conclusion_with_the_files_of_that_run() {
        let me = Uuid::new_v4();
        let (older, done, chatty) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let current = message(ChatSenderType::User, "@coder go on");
        let members = vec![(me, "coder".to_string())];
        let long = "x".repeat(HANDOFF_CONCLUSION_CHARS + 1);
        let mut items = vec![
            item(me, older, ChatWorkItemType::Conclusion, "older", 90),
            item(me, older, ChatWorkItemType::Artifact, r#"["old.rs"]"#, 90),
            item(me, done, ChatWorkItemType::Artifact, r#"["done.rs"]"#, 60),
            item(me, done, ChatWorkItemType::Conclusion, &long, 60),
            // The last run reported files, and only a blank conclusion.
            item(me, chatty, ChatWorkItemType::Artifact, r#"["note.md"]"#, 5),
            item(me, chatty, ChatWorkItemType::Conclusion, " ", 5),
        ];
        let brief = |items: &[ChatWorkItem]| {
            HandoffBrief::from_session(
                std::slice::from_ref(&current),
                current.id,
                items,
                &[],
                &members,
                me,
            )
        };

        let own = brief(&items).own.expect("own work");
        assert_eq!(own.conclusion.as_deref(), Some(long.as_str()));
        assert_eq!(own.files, vec!["done.rs".to_string()]);
        assert!(brief(&items).members.is_empty());

        // No conclusion at all: the files still say what was touched.
        items.retain(|item| matches!(item.item_type, ChatWorkItemType::Artifact));
        let own = brief(&items).own.expect("own files");
        assert_eq!(own.conclusion, None);
        assert_eq!(own.files, vec!["note.md".to_string()]);

        assert!(brief(&[]).is_empty());
    }

    #[test]
    fn empty_session_has_no_brief() {
        let current = message(ChatSenderType::User, "@coder start");
        let brief = HandoffBrief::from_session(
            std::slice::from_ref(&current),
            current.id,
            &[],
            &[],
            &[],
            Uuid::new_v4(),
        );
        assert!(brief.is_empty());
    }
}
