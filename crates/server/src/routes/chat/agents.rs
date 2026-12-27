use axum::{
    Extension, Json,
    extract::{Query, State},
    response::Json as ResponseJson,
};
use db::models::chat_agent::{ChatAgent, CreateChatAgent, UpdateChatAgent};
use deployment::Deployment;
use serde::Deserialize;
use utils::response::ApiResponse;
use uuid::Uuid;

use crate::{DeploymentImpl, error::ApiError};

#[derive(Debug, Deserialize)]
pub struct AgentListQuery {
    pub project_id: Option<Uuid>,
}

pub async fn get_agents(
    State(deployment): State<DeploymentImpl>,
    Query(query): Query<AgentListQuery>,
) -> Result<ResponseJson<ApiResponse<Vec<ChatAgent>>>, ApiError> {
    let agents =
        ChatAgent::find_visible_for_project(&deployment.db().pool, query.project_id).await?;
    Ok(ResponseJson(ApiResponse::success(agents)))
}

pub async fn get_agent(
    Extension(agent): Extension<ChatAgent>,
) -> Result<ResponseJson<ApiResponse<ChatAgent>>, ApiError> {
    Ok(ResponseJson(ApiResponse::success(agent)))
}

pub async fn create_agent(
    State(deployment): State<DeploymentImpl>,
    Json(payload): Json<CreateChatAgent>,
) -> Result<ResponseJson<ApiResponse<ChatAgent>>, ApiError> {
    let agent = ChatAgent::create(&deployment.db().pool, &payload, Uuid::new_v4()).await?;
    Ok(ResponseJson(ApiResponse::success(agent)))
}

pub async fn update_agent(
    Extension(agent): Extension<ChatAgent>,
    State(deployment): State<DeploymentImpl>,
    Json(payload): Json<UpdateChatAgent>,
) -> Result<ResponseJson<ApiResponse<ChatAgent>>, ApiError> {
    // `agent` was loaded before this request got the write lock, so only its id
    // is used: what changes is decided against the stored configuration.
    let updated = ChatAgent::update(&deployment.db().pool, agent.id, &payload)
        .await?
        .ok_or_else(|| {
            ApiError::Conflict(
                "A member using this agent is working. Change its runtime or model after the current run."
                    .to_string(),
            )
        })?;

    Ok(ResponseJson(ApiResponse::success(updated)))
}

pub async fn delete_agent(
    Extension(agent): Extension<ChatAgent>,
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    let rows_affected = ChatAgent::delete(&deployment.db().pool, agent.id).await?;
    if rows_affected == 0 {
        Err(ApiError::Database(sqlx::Error::RowNotFound))
    } else {
        Ok(ResponseJson(ApiResponse::success(())))
    }
}

#[cfg(test)]
mod tests {
    use db::{
        DBService,
        models::chat_session_agent::{
            ChatSessionAgent, ChatSessionAgentState, CreateChatSessionAgent,
        },
    };
    use sqlx::sqlite::SqlitePoolOptions;

    use super::*;

    fn use_model(model: &str) -> UpdateChatAgent {
        UpdateChatAgent {
            name: None,
            runner_type: None,
            system_prompt: None,
            tools_enabled: None,
            model_name: Some(model.to_string()),
        }
    }

    /// Two requests load the agent on model A. The first moves it to B and a
    /// run starts; the second still names A, which is a change by then.
    #[tokio::test]
    async fn a_request_that_loaded_the_agent_earlier_cannot_undo_a_model_change() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let deployment = DeploymentImpl::new_for_test_pool(DBService { pool: pool.clone() })
            .await
            .unwrap();
        let loaded = ChatAgent::create(
            &pool,
            &CreateChatAgent {
                name: "shared".to_string(),
                runner_type: "codex".to_string(),
                system_prompt: None,
                tools_enabled: None,
                model_name: Some("model-a".to_string()),
                owner_project_id: None,
            },
            Uuid::new_v4(),
        )
        .await
        .unwrap();
        let session_id = Uuid::new_v4();
        sqlx::query("INSERT INTO chat_sessions (id, title, status) VALUES (?1, 'test', 'active')")
            .bind(session_id)
            .execute(&pool)
            .await
            .unwrap();
        let member = ChatSessionAgent::create(
            &pool,
            &CreateChatSessionAgent {
                session_id,
                agent_id: loaded.id,
                member_name: None,
                workspace_path: None,
                allowed_skill_ids: Vec::new(),
                project_member_id: None,
                execution_config: Default::default(),
            },
            Uuid::new_v4(),
        )
        .await
        .unwrap();
        let update = async |payload: UpdateChatAgent| {
            update_agent(
                Extension(loaded.clone()),
                State(deployment.clone()),
                Json(payload),
            )
            .await
        };
        let stored = async || {
            let agent = ChatAgent::find_by_id(&pool, loaded.id).await.unwrap();
            let member = ChatSessionAgent::find_by_id(&pool, member.id)
                .await
                .unwrap();
            (
                agent.unwrap().model_name.unwrap(),
                member.unwrap().agent_session_id,
            )
        };

        assert!(update(use_model("model-b")).await.is_ok());
        ChatSessionAgent::update_agent_session_id(&pool, member.id, Some("on-b".to_string()))
            .await
            .unwrap();
        ChatSessionAgent::update_state(&pool, member.id, ChatSessionAgentState::Running)
            .await
            .unwrap();

        assert!(matches!(
            update(use_model("model-a")).await,
            Err(ApiError::Conflict(_))
        ));
        assert_eq!(
            stored().await,
            ("model-b".to_string(), Some("on-b".to_string()))
        );
        // The prompt is not part of what a CLI session depends on.
        let prompt_only = UpdateChatAgent {
            system_prompt: Some("new prompt".to_string()),
            ..use_model("model-b")
        };
        assert!(update(prompt_only).await.is_ok());
        assert_eq!(
            stored().await,
            ("model-b".to_string(), Some("on-b".to_string()))
        );

        ChatSessionAgent::update_state(&pool, member.id, ChatSessionAgentState::Idle)
            .await
            .unwrap();
        assert!(update(use_model("model-a")).await.is_ok());
        assert_eq!(stored().await, ("model-a".to_string(), None));
    }
}
