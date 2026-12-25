//! Start a chat from a team template: the chat gets its own members, copied
//! from the template, its own copy of the template's protocol, and the
//! template's lead as its lead. Nothing is written unless all of it is.

use db::models::{
    chat_session::{ChatSession, ChatSessionStatus, ChatSessionWorktreeMode},
    member_execution_config::MemberExecutionConfig,
    project_team_protocol::ProjectTeamProtocol,
};
use executors::executors::BaseCodingAgent;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use thiserror::Error;
use ts_rs::TS;
use uuid::Uuid;

use crate::services::config::{ChatMemberPreset, ChatTeamPreset};

/// The AI one template member runs on in the new chat.
#[derive(Debug, Clone, Deserialize, Serialize, TS)]
pub struct TemplateSessionMemberChoice {
    /// `id` of the member in the template.
    pub member_id: String,
    pub runner_type: String,
    #[serde(default)]
    pub model_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
pub struct CreateSessionFromTemplate {
    pub template_id: String,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// Members to create, each with the AI it runs on. Template members not
    /// listed are left out.
    pub members: Vec<TemplateSessionMemberChoice>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct CreateSessionFromTemplateResponse {
    pub session: ChatSession,
    /// Text to put in the message box of the new chat, if the template has one.
    pub starter_prompt: Option<String>,
}

#[derive(Debug, Error)]
pub enum TemplateSessionError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn parse_runner(runner_type: &str) -> Result<BaseCodingAgent, TemplateSessionError> {
    serde_json::from_value(serde_json::Value::String(runner_type.trim().to_string()))
        .map_err(|_| TemplateSessionError::Invalid(format!("Unknown runner: {runner_type}")))
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// The model to use: the one chosen, else the template's, but only while the
/// member stays on the runner the template's model belongs to.
fn member_model(member: &ChatMemberPreset, choice: &TemplateSessionMemberChoice) -> Option<String> {
    if let Some(model) = non_empty(choice.model_name.as_deref()) {
        return Some(model);
    }
    let same_runner = member
        .runner_type
        .as_deref()
        .is_some_and(|runner| runner.trim() == choice.runner_type.trim());
    if !same_runner {
        return None;
    }
    non_empty(member.recommended_model.as_deref()).or_else(|| {
        member
            .execution_config
            .as_ref()
            .and_then(|config| non_empty(config.model_name.as_deref()))
    })
}

/// The starter prompt of a built-in team template in the given locale.
pub fn builtin_starter_prompt(template_id: &str, locale: Option<&str>) -> Option<String> {
    crate::services::config::preset_loader::PresetLoader::builtin_team_starter_prompt(
        template_id,
        locale,
    )
}

/// The protocol a chat runs under: its own when it has one, otherwise its
/// project's. An empty own protocol means none, not the project's.
pub async fn resolve_team_protocol(
    pool: &SqlitePool,
    session_id: Uuid,
    project_id: Option<Uuid>,
) -> Result<Option<String>, sqlx::Error> {
    if let Some(own) = ChatSession::team_protocol_override(pool, session_id).await? {
        let own = own.trim();
        return Ok((!own.is_empty()).then(|| own.to_string()));
    }
    let Some(project_id) = project_id else {
        return Ok(None);
    };
    Ok(ProjectTeamProtocol::find_by_project(pool, project_id)
        .await?
        .and_then(|protocol| protocol.content_if_enabled().map(str::to_string)))
}

pub async fn create_session_from_template(
    pool: &SqlitePool,
    template: &ChatTeamPreset,
    request: &CreateSessionFromTemplate,
    starter_prompt: Option<String>,
) -> Result<CreateSessionFromTemplateResponse, TemplateSessionError> {
    if request.members.is_empty() {
        return Err(TemplateSessionError::Invalid(
            "Choose at least one member.".to_string(),
        ));
    }
    let mut chosen = Vec::with_capacity(request.members.len());
    for choice in &request.members {
        let member = template
            .members
            .iter()
            .find(|member| member.id == choice.member_id)
            .ok_or_else(|| {
                TemplateSessionError::Invalid(format!(
                    "The template has no member {}.",
                    choice.member_id
                ))
            })?;
        if chosen
            .iter()
            .any(|(existing, _, _): &(&ChatMemberPreset, _, _)| existing.id == member.id)
        {
            return Err(TemplateSessionError::Invalid(format!(
                "Member {} is listed twice.",
                member.id
            )));
        }
        let runner = parse_runner(&choice.runner_type)?;
        chosen.push((member, runner, member_model(member, choice)));
    }

    let title = non_empty(request.title.as_deref()).unwrap_or_else(|| template.name.clone());
    let workspace_path = non_empty(request.workspace_path.as_deref());
    let session_id = Uuid::new_v4();
    let mut tx = pool.begin().await?;

    sqlx::query(
        r#"INSERT INTO chat_sessions
               (id, title, status, default_workspace_path, project_id, worktree_mode, template_team_protocol)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"#,
    )
    .bind(session_id)
    .bind(&title)
    .bind(ChatSessionStatus::Active)
    .bind(&workspace_path)
    .bind(request.project_id)
    .bind(ChatSessionWorktreeMode::default())
    // An empty protocol is kept as '' so the chat does not pick up the
    // project's protocol instead.
    .bind(template.team_protocol.trim())
    .execute(&mut *tx)
    .await?;

    let lead_member_id = template
        .lead_member_id
        .as_deref()
        .filter(|lead| chosen.iter().any(|(member, _, _)| member.id == *lead))
        .or_else(|| chosen.first().map(|(member, _, _)| member.id.as_str()))
        .map(str::to_string);
    let mut lead = None;

    for (member, runner, model_name) in &chosen {
        let agent_id = Uuid::new_v4();
        let runner_type = runner.to_string();
        let tools_enabled = if member.tools_enabled.is_null() {
            serde_json::json!({})
        } else {
            member.tools_enabled.clone()
        };
        sqlx::query(
            r#"INSERT INTO chat_agents
                   (id, name, runner_type, system_prompt, tools_enabled, model_name, owner_session_id)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"#,
        )
        .bind(agent_id)
        .bind(&member.name)
        .bind(&runner_type)
        .bind(&member.system_prompt)
        .bind(sqlx::types::Json(tools_enabled))
        .bind(model_name)
        .bind(session_id)
        .execute(&mut *tx)
        .await?;

        let mut execution_config: MemberExecutionConfig =
            member.execution_config.clone().unwrap_or_default();
        execution_config.runner_type = Some(*runner);
        execution_config.model_name = model_name.clone();
        execution_config.mcp.get_or_insert_with(Default::default);

        let session_agent_id = Uuid::new_v4();
        sqlx::query(
            r#"INSERT INTO chat_session_agents
                   (id, session_id, agent_id, member_name, workspace_path,
                    allowed_skill_ids, execution_config, state)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'idle')"#,
        )
        .bind(session_agent_id)
        .bind(session_id)
        .bind(agent_id)
        .bind(&member.name)
        .bind(&workspace_path)
        .bind(sqlx::types::Json(member.selected_skill_ids.clone()))
        .bind(sqlx::types::Json(execution_config.normalized()))
        .execute(&mut *tx)
        .await?;

        if lead_member_id.as_deref() == Some(member.id.as_str()) {
            lead = Some((agent_id, session_agent_id));
        }
    }

    if let Some((agent_id, session_agent_id)) = lead {
        sqlx::query(
            "UPDATE chat_sessions SET lead_agent_id = ?2, lead_session_agent_id = ?3 WHERE id = ?1",
        )
        .bind(session_id)
        .bind(agent_id)
        .bind(session_agent_id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    let session = ChatSession::find_by_id(pool, session_id)
        .await?
        .ok_or(sqlx::Error::RowNotFound)?;
    Ok(CreateSessionFromTemplateResponse {
        session,
        starter_prompt,
    })
}

#[cfg(test)]
mod tests {
    use db::models::{
        chat_agent::ChatAgent, chat_session::ChatSession, chat_session_agent::ChatSessionAgent,
        project_team_protocol::ProjectTeamProtocol,
    };
    use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
    use uuid::Uuid;

    use super::*;
    use crate::services::config::preset_loader::PresetLoader;

    async fn pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        pool
    }

    async fn project_with_protocol(pool: &SqlitePool, protocol: &str) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO projects (id, name) VALUES (?1, ?2)")
            .bind(id)
            .bind("Project")
            .execute(pool)
            .await
            .unwrap();
        ProjectTeamProtocol::upsert(pool, id, protocol.to_string(), true)
            .await
            .unwrap();
        id
    }

    fn rehearsal() -> ChatTeamPreset {
        PresetLoader::load_builtin_presets_for_locale(Some("zh-TW"))
            .teams
            .into_iter()
            .find(|team| team.id == "report_rehearsal_team")
            .unwrap()
    }

    fn choice(member_id: &str, runner: &str, model: Option<&str>) -> TemplateSessionMemberChoice {
        TemplateSessionMemberChoice {
            member_id: member_id.to_string(),
            runner_type: runner.to_string(),
            model_name: model.map(str::to_string),
        }
    }

    fn request(project_id: Option<Uuid>) -> CreateSessionFromTemplate {
        CreateSessionFromTemplate {
            template_id: "report_rehearsal_team".to_string(),
            locale: Some("zh-TW".to_string()),
            project_id,
            workspace_path: Some("/tmp/oms".to_string()),
            title: None,
            members: vec![
                choice("rehearsal_host", "CLAUDE_CODE", None),
                choice("rehearsal_executive", "CLAUDE_CODE", None),
                // Moved off the template's Gemini: its model must not follow.
                choice("rehearsal_manager", "CODEX", None),
                choice("rehearsal_presenter", "CODEX", Some("gpt-picked")),
            ],
        }
    }

    #[tokio::test]
    async fn a_template_chat_gets_its_own_members_protocol_and_lead() {
        let pool = pool().await;
        let project_id = project_with_protocol(&pool, "Project rules.").await;
        let template = rehearsal();

        let created = create_session_from_template(
            &pool,
            &template,
            &request(Some(project_id)),
            Some("start".to_string()),
        )
        .await
        .unwrap();
        let session = created.session;
        assert_eq!(session.title.as_deref(), Some("報告預演團隊"));
        assert_eq!(created.starter_prompt.as_deref(), Some("start"));

        let members = ChatSessionAgent::find_all_for_session(&pool, session.id)
            .await
            .unwrap();
        let names = members
            .iter()
            .map(|member| member.member_name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names.len(), 4);
        for name in ["host", "boss", "manager", "presenter"] {
            assert!(names.contains(&name), "{name}");
        }
        let lead = members
            .iter()
            .find(|member| Some(member.id) == session.lead_session_agent_id)
            .expect("lead is a member");
        assert_eq!(lead.member_name, "host");
        assert_eq!(session.lead_agent_id, Some(lead.agent_id));
        assert!(
            members
                .iter()
                .all(|member| member.workspace_path.as_deref() == Some("/tmp/oms"))
        );

        let agent = |name: &str| {
            let member = members.iter().find(|m| m.member_name == name).unwrap();
            (member.clone(), member.agent_id)
        };
        let (host, host_agent_id) = agent("host");
        let host_agent = ChatAgent::find_by_id(&pool, host_agent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(host_agent.owner_session_id, Some(session.id));
        assert_eq!(host_agent.owner_project_id, None);
        assert!(host_agent.system_prompt.contains("Rehearsal Host"));
        assert_eq!(host_agent.model_name.as_deref(), Some("sonnet"));
        assert_eq!(
            host.execution_config.0.model_name.as_deref(),
            Some("sonnet")
        );

        let (manager, manager_agent_id) = agent("manager");
        let manager_agent = ChatAgent::find_by_id(&pool, manager_agent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(manager_agent.runner_type, "CODEX");
        assert_eq!(manager_agent.model_name, None);
        assert_eq!(manager.execution_config.0.model_name, None);
        let (presenter, _) = agent("presenter");
        assert_eq!(
            presenter.execution_config.0.model_name.as_deref(),
            Some("gpt-picked")
        );

        let protocol = resolve_team_protocol(&pool, session.id, Some(project_id))
            .await
            .unwrap()
            .unwrap();
        assert!(protocol.contains("rehearsal/glossary.md"));
        assert!(!protocol.contains("Project rules."));

        // Deleting the chat takes its members along.
        ChatSession::delete(&pool, session.id).await.unwrap();
        assert!(
            ChatAgent::find_by_id(&pool, host_agent_id)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn protocol_falls_back_to_the_project_only_when_the_chat_has_none_of_its_own() {
        let pool = pool().await;
        let project_id = project_with_protocol(&pool, "Project rules.").await;
        let mut template = rehearsal();
        template.team_protocol = "   ".to_string();

        let created =
            create_session_from_template(&pool, &template, &request(Some(project_id)), None)
                .await
                .unwrap();
        // An empty template protocol means none, not the project's.
        assert_eq!(
            resolve_team_protocol(&pool, created.session.id, Some(project_id))
                .await
                .unwrap(),
            None
        );

        let plain = ChatSession::create(
            &pool,
            &db::models::chat_session::CreateChatSession {
                title: None,
                workspace_path: None,
                project_id: Some(project_id),
                worktree_mode: None,
                skip_default_members: Some(true),
            },
            Uuid::new_v4(),
        )
        .await
        .unwrap();
        assert_eq!(
            resolve_team_protocol(&pool, plain.id, Some(project_id))
                .await
                .unwrap()
                .as_deref(),
            Some("Project rules.")
        );
    }

    #[tokio::test]
    async fn a_chat_without_a_project_can_start_from_a_template() {
        let pool = pool().await;
        let created = create_session_from_template(&pool, &rehearsal(), &request(None), None)
            .await
            .unwrap();
        assert_eq!(created.session.project_id, None);
        assert!(
            resolve_team_protocol(&pool, created.session.id, None)
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn nothing_is_written_when_a_choice_is_invalid() {
        let pool = pool().await;
        let template = rehearsal();
        for members in [
            vec![],
            vec![choice("nobody", "CODEX", None)],
            vec![choice("rehearsal_host", "NOT_A_RUNNER", None)],
            vec![
                choice("rehearsal_host", "CODEX", None),
                choice("rehearsal_host", "CODEX", None),
            ],
        ] {
            let mut request = request(None);
            request.members = members;
            let error = create_session_from_template(&pool, &template, &request, None)
                .await
                .unwrap_err();
            assert!(matches!(error, TemplateSessionError::Invalid(_)), "{error}");
        }

        // A database failure halfway, after the chat and a member agent were
        // written, leaves nothing behind either.
        sqlx::query(
            "CREATE TRIGGER fail_member BEFORE INSERT ON chat_session_agents \
             BEGIN SELECT RAISE(ABORT, 'boom'); END",
        )
        .execute(&pool)
        .await
        .unwrap();
        let request = request(None);
        assert!(matches!(
            create_session_from_template(&pool, &template, &request, None).await,
            Err(TemplateSessionError::Database(_))
        ));

        let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chat_sessions")
            .fetch_one(&pool)
            .await
            .unwrap();
        let agents: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM chat_agents WHERE owner_session_id IS NOT NULL",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((sessions, agents), (0, 0));
    }

    #[test]
    fn built_in_rehearsal_templates_have_a_localized_starter_prompt() {
        let traditional = builtin_starter_prompt("report_rehearsal_solo", Some("zh-TW")).unwrap();
        assert!(traditional.starts_with("@host 開始預演"));
        let english = builtin_starter_prompt("report_rehearsal_team", Some("en")).unwrap();
        assert!(english.starts_with("@host Start the rehearsal"));
        assert_eq!(
            builtin_starter_prompt("rapid_bugfix_team", Some("en")),
            None
        );
    }
}
