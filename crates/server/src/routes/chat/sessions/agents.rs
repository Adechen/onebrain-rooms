#[derive(Debug, Deserialize, TS)]
pub struct CreateChatSessionAgentRequest {
    pub agent_id: Uuid,
    #[serde(default)]
    #[ts(optional)]
    pub member_name: Option<String>,
    pub workspace_path: Option<String>,
    pub allowed_skill_ids: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, TS)]
pub struct UpdateChatSessionAgentRequest {
    #[serde(default)]
    #[ts(optional)]
    pub member_name: Option<String>,
    pub workspace_path: Option<String>,
    pub allowed_skill_ids: Option<Vec<String>>,
    /// Model and thinking effort for this member, used from its next run on.
    #[serde(default)]
    #[ts(optional)]
    pub model: Option<MemberModelChoice>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "serde_with::rust::double_option"
    )]
    #[ts(optional, type = "MemberFailoverConfig | null")]
    pub failover: Option<Option<db::models::member_execution_config::MemberFailoverConfig>>,
}

/// Empty or missing values mean the CLI's own default.
#[derive(Debug, Deserialize, TS)]
pub struct MemberModelChoice {
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default)]
    pub thinking_effort: Option<String>,
}


fn project_member_error(error: anyhow::Error) -> ApiError {
    ApiError::BadRequest(format!("Project member lookup failed: {error}"))
}

pub async fn create_session_agent(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    lan: Option<Extension<LanVerifiedRequest>>,
    headers: HeaderMap,
    Json(payload): Json<CreateChatSessionAgentRequest>,
) -> Result<ResponseJson<ApiResponse<ChatSessionAgent>>, ApiError> {
    if session.status != ChatSessionStatus::Active {
        return Err(ApiError::Conflict("Chat session is archived".to_string()));
    }

    let workspace_path =
        normalize_or_inherit_workspace_path(&session, payload.workspace_path).await?;
    let allowed_skill_ids = normalize_allowed_skill_ids(payload.allowed_skill_ids.clone());

    let Some(agent) = ChatAgent::find_by_id(&deployment.db().pool, payload.agent_id).await? else {
        return Err(ApiError::BadRequest("Chat agent not found".to_string()));
    };

    // In a project the agent goes by its project member, so it has the
    // project's settings (model, MCP) from the start.
    let project_members = ProjectMemberService::new();
    let project_member = match session.project_id {
        Some(project_id) => project_members
            .find_agent_member(
                &deployment.db().pool,
                project_id,
                agent.id,
                payload.member_name.as_deref(),
            )
            .await
            .map_err(project_member_error)?,
        None => None,
    };

    let requested_member_name = payload
        .member_name
        .as_deref()
        .or_else(|| {
            project_member
                .as_ref()
                .and_then(|member| member.member_name.as_deref())
        })
        .unwrap_or(&agent.name);
    let member_name = utils::text::sanitize_member_handle(requested_member_name);
    if member_name.is_empty() {
        return Err(ApiError::BadRequest(
            "Member name cannot be empty".to_string(),
        ));
    }

    if let Some(existing) = ChatSessionAgent::find_by_session_and_member_name(
        &deployment.db().pool,
        session.id,
        &member_name,
    )
    .await?
    {
        if existing.agent_id != payload.agent_id {
            return Err(ApiError::BadRequest(
                "An AI member with this name already exists in this session.".to_string(),
            ));
        }
        let mut updated = existing.clone();
        let mut changed = false;
        if workspace_path.is_some() {
            updated = ChatSessionAgent::update_workspace_path(
                &deployment.db().pool,
                existing.id,
                workspace_path,
            )
            .await?;
            changed = true;
        }
        if payload.allowed_skill_ids.is_some() {
            updated = ChatSessionAgent::update_allowed_skill_ids(
                &deployment.db().pool,
                existing.id,
                allowed_skill_ids,
            )
            .await?;
            skill_selection_log::log_change(
                &deployment.db().pool,
                updated.id,
                Some(session.id),
                &updated.member_name,
                &request_source(lan.is_some(), &headers),
                &existing.allowed_skill_ids.0,
                &updated.allowed_skill_ids.0,
            )
            .await;
            changed = true;
        }
        return Ok(ResponseJson(ApiResponse::success(if changed {
            updated
        } else {
            existing
        })));
    }

    if session_has_duplicate_member_name(&deployment.db().pool, session.id, None, &member_name)
        .await?
    {
        return Err(ApiError::BadRequest(
            "An AI member with this name already exists in this session.".to_string(),
        ));
    }

    let project_member = match (project_member, session.project_id) {
        (None, Some(project_id)) => Some(
            project_members
                .add_chat_member(
                    &deployment.db().pool,
                    project_id,
                    agent.id,
                    &member_name,
                    allowed_skill_ids.clone(),
                )
                .await
                .map_err(project_member_error)?,
        ),
        (project_member, _) => project_member,
    };
    // Without a request of its own, the member has the project member's skills.
    let allowed_skill_ids = match (&project_member, &payload.allowed_skill_ids) {
        (Some(member), None) => member.allowed_skill_ids.0.clone(),
        _ => allowed_skill_ids,
    };
    let created = ChatSessionAgent::create(
        &deployment.db().pool,
        &CreateChatSessionAgent {
            session_id: session.id,
            agent_id: payload.agent_id,
            member_name: project_member
                .as_ref()
                .and_then(|member| member.member_name.clone())
                .or(Some(member_name)),
            workspace_path,
            allowed_skill_ids,
            project_member_id: project_member.as_ref().map(|member| member.id),
            execution_config: project_member.map_or_else(
                || MemberExecutionConfig {
                    mcp: Some(Default::default()),
                    ..Default::default()
                },
                |member| member.execution_config.0,
            ),
        },
        Uuid::new_v4(),
    )
    .await?;
    Ok(ResponseJson(ApiResponse::success(created)))
}

pub async fn update_session_agent(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    axum::extract::Path((_session_id, session_agent_id)): axum::extract::Path<(Uuid, Uuid)>,
    lan: Option<Extension<LanVerifiedRequest>>,
    headers: HeaderMap,
    Json(payload): Json<UpdateChatSessionAgentRequest>,
) -> Result<ResponseJson<ApiResponse<ChatSessionAgent>>, ApiError> {
    if session.status != ChatSessionStatus::Active {
        return Err(ApiError::Conflict("Chat session is archived".to_string()));
    }

    let Some(existing) =
        ChatSessionAgent::find_by_id(&deployment.db().pool, session_agent_id).await?
    else {
        return Err(ApiError::BadRequest(
            "Chat session agent not found".to_string(),
        ));
    };

    if existing.session_id != session.id {
        return Err(ApiError::Forbidden(
            "Chat session agent does not belong to this session".to_string(),
        ));
    }

    let workspace_path = match payload.workspace_path {
        Some(raw_path) => normalize_workspace_path(Some(raw_path)).await?,
        None => existing.workspace_path.clone(),
    };

    let allowed_skill_ids = payload
        .allowed_skill_ids
        .map(|skill_ids| normalize_allowed_skill_ids(Some(skill_ids)))
        .unwrap_or_else(|| existing.allowed_skill_ids.0.clone());

    if payload.member_name.is_some() && existing.project_member_id.is_some() {
        return Err(ApiError::BadRequest(
            "Project-linked member names must be changed through the project member API."
                .to_string(),
        ));
    }

    let workspace_changed = workspace_path != existing.workspace_path;
    let allowed_skills_changed = allowed_skill_ids != existing.allowed_skill_ids.0;
    let member_name = payload
        .member_name
        .as_deref()
        .map(utils::text::sanitize_member_handle)
        .filter(|name| !name.is_empty());
    let member_name_changed = member_name
        .as_deref()
        .is_some_and(|name| name != existing.member_name);

    if let Some(member_name) = member_name.as_deref()
        && session_has_duplicate_member_name(
            &deployment.db().pool,
            session.id,
            Some(existing.id),
            member_name,
        )
        .await?
    {
        return Err(ApiError::BadRequest(
            "An AI member with this name already exists in this session.".to_string(),
        ));
    }

    let updated = if workspace_changed {
        ChatSessionAgent::update_workspace_path(&deployment.db().pool, existing.id, workspace_path)
            .await?
    } else {
        existing.clone()
    };

    let updated = if allowed_skills_changed {
        let updated = ChatSessionAgent::update_allowed_skill_ids(
            &deployment.db().pool,
            updated.id,
            allowed_skill_ids,
        )
        .await?;
        skill_selection_log::log_change(
            &deployment.db().pool,
            updated.id,
            Some(session.id),
            &updated.member_name,
            &request_source(lan.is_some(), &headers),
            &existing.allowed_skill_ids.0,
            &updated.allowed_skill_ids.0,
        )
        .await;
        updated
    } else {
        updated
    };
    let updated = if member_name_changed {
        ChatSessionAgent::update_member_name(
            &deployment.db().pool,
            updated.id,
            member_name.expect("member name checked above"),
        )
        .await?
    } else {
        updated
    };

    let updated = if payload.model.is_some() || payload.failover.is_some() {
        if existing.project_member_id.is_some() {
            return Err(ApiError::BadRequest(
                "Project-linked members change their model or failover through the project member API."
                    .to_string(),
            ));
        }
        let current = updated.execution_config.0.clone().normalized();
        let mut next = if let Some(choice) = payload.model {
            let agent = db::models::chat_agent::ChatAgent::find_by_id(
                &deployment.db().pool,
                existing.agent_id,
            )
            .await?
            .ok_or_else(|| ApiError::BadRequest("Agent not found".to_string()))?;
            services::services::model_choice::config_with_choice(
                &agent,
                &current,
                choice.model_name,
                choice.thinking_effort,
            )
            .map_err(|err| ApiError::BadRequest(err.to_string()))?
        } else {
            current.clone()
        };
        let model_changed = next.model_name != current.model_name
            || next.thinking_effort != current.thinking_effort;
        if let Some(failover) = payload.failover {
            next.failover = failover.map(|f| f.normalized());
        }
        let next = next.normalized();
        if next == current {
            updated
        } else if model_changed {
            // Clearing the CLI session makes the next run start fresh with
            // the new model instead of resuming the old one.
            ChatSessionAgent::update_execution_config_if_idle(
                &deployment.db().pool,
                updated.id,
                next,
            )
            .await?
            .ok_or_else(|| {
                ApiError::Conflict(
                    "This member is working. Change its model after the current run.".to_string(),
                )
            })?
        } else {
            ChatSessionAgent::update_execution_config(&deployment.db().pool, updated.id, next)
                .await?
        }
    } else {
        updated
    };

    Ok(ResponseJson(ApiResponse::success(updated)))
}

pub async fn delete_session_agent(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    axum::extract::Path((_session_id, session_agent_id)): axum::extract::Path<(Uuid, Uuid)>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    let Some(existing) =
        ChatSessionAgent::find_by_id(&deployment.db().pool, session_agent_id).await?
    else {
        return Err(ApiError::BadRequest(
            "Chat session agent not found".to_string(),
        ));
    };

    if existing.session_id != session.id {
        return Err(ApiError::Forbidden(
            "Chat session agent does not belong to this session".to_string(),
        ));
    }

    services::services::approvals::executor_approvals::ExecutorApprovalBridge::cancel_for_session_agent(
        &deployment.db().pool,
        existing.id,
    )
    .await?;

    let rows = ChatSessionAgent::delete(&deployment.db().pool, existing.id).await?;
    if rows == 0 {
        return Err(ApiError::BadRequest(
            "Chat session agent not found".to_string(),
        ));
    }

    // If the removed member was the lead, reset both compatibility and authoritative IDs.
    if session.lead_session_agent_id == Some(existing.id)
        || (session.lead_session_agent_id.is_none()
            && session.lead_agent_id == Some(existing.agent_id))
    {
        let remaining_agents =
            ChatSessionAgent::find_all_for_session(&deployment.db().pool, session.id).await?;
        let new_lead_agent_id = remaining_agents.first().map(|sa| sa.agent_id);

        let update = UpdateChatSession {
            title: None,
            status: None,
            lead_agent_id: Some(new_lead_agent_id),
            lead_session_agent_id: Some(remaining_agents.first().map(|sa| sa.id)),
            summary_text: None,
            archive_ref: None,
            last_seen_diff_key: None,
            default_workspace_path: None,
            chat_input_mode: None,
            worktree_mode: None,
        };
        ChatSession::update(&deployment.db().pool, session.id, &update).await?;
    }

    Ok(ResponseJson(ApiResponse::success(())))
}

/// Stop a running agent
pub async fn stop_session_agent(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    axum::extract::Path((_session_id, session_agent_id)): axum::extract::Path<(Uuid, Uuid)>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    // Check that session agent exists and belongs to this session
    let Some(existing) =
        ChatSessionAgent::find_by_id(&deployment.db().pool, session_agent_id).await?
    else {
        return Err(ApiError::BadRequest(
            "Chat session agent not found".to_string(),
        ));
    };

    if existing.session_id != session.id {
        return Err(ApiError::Forbidden(
            "Chat session agent does not belong to this session".to_string(),
        ));
    }

    // Stop the agent
    deployment
        .chat_runner()
        .stop_agent(session.id, session_agent_id)
        .await?;

    Ok(ResponseJson(ApiResponse::success(())))
}

/// Start a member's next run in a fresh CLI session, dropping the resumed
/// one. The chat history is kept, and the member still reads it from the
/// session context files; only the runtime's own accumulated context goes.
/// Refused while the member is running, so a run is never cut off.
pub async fn reset_session_agent_context(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    axum::extract::Path((_session_id, session_agent_id)): axum::extract::Path<(Uuid, Uuid)>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    let Some(existing) =
        ChatSessionAgent::find_by_id(&deployment.db().pool, session_agent_id).await?
    else {
        return Err(ApiError::BadRequest(
            "Chat session agent not found".to_string(),
        ));
    };

    if existing.session_id != session.id {
        return Err(ApiError::Forbidden(
            "Chat session agent does not belong to this session".to_string(),
        ));
    }

    // One conditional update: a member that is running, or whose next message
    // was already picked up, keeps its session.
    if ChatSessionAgent::reset_context_if_idle(&deployment.db().pool, session_agent_id)
        .await?
        .is_none()
    {
        return Err(ApiError::Conflict(
            "The member is busy; reset its context after the run ends".to_string(),
        ));
    }

    Ok(ResponseJson(ApiResponse::success(())))
}

/// Which CLI's conversations a member can continue, from its runner.
async fn member_cli_source(
    pool: &sqlx::SqlitePool,
    session_agent: &ChatSessionAgent,
) -> Result<Option<services::services::cli_sessions::CliSessionSource>, ApiError> {
    use executors::executors::BaseCodingAgent;
    use services::services::cli_sessions::CliSessionSource;
    let Some(agent) = ChatAgent::find_by_id(pool, session_agent.agent_id).await? else {
        return Err(ApiError::BadRequest("Agent not found".to_string()));
    };
    let config = services::services::member_execution::resolve_effective_member_execution_config(
        &agent,
        session_agent,
    )
    .map_err(|err| ApiError::BadRequest(err.to_string()))?;
    Ok(match config.runner_type {
        BaseCodingAgent::ClaudeCode => Some(CliSessionSource::ClaudeCode),
        BaseCodingAgent::Codex => Some(CliSessionSource::Codex),
        _ => None,
    })
}

async fn member_in_session(
    pool: &sqlx::SqlitePool,
    session: &ChatSession,
    session_agent_id: Uuid,
) -> Result<ChatSessionAgent, ApiError> {
    let Some(existing) = ChatSessionAgent::find_by_id(pool, session_agent_id).await? else {
        return Err(ApiError::BadRequest(
            "Chat session agent not found".to_string(),
        ));
    };
    if existing.session_id != session.id {
        return Err(ApiError::Forbidden(
            "Chat session agent does not belong to this session".to_string(),
        ));
    }
    Ok(existing)
}

/// The directory a member works in: its own, else the chat's default.
fn member_workspace(session: &ChatSession, member: &ChatSessionAgent) -> Option<String> {
    member
        .workspace_path
        .clone()
        .or_else(|| session.default_workspace_path.clone())
        .filter(|path| !path.trim().is_empty())
}

/// The member's CLI conversations that ran in its own workspace.
async fn cli_sessions_for_member(
    source: services::services::cli_sessions::CliSessionSource,
    workspace: Option<String>,
) -> Result<Vec<services::services::cli_sessions::CliSession>, ApiError> {
    let Some(workspace) = workspace else {
        return Ok(Vec::new());
    };
    tokio::task::spawn_blocking(move || {
        services::services::cli_sessions::list_local_sessions(
            source,
            std::path::Path::new(&workspace),
        )
    })
    .await
    .map_err(|err| ApiError::BadRequest(err.to_string()))
}

#[derive(Debug, Serialize)]
pub struct MemberCliSessionsResponse {
    /// Claude Code or Codex; `None` when the member's CLI cannot resume.
    pub source: Option<services::services::cli_sessions::CliSessionSource>,
    pub workspace_path: Option<String>,
    pub sessions: Vec<services::services::cli_sessions::CliSession>,
}

/// Recent terminal conversations this member could continue.
pub async fn list_member_cli_sessions(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    axum::extract::Path((_session_id, session_agent_id)): axum::extract::Path<(Uuid, Uuid)>,
) -> Result<ResponseJson<ApiResponse<MemberCliSessionsResponse>>, ApiError> {
    let pool = &deployment.db().pool;
    let member = member_in_session(pool, &session, session_agent_id).await?;
    let source = member_cli_source(pool, &member).await?;
    let workspace_path = member_workspace(&session, &member);
    let sessions = match source {
        Some(source) => cli_sessions_for_member(source, workspace_path.clone()).await?,
        None => Vec::new(),
    };
    Ok(ResponseJson(ApiResponse::success(MemberCliSessionsResponse {
        source,
        workspace_path,
        sessions,
    })))
}

#[derive(Debug, Deserialize)]
pub struct ResumeCliSessionRequest {
    pub id: String,
}

/// Point a member at a terminal conversation: its next run resumes it.
pub async fn resume_member_cli_session(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    axum::extract::Path((_session_id, session_agent_id)): axum::extract::Path<(Uuid, Uuid)>,
    Json(payload): Json<ResumeCliSessionRequest>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    let pool = &deployment.db().pool;
    let member = member_in_session(pool, &session, session_agent_id).await?;
    if !matches!(
        member.state,
        ChatSessionAgentState::Idle | ChatSessionAgentState::Dead
    ) {
        return Err(ApiError::Conflict(
            "The member is busy; continue a conversation after the run ends".to_string(),
        ));
    }
    let Some(source) = member_cli_source(pool, &member).await? else {
        return Err(ApiError::BadRequest(
            "This member's CLI cannot continue terminal conversations".to_string(),
        ));
    };
    // Only an id the CLI itself lists for this member's workspace.
    let wanted = payload.id.trim().to_string();
    let found = cli_sessions_for_member(source, member_workspace(&session, &member))
        .await?
        .into_iter()
        .find(|candidate| candidate.id == wanted);
    let Some(found) = found else {
        return Err(ApiError::BadRequest(
            "That conversation is not a recent one from this member's workspace".to_string(),
        ));
    };
    // One conditional update: if the member started a run meanwhile,
    // nothing changes.
    if ChatSessionAgent::bind_agent_session_if_idle(pool, session_agent_id, &found.id)
        .await?
        .is_none()
    {
        return Err(ApiError::Conflict(
            "The member is busy; continue a conversation after the run ends".to_string(),
        ));
    }
    Ok(ResponseJson(ApiResponse::success(())))
}
