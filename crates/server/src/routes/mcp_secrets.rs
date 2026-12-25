//! Shared MCP keys: saved once, used by every member's matching server. The
//! API lists names only; a saved key is never sent back.

use axum::{
    Json, Router,
    extract::Path,
    response::Json as ResponseJson,
    routing::{get, put},
};
use serde::{Deserialize, Serialize};
use services::services::mcp_secrets::{self, McpSecretsError};
use ts_rs::TS;
use utils::response::ApiResponse;

use crate::{DeploymentImpl, error::ApiError};

#[derive(Debug, Serialize, TS)]
pub struct McpSecretNamesResponse {
    pub names: Vec<String>,
}

#[derive(Debug, Deserialize, TS)]
pub struct McpSecretValueRequest {
    pub value: String,
}

fn api_error(error: McpSecretsError) -> ApiError {
    match error {
        // The disk, not the request, is at fault.
        McpSecretsError::Storage(message) => ApiError::Io(std::io::Error::other(message)),
        _ => ApiError::BadRequest(error.to_string()),
    }
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .route("/mcp-secrets", get(list))
        .route("/mcp-secrets/{name}", put(save).delete(remove))
}

async fn list() -> Result<ResponseJson<ApiResponse<McpSecretNamesResponse>>, ApiError> {
    let names = mcp_secrets::names().map_err(api_error)?;
    Ok(ResponseJson(ApiResponse::success(McpSecretNamesResponse {
        names,
    })))
}

async fn save(
    Path(name): Path<String>,
    Json(request): Json<McpSecretValueRequest>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    mcp_secrets::set(&name, &request.value).map_err(api_error)?;
    Ok(ResponseJson(ApiResponse::success(())))
}

async fn remove(Path(name): Path<String>) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    mcp_secrets::remove(&name).map_err(api_error)?;
    Ok(ResponseJson(ApiResponse::success(())))
}
