//! Web Push subscriptions for the user's phone or browser.

use axum::{
    Extension, Json, Router,
    response::Json as ResponseJson,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use services::services::web_push::{self, PushMessage, PushSubscriptionInput};
use ts_rs::TS;
use utils::response::ApiResponse;

use crate::{DeploymentImpl, error::ApiError, lan::LanSession, middleware::LanVerifiedRequest};

#[derive(Debug, Serialize, TS)]
pub struct PushPublicKeyResponse {
    pub public_key: String,
}

#[derive(Debug, Deserialize, TS)]
pub struct PushEndpointRequest {
    pub endpoint: String,
}

#[derive(Debug, Serialize, TS)]
pub struct PushStatusResponse {
    pub subscribed: bool,
}

#[derive(Debug, Serialize, TS)]
pub struct PushTestResponse {
    #[ts(type = "number")]
    pub delivered: usize,
}

fn bad(err: impl std::fmt::Display) -> ApiError {
    ApiError::BadRequest(err.to_string())
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .route("/push/public-key", get(public_key))
        .route("/push/subscribe", post(subscribe))
        .route("/push/unsubscribe", post(unsubscribe))
        .route("/push/status", post(status))
        .route("/push/test", post(test))
}

async fn public_key() -> Result<ResponseJson<ApiResponse<PushPublicKeyResponse>>, ApiError> {
    let public_key = web_push::public_key().await.map_err(bad)?;
    Ok(ResponseJson(ApiResponse::success(PushPublicKeyResponse {
        public_key,
    })))
}

async fn subscribe(
    lan: Option<Extension<LanVerifiedRequest>>,
    session: Option<Extension<LanSession>>,
    Json(request): Json<PushSubscriptionInput>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    // A phone's subscription is tied to its LAN sign-in, so resetting the
    // pairing or turning access off stops its notifications.
    let lan_session = match (lan, session) {
        (None, _) => None,
        (Some(_), Some(Extension(LanSession(tag)))) => Some(tag),
        (Some(_), None) => {
            return Err(ApiError::Forbidden(
                "Pair this browser from the desktop app first.".to_string(),
            ));
        }
    };
    web_push::subscribe(request, lan_session)
        .await
        .map_err(bad)?;
    Ok(ResponseJson(ApiResponse::success(())))
}

async fn unsubscribe(
    Json(request): Json<PushEndpointRequest>,
) -> Result<ResponseJson<ApiResponse<()>>, ApiError> {
    web_push::unsubscribe(&request.endpoint)
        .await
        .map_err(bad)?;
    Ok(ResponseJson(ApiResponse::success(())))
}

async fn status(
    Json(request): Json<PushEndpointRequest>,
) -> Result<ResponseJson<ApiResponse<PushStatusResponse>>, ApiError> {
    Ok(ResponseJson(ApiResponse::success(PushStatusResponse {
        subscribed: web_push::is_subscribed(&request.endpoint)
            .await
            .map_err(bad)?,
    })))
}

async fn test() -> Result<ResponseJson<ApiResponse<PushTestResponse>>, ApiError> {
    let delivered = web_push::send_to_all(&PushMessage {
        title: "OneBrain".to_string(),
        body: "推播測試：收到這則就代表設定完成。/ Push test: notifications are working."
            .to_string(),
        session_id: None,
        tag: "onebrain-push-test".to_string(),
    })
    .await
    .map_err(bad)?;
    Ok(ResponseJson(ApiResponse::success(PushTestResponse {
        delivered,
    })))
}
