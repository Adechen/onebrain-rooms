use std::{sync::Arc, time::Instant};

use axum::{
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::Engine as _;

use super::{AuthState, COOKIE, SESSION_TTL, hash, random_secret, same_hash};

/// How long a signed-out session's open connections live on, so the sign-out
/// response itself is delivered. New requests are refused at once.
const LOGOUT_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

pub(super) async fn gate(
    State(auth): State<Arc<AuthState>>,
    mut request: Request,
    next: Next,
) -> Response {
    if auth.stop.is_cancelled() {
        return error(
            StatusCode::UNAUTHORIZED,
            "LAN access has expired or been revoked.",
        );
    }
    // The address access was turned on for, or the Mac's own Tailscale
    // HTTPS name when `tailscale serve` proxies to it. Requests must come
    // from the same one they were sent to.
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_ascii_lowercase);
    let Some(host) = host
        .filter(|host| *host == auth.authority || auth.aliases.iter().any(|alias| alias == host))
    else {
        return error(StatusCode::FORBIDDEN, "Unexpected host.");
    };
    let expected_origin = format!("https://{host}");
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok());
    let upgrade = request.headers().get(header::UPGRADE).is_some();
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if origin.is_some_and(|value| value != expected_origin)
        || ((!safe || upgrade) && origin != Some(expected_origin.as_str()))
    {
        return error(StatusCode::FORBIDDEN, "Same-origin requests are required.");
    }
    let path = request.uri().path();
    if blocked(path) {
        return error(
            StatusCode::FORBIDDEN,
            "This action is available only on the Mac.",
        );
    }
    if path == "/lan/login" && request.method() == Method::POST {
        return pair(auth, request).await;
    }
    let cookie = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|entry| entry.trim().split_once('='))
        .filter(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value)
        .collect::<Vec<_>>();
    let mut session = None;
    let authorized = if cookie.len() == 1 && cookie[0].len() == 64 {
        let creds = auth.credentials.lock().await;
        session = creds.session_hash.as_ref().map(super::push_session_tag);
        creds
            .session_deadline
            .is_some_and(|deadline| deadline > Instant::now())
            // `Instant` pauses while the Mac sleeps; the wall-clock expiry
            // shown to the user is the one that counts.
            && creds
                .session_expires_at
                .is_some_and(|expires| expires > chrono::Utc::now())
            && creds
                .session_hash
                .as_ref()
                .is_some_and(|stored| same_hash(stored, &hash(cookie[0])))
    } else {
        false
    };
    if !authorized {
        if path.starts_with("/api/") || path == "/api" || upgrade {
            return error(
                StatusCode::UNAUTHORIZED,
                "Pair this browser from the desktop app first.",
            );
        }
        return login_form();
    }
    if path == "/lan/logout" && request.method() == Method::POST {
        // Run in its own task so the sign-out finishes even if this request
        // is dropped (the browser gives up, or the connection is closed).
        let task_auth = auth.clone();
        let revoked = tokio::spawn(async move {
            let mut creds = task_auth.credentials.lock().await;
            creds.session_hash = None;
            creds.session_deadline = None;
            creds.session_expires_at = None;
            let old_connections =
                std::mem::replace(&mut creds.connections, task_auth.stop.child_token());
            let forgotten = task_auth.forget_session().await;
            drop(creds);
            // New requests are refused from here on. Close the connections
            // the session opened a moment later, so this response can still
            // reach the browser that asked for it.
            let stop = task_auth.stop.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = stop.cancelled() => {},
                    _ = tokio::time::sleep(LOGOUT_GRACE) => {},
                }
                old_connections.cancel();
            });
            forgotten
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        if let Err(err) = revoked {
            // Signed out now, but the old sign-in could come back after a restart.
            tracing::error!(%err, "Could not forget the LAN session");
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Signed out here, but the sign-in could not be removed from the Mac's disk. Turn LAN access off on the Mac.",
            );
        }
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .header(
                header::SET_COOKIE,
                format!("{COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0"),
            )
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::empty())
            .unwrap();
    }
    request
        .extensions_mut()
        .insert(crate::middleware::LanVerifiedRequest);
    if let Some(session) = session {
        request.extensions_mut().insert(super::LanSession(session));
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
        .headers_mut()
        .insert(header::REFERRER_POLICY, "same-origin".parse().unwrap());
    response
}

/// The loopback listener `tailscale serve` forwards to: only requests for
/// the Mac's Tailscale name, before the usual checks in [`gate`].
pub(super) async fn alias_host_only(
    State(auth): State<Arc<AuthState>>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_ascii_lowercase);
    if !host.is_some_and(|host| auth.aliases.contains(&host)) {
        return error(StatusCode::FORBIDDEN, "Unexpected host.");
    }
    next.run(request).await
}

fn blocked(path: &str) -> bool {
    let path = path.trim_end_matches('/');
    path == "/api/lan"
        || path.starts_with("/api/lan/")
        || path == "/api/admin"
        || path.starts_with("/api/admin/")
        // Remembered approvals (and the commands they hold) are managed on the Mac.
        || path == "/api/approval-rules"
        || path.starts_with("/api/approval-rules/")
        // So are the project rules that refuse agents' tool calls.
        || (path.starts_with("/api/projects/")
            && (path.ends_with("/deny-rules") || path.contains("/deny-rules/")))
        // Packaging runs a command on the Mac; it is started and set up there.
        || (path.starts_with("/api/projects/")
            && (path.ends_with("/build-settings")
                || path.ends_with("/builds")
                || path.contains("/builds/")))
        // So is indexing a project's code.
        || (path.starts_with("/api/projects/") && path.ends_with("/code-index"))
        // So is a push, which uses the Mac's Git credentials.
        || (path.starts_with("/api/chat/sessions/") && path.ends_with("/commit-reviews/push"))
        // Terminal conversations on the Mac list other projects' requests.
        || (path.starts_with("/api/chat/sessions/")
            && (path.ends_with("/cli-sessions") || path.ends_with("/resume-cli-session")))
        || matches!(
            path,
            "/api/filesystem/select-directory"
                | "/api/filesystem/open-in-explorer"
                | "/api/version/update-npx"
                | "/api/version/restart"
                | "/api/browser-session"
                | "/api/output-validation"
        )
}

async fn pair(auth: Arc<AuthState>, request: Request) -> Response {
    let now = Instant::now();
    let mut creds = auth.credentials.lock().await;
    creds
        .attempts
        .retain(|attempt| now.duration_since(*attempt).as_secs() < 60);
    if creds.attempts.len() >= 5 {
        return error(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many attempts. Wait one minute.",
        );
    }
    creds.attempts.push(now);
    drop(creds);
    let body = match tokio::time::timeout(
        std::time::Duration::from_secs(5),
        to_bytes(request.into_body(), 4096),
    )
    .await
    {
        Ok(Ok(body)) => body,
        _ => return error(StatusCode::BAD_REQUEST, "Invalid pairing request."),
    };
    let fields = url::form_urlencoded::parse(&body)
        .filter(|(key, _)| key == "secret")
        .map(|(_, value)| value.into_owned())
        .collect::<Vec<_>>();
    // Reacquire after the bounded body read; consumption remains atomic while
    // slow clients cannot hold up disable/rotate/status.
    let mut creds = auth.credentials.lock().await;
    let now = Instant::now();
    if fields.len() != 1
        || fields[0].len() != 64
        || now >= creds.pairing_deadline
        || !creds
            .pairing_hash
            .as_ref()
            .is_some_and(|stored| same_hash(stored, &hash(&fields[0])))
    {
        return error(
            StatusCode::UNAUTHORIZED,
            "Invalid, expired, or already used pairing code.",
        );
    }
    let secret = random_secret();
    creds.pairing_hash = None;
    creds.session_hash = Some(hash(&secret));
    creds.session_deadline = Some(now + SESSION_TTL);
    creds.session_expires_at =
        Some(chrono::Utc::now() + chrono::Duration::seconds(SESSION_TTL.as_secs() as i64));
    let issued_hash = hash(&secret);
    if let Some(expires_at) = creds.session_expires_at {
        auth.save_session((issued_hash, expires_at)).await;
    }
    drop(creds);
    super::expire_session_after(auth.clone(), issued_hash, SESSION_TTL);
    Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header(header::LOCATION, "/")
        .header(header::CACHE_CONTROL, "no-store")
        .header(
            header::SET_COOKIE,
            format!(
                "{COOKIE}={secret}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={}",
                SESSION_TTL.as_secs()
            ),
        )
        .body(Body::empty())
        .unwrap()
}

fn login_form() -> Response {
    let css = include_str!("login.css");
    let script = include_str!("login.js");
    let style_hash = base64::engine::general_purpose::STANDARD.encode(hash(css));
    let script_hash = base64::engine::general_purpose::STANDARD.encode(hash(script));
    let html = include_str!("login.html")
        .replace("{{CSS}}", css)
        .replace("{{SCRIPT}}", script);
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "same-origin")
        .header("content-security-policy", format!("default-src 'none'; style-src 'sha256-{style_hash}'; script-src 'sha256-{script_hash}'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"))
        .body(Body::from(html))
        .unwrap()
}

pub(super) fn error(status: StatusCode, message: &str) -> Response {
    let mut response = (status, axum::Json(serde_json::json!({"error": message}))).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    if status == StatusCode::UNAUTHORIZED {
        response
            .headers_mut()
            .insert("x-openteams-lan-auth", "required".parse().unwrap());
    }
    response
}
