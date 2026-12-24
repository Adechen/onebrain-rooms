//! One-click packaging: a project's build command and its runs.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    response::Json as ResponseJson,
    routing::{get, post},
};
use db::models::{
    project::{Project, ProjectError},
    project_build::{ProjectBuild, ProjectBuildSettings, UpdateProjectBuildSettings},
};
use deployment::Deployment;
use serde::Deserialize;
use services::services::project_build::{self, ProjectBuildError};
use ts_rs::TS;
use utils::response::ApiResponse;
use uuid::Uuid;

use crate::{DeploymentImpl, error::ApiError};

#[derive(Debug, Default, Deserialize, TS)]
pub struct StartProjectBuildRequest {
    /// The chat the build is started from; it gets the result.
    #[serde(default)]
    #[ts(optional)]
    pub session_id: Option<Uuid>,
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .route(
            "/projects/{project_id}/build-settings",
            get(get_build_settings).put(update_build_settings),
        )
        .route(
            "/projects/{project_id}/builds",
            get(list_builds).post(start_build),
        )
        .route(
            "/projects/{project_id}/builds/{build_id}/cancel",
            post(cancel_build),
        )
}

async fn ensure_project_exists(
    deployment: &DeploymentImpl,
    project_id: Uuid,
) -> Result<(), ApiError> {
    Project::find_by_id(&deployment.db().pool, project_id)
        .await?
        .map(|_| ())
        .ok_or(ApiError::Project(ProjectError::ProjectNotFound))
}

#[derive(Debug, Deserialize)]
pub struct BuildSettingsQuery {
    pub session_id: Option<Uuid>,
}

/// The saved settings, or the ones detected in the workspace a build
/// started from `session_id` would run in.
pub async fn get_build_settings(
    State(deployment): State<DeploymentImpl>,
    Path(project_id): Path<Uuid>,
    Query(query): Query<BuildSettingsQuery>,
) -> Result<ResponseJson<ApiResponse<Option<ProjectBuildSettings>>>, ApiError> {
    ensure_project_exists(&deployment, project_id).await?;
    let pool = &deployment.db().pool;
    let (_, workspace) = project_build::build_target(pool, project_id, query.session_id).await?;
    let settings = project_build::settings_for(pool, project_id, workspace.as_deref()).await?;
    Ok(ResponseJson(ApiResponse::success(settings)))
}

pub async fn update_build_settings(
    State(deployment): State<DeploymentImpl>,
    Path(project_id): Path<Uuid>,
    Json(payload): Json<UpdateProjectBuildSettings>,
) -> Result<ResponseJson<ApiResponse<ProjectBuildSettings>>, ApiError> {
    ensure_project_exists(&deployment, project_id).await?;
    let artifact_paths: Vec<String> = payload
        .artifact_paths
        .iter()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .collect();
    project_build::validate_settings(&payload.command, &artifact_paths)
        .map_err(ApiError::BadRequest)?;
    let settings = ProjectBuildSettings::upsert(
        &deployment.db().pool,
        project_id,
        payload.command.trim(),
        &artifact_paths,
    )
    .await?;
    Ok(ResponseJson(ApiResponse::success(settings)))
}

pub async fn list_builds(
    State(deployment): State<DeploymentImpl>,
    Path(project_id): Path<Uuid>,
) -> Result<ResponseJson<ApiResponse<Vec<ProjectBuild>>>, ApiError> {
    ensure_project_exists(&deployment, project_id).await?;
    let builds = project_build::list(&deployment.db().pool, project_id).await?;
    Ok(ResponseJson(ApiResponse::success(builds)))
}

pub async fn start_build(
    State(deployment): State<DeploymentImpl>,
    Path(project_id): Path<Uuid>,
    payload: Option<Json<StartProjectBuildRequest>>,
) -> Result<ResponseJson<ApiResponse<ProjectBuild>>, ApiError> {
    ensure_project_exists(&deployment, project_id).await?;
    let session_id = payload.and_then(|Json(payload)| payload.session_id);
    let pool = &deployment.db().pool;
    project_build::reconcile_interrupted(pool).await?;
    let build = project_build::start(
        pool,
        deployment.chat_runner().clone(),
        project_id,
        session_id,
    )
    .await
    .map_err(|err| match err {
        ProjectBuildError::AlreadyRunning => ApiError::Conflict(err.to_string()),
        ProjectBuildError::NotConfigured | ProjectBuildError::NoWorkspace => {
            ApiError::BadRequest(err.to_string())
        }
        ProjectBuildError::Database(err) => ApiError::Database(err),
    })?;
    Ok(ResponseJson(ApiResponse::success(build)))
}

pub async fn cancel_build(
    State(deployment): State<DeploymentImpl>,
    Path((project_id, build_id)): Path<(Uuid, Uuid)>,
) -> Result<ResponseJson<ApiResponse<bool>>, ApiError> {
    ensure_project_exists(&deployment, project_id).await?;
    Ok(ResponseJson(ApiResponse::success(project_build::cancel(
        project_id, build_id,
    ))))
}
