//! Voicebox (https://voicebox.sh) text-to-speech bridge.
//!
//! Voicebox runs a local server on 127.0.0.1:17493 that rejects requests
//! carrying a browser `Origin`, so the web view cannot call it directly.
//! These routes call it from here instead: one reports whether it is up and
//! which voices it has, the other turns a reply into WAV audio.

use std::time::Duration;

use axum::{
    Json, Router,
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use utils::response::ApiResponse;

use crate::{DeploymentImpl, error::ApiError};

/// Where Voicebox listens unless `ONEBRAIN_VOICEBOX_URL` says otherwise.
pub const DEFAULT_VOICEBOX_URL: &str = "http://127.0.0.1:17493";

/// Longest text read aloud in one request. Voicebox splits long text into
/// chunks itself, but a whole long reply takes minutes on a laptop.
pub const MAX_SPEAK_CHARS: usize = 5000;

const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
const SPEAK_TIMEOUT: Duration = Duration::from_secs(300);

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .route("/voicebox/status", get(status))
        .route("/voicebox/speak", post(speak))
}

/// Only a loopback address is accepted: the override exists for another
/// port, not to send replies to some other machine.
fn base_url() -> String {
    std::env::var("ONEBRAIN_VOICEBOX_URL")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| is_loopback_url(value))
        .unwrap_or_else(|| DEFAULT_VOICEBOX_URL.to_string())
}

fn is_loopback_url(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    url.scheme() == "http"
        && matches!(
            url.host_str(),
            Some("127.0.0.1") | Some("localhost") | Some("[::1]")
        )
}

fn client(timeout: Duration) -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .timeout(timeout)
        // A system HTTP proxy would carry the reply text off this machine.
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| ApiError::BadRequest(format!("Voicebox client: {err}")))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VoiceboxProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct VoiceboxStatus {
    pub url: String,
    pub reachable: bool,
    pub model_loaded: bool,
    pub model_size: Option<String>,
    pub backend: Option<String>,
    pub profiles: Vec<VoiceboxProfile>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HealthBody {
    #[serde(default)]
    model_loaded: bool,
    #[serde(default)]
    model_size: Option<String>,
    #[serde(default)]
    backend_type: Option<String>,
}

pub async fn fetch_status(base: &str) -> VoiceboxStatus {
    let mut status = VoiceboxStatus {
        url: base.to_string(),
        reachable: false,
        model_loaded: false,
        model_size: None,
        backend: None,
        profiles: Vec::new(),
        error: None,
    };
    let client = match client(STATUS_TIMEOUT) {
        Ok(client) => client,
        Err(err) => {
            status.error = Some(err.to_string());
            return status;
        }
    };
    let health = match client.get(format!("{base}/health")).send().await {
        Ok(response) if response.status().is_success() => response.json::<HealthBody>().await,
        Ok(response) => {
            status.error = Some(format!("Voicebox /health returned {}", response.status()));
            return status;
        }
        Err(err) => {
            status.error = Some(format!("Voicebox is not reachable at {base}: {err}"));
            return status;
        }
    };
    status.reachable = true;
    if let Ok(health) = health {
        status.model_loaded = health.model_loaded;
        status.model_size = health.model_size;
        status.backend = health.backend_type;
    }
    match client.get(format!("{base}/profiles")).send().await {
        Ok(response) if response.status().is_success() => {
            match response.json::<Vec<VoiceboxProfile>>().await {
                Ok(profiles) => status.profiles = profiles,
                Err(err) => status.error = Some(format!("Voicebox /profiles: {err}")),
            }
        }
        Ok(response) => {
            status.error = Some(format!("Voicebox /profiles returned {}", response.status()));
        }
        Err(err) => status.error = Some(format!("Voicebox /profiles: {err}")),
    }
    status
}

async fn status() -> Json<ApiResponse<VoiceboxStatus>> {
    Json(ApiResponse::success(fetch_status(&base_url()).await))
}

#[derive(Debug, Deserialize)]
pub struct SpeakRequest {
    pub text: String,
    pub profile_id: String,
    #[serde(default)]
    pub language: Option<String>,
    /// `0.6B` (faster) or `1.7B` (better). Always sent, so Voicebox never
    /// falls back to its own default and switches models between readings.
    #[serde(default)]
    pub model_size: Option<String>,
}

/// Model sizes OneBrain offers; both are Qwen3-TTS.
pub const MODEL_SIZES: [&str; 2] = ["0.6B", "1.7B"];
pub const DEFAULT_MODEL_SIZE: &str = "0.6B";

/// Checks a request before it reaches Voicebox and returns the body to send.
pub fn speak_payload(request: &SpeakRequest) -> Result<serde_json::Value, ApiError> {
    let text = request.text.trim();
    if text.is_empty() {
        return Err(ApiError::BadRequest("Nothing to read aloud.".to_string()));
    }
    if text.chars().count() > MAX_SPEAK_CHARS {
        return Err(ApiError::BadRequest(format!(
            "Text is longer than {MAX_SPEAK_CHARS} characters."
        )));
    }
    let profile_id = request.profile_id.trim();
    if profile_id.is_empty() {
        return Err(ApiError::BadRequest(
            "Choose a Voicebox voice first.".to_string(),
        ));
    }
    let model_size = request
        .model_size
        .as_deref()
        .map(str::trim)
        .filter(|size| !size.is_empty())
        .unwrap_or(DEFAULT_MODEL_SIZE);
    if !MODEL_SIZES.contains(&model_size) {
        return Err(ApiError::BadRequest(format!(
            "Unknown Voicebox model size \"{model_size}\"."
        )));
    }
    let mut body = serde_json::json!({
        "model_size": model_size,
        "profile_id": profile_id,
        "text": text,
        // Never let a read-aloud click start a multi-GB model download.
        "require_downloaded": true,
    });
    if let Some(language) = request
        .language
        .as_deref()
        .map(str::trim)
        .filter(|language| !language.is_empty())
    {
        body["language"] = serde_json::Value::String(language.to_string());
    }
    Ok(body)
}

pub async fn synthesize(base: &str, request: &SpeakRequest) -> Result<Vec<u8>, ApiError> {
    let payload = speak_payload(request)?;
    let response = client(SPEAK_TIMEOUT)?
        .post(format!("{base}/generate/stream"))
        .json(&payload)
        .send()
        .await
        .map_err(|err| ApiError::Conflict(format!("Voicebox is not reachable at {base}: {err}")))?;
    let status = response.status();
    if !status.is_success() {
        let detail = response.text().await.unwrap_or_default();
        let detail = detail.chars().take(300).collect::<String>();
        return Err(ApiError::Conflict(format!(
            "Voicebox could not generate speech ({status}): {detail}"
        )));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|err| ApiError::Conflict(format!("Voicebox audio: {err}")))?;
    Ok(bytes.to_vec())
}

async fn speak(Json(request): Json<SpeakRequest>) -> Result<Response, ApiError> {
    let audio = synthesize(&base_url(), &request).await?;
    let mut response = (StatusCode::OK, Body::from(audio)).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{extract::State, routing::get as axum_get};

    use super::*;

    fn request(text: &str, profile: &str, language: Option<&str>) -> SpeakRequest {
        SpeakRequest {
            text: text.to_string(),
            profile_id: profile.to_string(),
            language: language.map(str::to_string),
            model_size: None,
        }
    }

    #[test]
    fn model_size_is_always_sent_and_checked() {
        let body = speak_payload(&request("hi", "p1", None)).unwrap();
        assert_eq!(body["model_size"], "0.6B");
        let mut big = request("hi", "p1", None);
        big.model_size = Some("1.7B".into());
        assert_eq!(speak_payload(&big).unwrap()["model_size"], "1.7B");
        big.model_size = Some("7B".into());
        assert!(speak_payload(&big).is_err());
    }

    /// A stand-in Voicebox on a random port; records each /generate/stream body.
    async fn fake_voicebox() -> (String, Arc<Mutex<Vec<serde_json::Value>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let app = Router::new()
            .route(
                "/health",
                axum_get(|| async {
                    Json(serde_json::json!({
                        "status": "healthy",
                        "model_loaded": true,
                        "model_size": "0.6B",
                        "backend_type": "mlx"
                    }))
                }),
            )
            .route(
                "/profiles",
                axum_get(|| async {
                    Json(serde_json::json!([
                        {"id": "p1", "name": "Ade_voice", "language": "zh", "extra": 1}
                    ]))
                }),
            )
            .route(
                "/generate/stream",
                post(
                    |State(seen): State<Arc<Mutex<Vec<serde_json::Value>>>>,
                     Json(body): Json<serde_json::Value>| async move {
                        seen.lock().unwrap().push(body);
                        (StatusCode::OK, b"RIFF....WAVE".to_vec())
                    },
                ),
            )
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), seen)
    }

    #[test]
    fn only_loopback_overrides_are_accepted() {
        assert!(is_loopback_url("http://127.0.0.1:18000"));
        assert!(is_loopback_url("http://localhost:17493"));
        assert!(!is_loopback_url("http://192.168.1.5:17493"));
        assert!(!is_loopback_url("https://127.0.0.1:17493"));
        assert!(!is_loopback_url("not a url"));
    }

    #[test]
    fn speak_payload_checks_text_and_voice() {
        assert!(speak_payload(&request("   ", "p1", None)).is_err());
        assert!(speak_payload(&request("hi", " ", None)).is_err());
        let long = "字".repeat(MAX_SPEAK_CHARS + 1);
        assert!(speak_payload(&request(&long, "p1", None)).is_err());
        let exact = "字".repeat(MAX_SPEAK_CHARS);
        assert!(speak_payload(&request(&exact, "p1", None)).is_ok());

        let body = speak_payload(&request("  你好  ", "p1", Some("zh"))).unwrap();
        assert_eq!(body["text"], "你好");
        assert_eq!(body["profile_id"], "p1");
        assert_eq!(body["language"], "zh");
        assert_eq!(body["require_downloaded"], true);

        let body = speak_payload(&request("hi", "p1", Some(""))).unwrap();
        assert!(body.get("language").is_none());
    }

    #[tokio::test]
    async fn status_reports_health_and_profiles() {
        let (base, _) = fake_voicebox().await;
        let status = fetch_status(&base).await;
        assert!(status.reachable);
        assert!(status.model_loaded);
        assert_eq!(status.model_size.as_deref(), Some("0.6B"));
        assert_eq!(status.backend.as_deref(), Some("mlx"));
        assert_eq!(
            status.profiles,
            vec![VoiceboxProfile {
                id: "p1".into(),
                name: "Ade_voice".into(),
                language: Some("zh".into()),
            }]
        );
        assert!(status.error.is_none());
    }

    #[tokio::test]
    async fn status_says_when_voicebox_is_down() {
        // Bind and drop to get a port nobody listens on.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let status = fetch_status(&format!("http://{addr}")).await;
        assert!(!status.reachable);
        assert!(status.profiles.is_empty());
        assert!(status.error.is_some());
    }

    #[tokio::test]
    async fn synthesize_returns_the_audio_and_sends_the_checked_body() {
        let (base, seen) = fake_voicebox().await;
        let audio = synthesize(&base, &request(" 讀這段 ", "p1", Some("zh")))
            .await
            .unwrap();
        assert_eq!(audio, b"RIFF....WAVE");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["text"], "讀這段");
        assert_eq!(seen[0]["require_downloaded"], true);
        assert_eq!(seen[0]["model_size"], "0.6B");
    }
}
