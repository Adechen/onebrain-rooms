use axum::{Extension, Json, extract::State, response::Json as ResponseJson};
use db::models::{chat_session::ChatSession, chat_work_list::ChatWorkList};
use deployment::Deployment;
use serde::Deserialize;
use services::services::work_list::{self, WorkList};
use ts_rs::TS;
use utils::response::ApiResponse;

use crate::{DeploymentImpl, error::ApiError, middleware::LanVerifiedRequest};

#[derive(Debug, Deserialize, TS)]
pub struct SetWorkListRequest {
    /// A `.md` file, absolute or relative to the chat's workspace. Empty goes
    /// back to `TODO.md` in the workspace.
    pub path: String,
}

pub async fn get_work_list(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<WorkList>>, ApiError> {
    let list = work_list::load(&deployment.db().pool, &session)
        .await
        .map_err(ApiError::BadRequest)?;
    Ok(ResponseJson(ApiResponse::success(list)))
}

pub async fn set_work_list(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    lan: Option<Extension<LanVerifiedRequest>>,
    Json(input): Json<SetWorkListRequest>,
) -> Result<ResponseJson<ApiResponse<WorkList>>, ApiError> {
    // The file may be outside the workspace, so a paired phone only looks.
    if lan.is_some() {
        return Err(ApiError::Forbidden(
            "The work list file is chosen on the Mac.".to_string(),
        ));
    }
    let path = work_list::normalize_path(&input.path).map_err(ApiError::BadRequest)?;
    ChatWorkList::set_path(&deployment.db().pool, session.id, path.as_deref()).await?;
    get_work_list(Extension(session), State(deployment)).await
}

#[cfg(test)]
mod tests {
    use axum::{
        Router,
        body::Body,
        http::{Method, Request, StatusCode},
        routing::put,
    };
    use db::{DBService, models::chat_session::CreateChatSession};
    use tower::ServiceExt;
    use uuid::Uuid;

    use super::*;

    #[tokio::test]
    async fn a_paired_phone_cannot_choose_the_file() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let session = ChatSession::create(
            &pool,
            &CreateChatSession {
                title: None,
                workspace_path: None,
                project_id: None,
                worktree_mode: None,
                skip_default_members: None,
            },
            Uuid::new_v4(),
        )
        .await
        .unwrap();
        let session_id = session.id;
        let deployment =
            local_deployment::LocalDeployment::new_for_test_pool(DBService { pool: pool.clone() })
                .await
                .unwrap();
        let app = Router::new()
            .route("/work-list", put(set_work_list))
            .layer(Extension(session))
            .with_state(deployment);
        let request = || {
            Request::builder()
                .method(Method::PUT)
                .uri("/work-list")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"path":"/work/other.md"}"#))
                .unwrap()
        };

        let mut from_phone = request();
        from_phone.extensions_mut().insert(LanVerifiedRequest);
        let refused = app.clone().oneshot(from_phone).await.unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert_eq!(ChatWorkList::path(&pool, session_id).await.unwrap(), None);

        let accepted = app.oneshot(request()).await.unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        assert_eq!(
            ChatWorkList::path(&pool, session_id)
                .await
                .unwrap()
                .as_deref(),
            Some("/work/other.md")
        );
    }
}
