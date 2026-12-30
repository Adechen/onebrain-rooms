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
    let list = work_list::load(&deployment.db().pool, &session).await?;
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
