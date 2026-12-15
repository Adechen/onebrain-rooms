use axum::{
    Router,
    extract::{Path, State},
    http::StatusCode,
    response::Json as ResponseJson,
    routing::{delete, get, post},
};
use db::models::approval_rule::ApprovalRule;
use deployment::Deployment;
use utils::{
    approvals::{ApprovalResponse, ApprovalStatus},
    response::ApiResponse,
};
use uuid::Uuid;

use crate::{DeploymentImpl, error::ApiError};

pub async fn respond_to_approval(
    State(deployment): State<DeploymentImpl>,
    Path(id): Path<String>,
    ResponseJson(request): ResponseJson<ApprovalResponse>,
) -> Result<ResponseJson<ApiResponse<ApprovalStatus>>, StatusCode> {
    let service = deployment.approvals();

    match service.respond(&id, request).await {
        Ok((status, _context)) => Ok(ResponseJson(ApiResponse::success(status))),
        Err(e) => {
            tracing::error!("Failed to respond to approval: {:?}", e);
            Err(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// Remembered approvals, newest first, for the settings page.
pub async fn list_rules(
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<Vec<ApprovalRule>>>, ApiError> {
    let rules = ApprovalRule::list(&deployment.db().pool).await?;
    Ok(ResponseJson(ApiResponse::success(rules)))
}

pub async fn delete_rule(
    State(deployment): State<DeploymentImpl>,
    Path(id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<bool>>, ApiError> {
    let deleted = ApprovalRule::delete(&deployment.db().pool, id).await?;
    Ok(ResponseJson(ApiResponse::success(deleted)))
}

pub async fn delete_all_rules(
    State(deployment): State<DeploymentImpl>,
) -> Result<ResponseJson<ApiResponse<u64>>, ApiError> {
    let deleted = ApprovalRule::delete_all(&deployment.db().pool).await?;
    Ok(ResponseJson(ApiResponse::success(deleted)))
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .route("/approvals/{id}/respond", post(respond_to_approval))
        .route("/approval-rules", get(list_rules).delete(delete_all_rules))
        .route("/approval-rules/{id}", delete(delete_rule))
}
