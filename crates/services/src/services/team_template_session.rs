//! Start a chat from a team template: the chat gets its own members, copied
//! from the template, its own copy of the template's protocol, and the
//! template's lead as its lead. Nothing is written unless all of it is.

use db::models::{
    chat_agent::ChatAgent,
    chat_session::{ChatSession, ChatSessionStatus, ChatSessionWorktreeMode},
    chat_session_agent::ChatSessionAgent,
    member_execution_config::MemberExecutionConfig,
    project_team_protocol::ProjectTeamProtocol,
};
use std::collections::BTreeMap;

use executors::{
    executors::BaseCodingAgent,
    mcp_config::{MemberMcpConfig, is_unchanged_catalog_server, template_safe_servers},
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use thiserror::Error;
use ts_rs::TS;
use uuid::Uuid;

use crate::services::config::{
    ChatMemberPreset, ChatTeamPreset, ChatTeamTemplateTier, ChatWorkflowStep,
};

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

/// Whether the member keeps the runner the template set up for it.
fn keeps_template_runner(member: &ChatMemberPreset, choice: &TemplateSessionMemberChoice) -> bool {
    member
        .runner_type
        .as_deref()
        .is_some_and(|runner| runner.trim() == choice.runner_type.trim())
}

/// The template's execution settings for the member. Settings that only mean
/// something to the template's runner (effort, variant, ACP) are dropped when
/// the member moves to another runner.
fn member_execution_config(
    member: &ChatMemberPreset,
    choice: &TemplateSessionMemberChoice,
    runner: BaseCodingAgent,
    model_name: Option<String>,
) -> MemberExecutionConfig {
    let mut config = member.execution_config.clone().unwrap_or_default();
    if !keeps_template_runner(member, choice) {
        config.thinking_effort = None;
        config.model_variant = None;
        config.acp = None;
    }
    config.runner_type = Some(runner);
    config.model_name = model_name;
    config.mcp.get_or_insert_with(Default::default);
    config.normalized()
}

/// The model to use: the one chosen, else the template's, but only while the
/// member stays on the runner the template's model belongs to.
fn member_model(member: &ChatMemberPreset, choice: &TemplateSessionMemberChoice) -> Option<String> {
    if let Some(model) = non_empty(choice.model_name.as_deref()) {
        return Some(model);
    }
    if !keeps_template_runner(member, choice) {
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

/// What a chat keeps from the template it was started from, beyond its
/// members and protocol: enough to turn it back into a template.
#[derive(Debug, Default, Serialize, Deserialize)]
struct TemplateSnapshot {
    #[serde(default)]
    description: String,
    #[serde(default)]
    workflow_steps: Vec<ChatWorkflowStep>,
}

async fn template_snapshot(
    pool: &SqlitePool,
    session_id: Uuid,
) -> Result<TemplateSnapshot, sqlx::Error> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT template_snapshot FROM chat_sessions WHERE id = ?1")
            .bind(session_id)
            .fetch_optional(pool)
            .await?
            .flatten();
    // A snapshot that no longer parses only costs the steps, not the draft.
    Ok(raw
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default())
}

/// Credential fields MCP server entries carry: environment variables and
/// HTTP headers, where keys and tokens live.
const MCP_CREDENTIAL_FIELDS: [&str; 2] = ["env", "headers"];

/// The member's tools with the credentials removed from every MCP server. An
/// unchanged built-in server keeps the catalog's own values instead, so its
/// placeholder `YOUR_API_KEY` stays for a shared key to fill in.
fn without_mcp_credentials(mut tools_enabled: serde_json::Value) -> serde_json::Value {
    for key in ["mcpServers", "mcp_servers"] {
        let Some(servers) = tools_enabled
            .get_mut(key)
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        for (name, server) in servers.iter_mut() {
            if is_unchanged_catalog_server(name, server)
                && let Some(safe) =
                    template_safe_servers(&BTreeMap::from([(name.clone(), server.clone())]))
                        .remove(name)
            {
                *server = safe;
                continue;
            }
            if let Some(server) = server.as_object_mut() {
                for field in MCP_CREDENTIAL_FIELDS {
                    server.remove(field);
                }
            }
        }
    }
    tools_enabled
}

/// An unsaved custom template made from a chat as it is now: its members,
/// what each runs on, its lead and the protocol it runs under. `None` when
/// the chat does not exist.
pub async fn template_draft_from_session(
    pool: &SqlitePool,
    session_id: Uuid,
) -> Result<Option<ChatTeamPreset>, sqlx::Error> {
    let Some(session) = ChatSession::find_by_id(pool, session_id).await? else {
        return Ok(None);
    };
    let mut members = Vec::new();
    let mut lead_member_id = None;
    for session_agent in ChatSessionAgent::find_all_for_session(pool, session_id).await? {
        let Some(agent) = ChatAgent::find_by_id(pool, session_agent.agent_id).await? else {
            continue;
        };
        let mut execution_config = session_agent.execution_config.0.clone();
        let runner_type = execution_config
            .runner_type
            .map(|runner| runner.to_string())
            .unwrap_or_else(|| agent.runner_type.clone());
        let model_name = non_empty(execution_config.model_name.as_deref())
            .or_else(|| non_empty(agent.model_name.as_deref()));
        execution_config.runner_type = None;
        execution_config.model_name = None;
        // A member's MCP settings hold this machine's keys and paths; a
        // template is meant to be reused and shared, so only the unchanged
        // built-in servers go along, with their placeholders, not keys.
        execution_config.mcp = execution_config
            .mcp
            .take()
            .map(|mcp| template_safe_servers(&mcp.mcp_servers))
            .filter(|servers| !servers.is_empty())
            .map(|mcp_servers| MemberMcpConfig { mcp_servers });
        let execution_config = execution_config.normalized();
        let member_id = format!("member_{}", members.len() + 1);
        if session.lead_session_agent_id == Some(session_agent.id) {
            lead_member_id = Some(member_id.clone());
        }
        let tools_enabled = without_mcp_credentials(agent.tools_enabled.0);
        members.push(ChatMemberPreset {
            id: member_id,
            name: session_agent.member_name,
            description: String::new(),
            runner_type: Some(runner_type),
            recommended_model: model_name,
            execution_config: (execution_config != MemberExecutionConfig::default())
                .then_some(execution_config),
            system_prompt: agent.system_prompt,
            default_workspace_path: None,
            selected_skill_ids: session_agent.allowed_skill_ids.0,
            tools_enabled: if tools_enabled.is_null() {
                serde_json::json!({})
            } else {
                tools_enabled
            },
            is_builtin: false,
            enabled: true,
        });
    }
    let team_protocol = resolve_team_protocol(pool, session_id, session.project_id)
        .await?
        .unwrap_or_default();
    let snapshot = template_snapshot(pool, session_id).await?;
    Ok(Some(ChatTeamPreset {
        id: String::new(),
        name: session.title.unwrap_or_default(),
        description: snapshot.description,
        lead_member_id: lead_member_id.or_else(|| members.first().map(|m| m.id.clone())),
        members,
        workflow_steps: snapshot.workflow_steps,
        team_protocol,
        is_builtin: false,
        enabled: true,
        tier: ChatTeamTemplateTier::default(),
    }))
}

struct ChosenMember<'a> {
    member: &'a ChatMemberPreset,
    /// The member's name as an @-mention handle.
    handle: String,
    runner: BaseCodingAgent,
    model_name: Option<String>,
    execution_config: MemberExecutionConfig,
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
            .find(|member| member.id == choice.member_id && member.enabled)
            .ok_or_else(|| {
                TemplateSessionError::Invalid(format!(
                    "The template has no member {}.",
                    choice.member_id
                ))
            })?;
        if chosen
            .iter()
            .any(|chosen: &ChosenMember| chosen.member.id == member.id)
        {
            return Err(TemplateSessionError::Invalid(format!(
                "Member {} is listed twice.",
                member.id
            )));
        }
        let handle = utils::text::sanitize_member_handle(member.name.trim());
        if handle.is_empty() {
            return Err(TemplateSessionError::Invalid(format!(
                "Member {} has no usable name.",
                member.id
            )));
        }
        if chosen
            .iter()
            .any(|chosen: &ChosenMember| chosen.handle == handle)
        {
            return Err(TemplateSessionError::Invalid(format!(
                "Two members are both named @{handle}."
            )));
        }
        let runner = parse_runner(&choice.runner_type)?;
        let model_name = member_model(member, choice);
        chosen.push(ChosenMember {
            member,
            execution_config: member_execution_config(member, choice, runner, model_name.clone()),
            handle,
            runner,
            model_name,
        });
    }

    if let Some(project_id) = request.project_id {
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM projects WHERE id = ?1")
            .bind(project_id)
            .fetch_optional(pool)
            .await?;
        if exists.is_none() {
            return Err(TemplateSessionError::Invalid(
                "The project no longer exists.".to_string(),
            ));
        }
    }

    let title = non_empty(request.title.as_deref()).unwrap_or_else(|| template.name.clone());
    let workspace_path = non_empty(request.workspace_path.as_deref());
    let session_id = Uuid::new_v4();
    let mut tx = pool.begin().await?;

    sqlx::query(
        r#"INSERT INTO chat_sessions
               (id, title, status, default_workspace_path, project_id, worktree_mode,
                template_team_protocol, template_snapshot)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"#,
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
    .bind(
        serde_json::to_string(&TemplateSnapshot {
            description: template.description.clone(),
            workflow_steps: template.workflow_steps.clone(),
        })
        .unwrap_or_default(),
    )
    .execute(&mut *tx)
    .await?;

    let lead_member_id = template
        .lead_member_id
        .as_deref()
        .filter(|lead| chosen.iter().any(|chosen| chosen.member.id == *lead))
        .or_else(|| chosen.first().map(|chosen| chosen.member.id.as_str()))
        .map(str::to_string);
    let mut lead = None;

    for ChosenMember {
        member,
        handle,
        runner,
        model_name,
        execution_config,
    } in chosen
    {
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
        .bind(&handle)
        .bind(&runner_type)
        .bind(&member.system_prompt)
        .bind(sqlx::types::Json(tools_enabled))
        .bind(&model_name)
        .bind(session_id)
        .execute(&mut *tx)
        .await?;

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
        .bind(&handle)
        .bind(&workspace_path)
        .bind(sqlx::types::Json(member.selected_skill_ids.clone()))
        .bind(sqlx::types::Json(execution_config))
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
            workspace_path: Some("/tmp/report".to_string()),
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
                .all(|member| member.workspace_path.as_deref() == Some("/tmp/report"))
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

    #[tokio::test]
    async fn runner_only_settings_are_dropped_when_the_member_moves_to_another_ai() {
        let mut template = rehearsal();
        let host = template
            .members
            .iter_mut()
            .find(|member| member.id == "rehearsal_host")
            .unwrap();
        host.execution_config = Some(MemberExecutionConfig {
            thinking_effort: Some("high".to_string()),
            model_variant: Some("fast".to_string()),
            acp: Some(Default::default()),
            ..Default::default()
        });
        let host = host.clone();

        let kept = member_execution_config(
            &host,
            &choice("rehearsal_host", "CLAUDE_CODE", None),
            BaseCodingAgent::ClaudeCode,
            None,
        );
        assert_eq!(kept.thinking_effort.as_deref(), Some("high"));
        assert_eq!(kept.model_variant.as_deref(), Some("fast"));
        assert!(kept.acp.is_some());

        let moved = member_execution_config(
            &host,
            &choice("rehearsal_host", "CODEX", None),
            BaseCodingAgent::Codex,
            None,
        );
        assert_eq!(moved.runner_type, Some(BaseCodingAgent::Codex));
        assert_eq!(moved.thinking_effort, None);
        assert_eq!(moved.model_variant, None);
        assert_eq!(moved.acp, None);
        assert!(moved.mcp.is_some());
    }

    #[tokio::test]
    async fn disabled_members_unknown_projects_and_bad_names_are_refused() {
        let pool = pool().await;

        let mut template = rehearsal();
        template.members[1].enabled = false;
        let disabled = template.members[1].id.clone();
        let mut only_disabled = request(None);
        only_disabled.members = vec![choice(&disabled, "CLAUDE_CODE", None)];
        assert!(matches!(
            create_session_from_template(&pool, &template, &only_disabled, None).await,
            Err(TemplateSessionError::Invalid(_))
        ));

        assert!(matches!(
            create_session_from_template(&pool, &rehearsal(), &request(Some(Uuid::new_v4())), None)
                .await,
            Err(TemplateSessionError::Invalid(_))
        ));

        let mut template = rehearsal();
        template.members[0].name = " !! ".to_string();
        assert!(matches!(
            create_session_from_template(&pool, &template, &request(None), None).await,
            Err(TemplateSessionError::Invalid(_))
        ));

        let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chat_sessions")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(sessions, 0);
    }

    #[tokio::test]
    async fn member_names_are_stored_as_mention_handles() {
        let pool = pool().await;
        let mut template = rehearsal();
        let host = template
            .members
            .iter_mut()
            .find(|member| member.id == "rehearsal_host")
            .unwrap();
        host.name = "host @main".to_string();
        let created = create_session_from_template(&pool, &template, &request(None), None)
            .await
            .unwrap();
        let members = ChatSessionAgent::find_all_for_session(&pool, created.session.id)
            .await
            .unwrap();
        assert!(
            members
                .iter()
                .any(|member| member.member_name == "hostmain")
        );
    }

    #[tokio::test]
    async fn a_chat_can_be_turned_back_into_a_template_draft() {
        let pool = pool().await;
        let template = rehearsal();
        let created = create_session_from_template(&pool, &template, &request(None), None)
            .await
            .unwrap();

        let draft = template_draft_from_session(&pool, created.session.id)
            .await
            .unwrap()
            .unwrap();
        assert!(!draft.is_builtin);
        assert_eq!(draft.name, "報告預演團隊");
        assert_eq!(draft.description, template.description);
        assert_eq!(
            draft
                .workflow_steps
                .iter()
                .map(|step| step.title.as_str())
                .collect::<Vec<_>>(),
            template
                .workflow_steps
                .iter()
                .map(|step| step.title.as_str())
                .collect::<Vec<_>>()
        );
        assert!(!draft.workflow_steps.is_empty());
        assert_eq!(draft.team_protocol, template.team_protocol.trim());
        assert_eq!(draft.members.len(), 4);
        let member = |name: &str| draft.members.iter().find(|m| m.name == name).unwrap();
        let host = member("host");
        assert_eq!(draft.lead_member_id.as_deref(), Some(host.id.as_str()));
        assert_eq!(host.runner_type.as_deref(), Some("CLAUDE_CODE"));
        assert_eq!(host.recommended_model.as_deref(), Some("sonnet"));
        assert!(host.system_prompt.contains("Rehearsal Host"));
        // What it runs on lives in runner_type/recommended_model, not twice.
        assert!(
            host.execution_config
                .as_ref()
                .is_none_or(|config| config.runner_type.is_none() && config.model_name.is_none())
        );
        assert_eq!(member("manager").runner_type.as_deref(), Some("CODEX"));
        assert_eq!(member("manager").recommended_model, None);
        assert!(
            draft.members.iter().all(|member| member
                .execution_config
                .as_ref()
                .is_none_or(|config| config.mcp.is_none())),
            "MCP settings never reach a template draft"
        );
        assert_eq!(
            member("presenter").recommended_model.as_deref(),
            Some("gpt-picked")
        );

        assert!(
            template_draft_from_session(&pool, Uuid::new_v4())
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_built_in_server_keeps_working_with_a_shared_key_after_a_template_round_trip() {
        use executors::mcp_config::catalog_server;

        let pool = pool().await;
        let created = create_session_from_template(&pool, &rehearsal(), &request(None), None)
            .await
            .unwrap();
        let host = ChatSessionAgent::find_all_for_session(&pool, created.session.id)
            .await
            .unwrap()
            .into_iter()
            .find(|member| member.member_name == "host")
            .unwrap();
        // Notion switched on with a key typed in, DEVONthink as it comes, and a
        // server of the user's own.
        let mut notion = catalog_server("notion").unwrap().clone();
        notion["env"]["NOTION_TOKEN"] = serde_json::json!("typed-fake-token");
        let mcp = serde_json::json!({ "mcpServers": {
            "notion": notion,
            "devonthink": catalog_server("devonthink").unwrap(),
            "mine": { "command": "/Users/me/bin/tool", "args": ["--token=mine-fake"] }
        }});
        sqlx::query(
            "UPDATE chat_session_agents SET execution_config = json_set(execution_config, '$.mcp', json(?1)) WHERE id = ?2",
        )
        .bind(mcp.to_string())
        .bind(host.id)
        .execute(&pool)
        .await
        .unwrap();

        let mut draft = template_draft_from_session(&pool, created.session.id)
            .await
            .unwrap()
            .unwrap();
        let text = serde_json::to_string(&draft).unwrap();
        for leaked in ["typed-fake-token", "mine-fake", "/Users/me"] {
            assert!(!text.contains(leaked), "{leaked} reached the template");
        }
        let draft_host = draft.members.iter().find(|m| m.name == "host").unwrap();
        let servers = &draft_host
            .execution_config
            .as_ref()
            .unwrap()
            .mcp
            .as_ref()
            .unwrap()
            .mcp_servers;
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["devonthink", "notion"]);
        assert_eq!(servers["notion"]["env"]["NOTION_TOKEN"], "YOUR_API_KEY");

        // A chat made from the template runs Notion with the shared key.
        draft.id = "custom_round_trip".to_string();
        let again = create_session_from_template(
            &pool,
            &draft,
            &CreateSessionFromTemplate {
                template_id: draft.id.clone(),
                locale: None,
                project_id: None,
                workspace_path: None,
                title: None,
                members: vec![choice(&draft_host.id, "CLAUDE_CODE", None)],
            },
            None,
        )
        .await
        .unwrap();
        let new_host = ChatSessionAgent::find_all_for_session(&pool, again.session.id)
            .await
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let mcp = new_host.execution_config.0.mcp.clone().unwrap();
        let keys = BTreeMap::from([("notion".to_string(), "shared-fake-token".to_string())]);
        let (run, used) = crate::services::mcp_secrets::resolve_shared_keys(mcp, &keys);
        assert_eq!(
            run.mcp_servers["notion"]["env"]["NOTION_TOKEN"],
            "shared-fake-token"
        );
        assert_eq!(used, vec!["shared-fake-token".to_string()]);
    }

    #[tokio::test]
    async fn saving_a_chat_as_a_template_leaves_mcp_credentials_behind() {
        let pool = pool().await;
        let created = create_session_from_template(&pool, &rehearsal(), &request(None), None)
            .await
            .unwrap();
        let host = ChatSessionAgent::find_all_for_session(&pool, created.session.id)
            .await
            .unwrap()
            .into_iter()
            .find(|member| member.member_name == "host")
            .unwrap();
        let secret_mcp = serde_json::json!({
            "servers": { "anytype": { "env": { "API_KEY": "secret-key" } } }
        });
        sqlx::query(
            "UPDATE chat_session_agents SET execution_config = json_set(execution_config, '$.mcp', json(?1)) WHERE id = ?2",
        )
        .bind(secret_mcp.to_string())
        .bind(host.id)
        .execute(&pool)
        .await
        .unwrap();
        let tools = serde_json::json!({
            "mcpServers": {
                "anytype": {
                    "command": "npx",
                    "args": ["-y", "anytype-mcp"],
                    "env": { "OPENAPI_MCP_HEADERS": "secret-header" },
                    "headers": { "Authorization": "Bearer secret-token" }
                }
            }
        });
        sqlx::query("UPDATE chat_agents SET tools_enabled = ?1 WHERE id = ?2")
            .bind(tools.to_string())
            .bind(host.agent_id)
            .execute(&pool)
            .await
            .unwrap();

        let draft = template_draft_from_session(&pool, created.session.id)
            .await
            .unwrap()
            .unwrap();
        let text = serde_json::to_string(&draft).unwrap();
        for secret in ["secret-key", "secret-header", "secret-token"] {
            assert!(!text.contains(secret), "{secret} leaked into the draft");
        }
        let host = draft.members.iter().find(|m| m.name == "host").unwrap();
        // The server itself is kept, so the template still knows it uses it.
        assert_eq!(
            host.tools_enabled["mcpServers"]["anytype"]["command"],
            "npx"
        );
    }
}
