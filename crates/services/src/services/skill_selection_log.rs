//! Writes every change of a member's chosen skills to the server log, so a
//! selection that is suddenly different can be traced to what changed it.

use std::collections::HashMap;

use db::models::chat_skill::ChatSkill;
use sqlx::SqlitePool;
use uuid::Uuid;

/// Names for the log; an id without a skill row is shown as it is.
fn skill_names(ids: &[String], names: &HashMap<String, String>) -> Vec<String> {
    let mut labels = ids
        .iter()
        .map(|id| names.get(id.trim()).unwrap_or(id).clone())
        .collect::<Vec<_>>();
    labels.sort();
    labels
}

fn same_selection(before: &[String], after: &[String]) -> bool {
    let sorted = |ids: &[String]| {
        let mut ids = ids
            .iter()
            .map(|id| id.trim().to_string())
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        ids
    };
    sorted(before) == sorted(after)
}

/// Logs a change from `before` to `after`; saving the same skills logs nothing.
/// `member_id` is the project member, or the chat member of the chat
/// `session_id`; `source` is who changed it.
/// Returns whether there was a change. Never fails the save it describes.
pub async fn log_change(
    pool: &SqlitePool,
    member_id: Uuid,
    session_id: Option<Uuid>,
    member_name: &str,
    source: &str,
    before: &[String],
    after: &[String],
) -> bool {
    if same_selection(before, after) {
        return false;
    }
    let names = ChatSkill::find_all(pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|skill| (skill.id.to_string(), skill.name))
        .collect::<HashMap<_, _>>();
    tracing::info!(
        %member_id,
        session_id = session_id.map(tracing::field::display),
        member_name,
        source,
        before = ?skill_names(before, &names),
        after = ?skill_names(after, &names),
        "Member skill selection changed"
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_repeats_are_not_a_change() {
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert!(same_selection(&ids(&["a", "b"]), &ids(&["b", "a", "a"])));
        assert!(!same_selection(&ids(&["a"]), &ids(&[])));
    }

    #[test]
    fn names_replace_known_ids_only() {
        let names = HashMap::from([("1".to_string(), "m600-remote".to_string())]);
        assert_eq!(
            skill_names(&["gone".to_string(), "1".to_string()], &names),
            ["gone", "m600-remote"]
        );
    }
}
