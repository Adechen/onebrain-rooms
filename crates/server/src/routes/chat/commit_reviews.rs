//! The review status of a chat's unpushed commits.

use axum::{Extension, Json, extract::State, response::Json as ResponseJson};
use db::models::chat_session::ChatSession;
use deployment::Deployment;
use services::services::commit_review::{
    self, CommitReviewError, CommitReviewOverview, MarkCommitReviewRequest,
    PushReviewedCommitsRequest,
};
use utils::response::ApiResponse;

use crate::{DeploymentImpl, error::ApiError};

type OverviewResponse = Result<ResponseJson<ApiResponse<CommitReviewOverview>>, ApiError>;

fn api_error(err: CommitReviewError) -> ApiError {
    match err {
        CommitReviewError::Database(err) => ApiError::Database(err),
        CommitReviewError::Stale | CommitReviewError::NotReviewed => {
            ApiError::Conflict(err.to_string())
        }
        err => ApiError::BadRequest(err.to_string()),
    }
}

async fn overview(deployment: &DeploymentImpl, session: &ChatSession) -> OverviewResponse {
    let overview = commit_review::overview(&deployment.db().pool, session)
        .await
        .map_err(api_error)?;
    Ok(ResponseJson(ApiResponse::success(overview)))
}

pub async fn get_commit_reviews(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
) -> OverviewResponse {
    overview(&deployment, &session).await
}

pub async fn mark_commit_review(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Json(request): Json<MarkCommitReviewRequest>,
) -> OverviewResponse {
    commit_review::mark(&deployment.db().pool, &session, &request)
        .await
        .map_err(api_error)?;
    overview(&deployment, &session).await
}

/// Mac only: the LAN gate refuses this path.
pub async fn push_reviewed_commits(
    Extension(session): Extension<ChatSession>,
    State(deployment): State<DeploymentImpl>,
    Json(request): Json<PushReviewedCommitsRequest>,
) -> OverviewResponse {
    commit_review::push(&deployment.db().pool, &session, &request)
        .await
        .map_err(api_error)?;
    overview(&deployment, &session).await
}
