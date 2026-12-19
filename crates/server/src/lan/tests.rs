use axum::{
    body::Body,
    extract::ws::{Message, WebSocketUpgrade},
    http::{Method, Request},
    response::IntoResponse,
};
use futures_util::StreamExt;
use tower::ServiceExt;

use super::*;

fn fixture() -> (Arc<AuthState>, Router, String) {
    let secret = "a".repeat(64);
    let auth = Arc::new(AuthState {
        authority: "192.168.1.2:4433".into(),
        aliases: vec!["mac.tail1234.ts.net".into()],
        serve_target: None,
        serve_error: None,
        stop: CancellationToken::new(),
        credentials: Mutex::new(Credentials {
            pairing_hash: Some(hash(&secret)),
            pairing_deadline: Instant::now() + PAIRING_TTL,
            session_hash: None,
            session_deadline: None,
            session_expires_at: None,
            attempts: vec![],
            connections: CancellationToken::new(),
        }),
        store: None,
        saved_base: None,
    });
    let app = Router::new()
        .fallback(|| async { "protected" })
        .layer(middleware::from_fn_with_state(auth.clone(), auth::gate));
    (auth, app, secret)
}

fn request(
    method: Method,
    path: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
) -> axum::http::request::Builder {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "192.168.1.2:4433");
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    builder
}

async fn login(app: &Router, secret: &str) -> axum::response::Response {
    app.clone()
        .oneshot(
            request(
                Method::POST,
                "/lan/login",
                None,
                Some("https://192.168.1.2:4433"),
            )
            .body(Body::from(format!("secret={secret}")))
            .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn unauthenticated_rest_sse_and_websocket_are_denied() {
    let (_, app, _) = fixture();
    for path in [
        "/api/chat/sessions",
        "/api/events",
        "/api/chat/sessions/1/stream",
    ] {
        let mut builder = request(Method::GET, path, None, Some("https://192.168.1.2:4433"));
        if path.ends_with("stream") {
            builder = builder.header(header::UPGRADE, "websocket");
        }
        let response = app
            .clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn pairing_is_single_use_secure_and_rate_limited() {
    let (_, app, secret) = fixture();
    let response = login(&app, &secret).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    for flag in ["Secure", "HttpOnly", "SameSite=Strict", "Path=/"] {
        assert!(cookie.contains(flag));
    }
    assert_eq!(
        login(&app, &secret).await.status(),
        StatusCode::UNAUTHORIZED
    );
    for _ in 0..3 {
        assert_eq!(login(&app, "x").await.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(
        login(&app, &secret).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn expired_pairing_and_session_are_rejected() {
    let (auth, app, secret) = fixture();
    auth.credentials.lock().await.pairing_deadline = Instant::now() - Duration::from_secs(1);
    assert_eq!(
        login(&app, &secret).await.status(),
        StatusCode::UNAUTHORIZED
    );
    auth.credentials.lock().await.pairing_deadline = Instant::now() + PAIRING_TTL;
    let response = login(&app, &secret).await;
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    auth.credentials.lock().await.session_deadline = Some(Instant::now() - Duration::from_secs(1));
    let response = app
        .oneshot(
            request(Method::GET, "/api/events", Some(cookie), None)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn exact_host_origin_and_local_action_boundaries_are_enforced() {
    let (_, app, secret) = fixture();
    let response = login(&app, &secret).await;
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    for (method, origin, upgrade) in [
        (Method::POST, None, false),
        (Method::POST, Some("https://evil.test"), false),
        (Method::GET, None, true),
        (Method::GET, Some("https://evil.test"), true),
    ] {
        let mut builder = request(method, "/api/workflow", Some(cookie), origin);
        if upgrade {
            builder = builder.header(header::UPGRADE, "websocket");
        }
        assert_eq!(
            app.clone()
                .oneshot(builder.body(Body::empty()).unwrap())
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    let wrong_host = Request::builder()
        .uri("/api/events")
        .header(header::HOST, "evil.test")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(wrong_host).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    for path in [
        "/api/lan",
        "/api/lan/enable",
        "/api/filesystem/select-directory",
        "/api/filesystem/open-in-explorer",
        "/api/version/restart",
        "/api/admin/migrate-projects",
        "/api/browser-session",
        "/api/output-validation",
    ] {
        assert_eq!(
            app.clone()
                .oneshot(
                    request(Method::GET, path, Some(cookie), None)
                        .body(Body::empty())
                        .unwrap()
                )
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    assert_eq!(
        app.oneshot(
            request(Method::GET, "/api/events", Some(cookie), None)
                .body(Body::empty())
                .unwrap()
        )
        .await
        .unwrap()
        .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn logout_invalidates_session_and_revokes_transport() {
    let (auth, app, secret) = fixture();
    let response = login(&app, &secret).await;
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let connections = auth.credentials.lock().await.connections.clone();
    let response = app
        .clone()
        .oneshot(
            request(
                Method::POST,
                "/lan/logout",
                Some(cookie),
                Some("https://192.168.1.2:4433"),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(auth.credentials.lock().await.session_hash.is_none());
    assert_eq!(
        app.oneshot(
            request(Method::GET, "/api/events", Some(cookie), None)
                .body(Body::empty())
                .unwrap()
        )
        .await
        .unwrap()
        .status(),
        StatusCode::UNAUTHORIZED
    );
    tokio::time::timeout(Duration::from_secs(1), connections.cancelled())
        .await
        .unwrap();
    assert!(!auth.stop.is_cancelled());
}

#[tokio::test]
async fn default_is_disabled_and_production_rejects_loopback_wildcard_public() {
    let controller = LanController::new(Router::new());
    assert!(!controller.status().await.enabled);
    for address in [
        "127.0.0.1",
        "0.0.0.0",
        "8.8.8.8",
        "169.254.1.1",
        "224.0.0.1",
        "100.63.255.255",
        "100.128.0.1",
    ] {
        assert!(
            controller
                .enable(address.parse().unwrap(), false)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn local_controls_require_loopback_peer_host_and_post_for_mutation() {
    let controller = LanController::new(Router::new());
    let app = control_routes(controller.clone());
    let mut absent = Request::builder()
        .uri("/api/lan")
        .header(header::HOST, "localhost:3000")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(absent).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    for method in [Method::GET, Method::HEAD] {
        absent = Request::builder()
            .method(method)
            .uri("/api/lan/enable")
            .header(header::HOST, "localhost:3000")
            .body(Body::empty())
            .unwrap();
        absent
            .extensions_mut()
            .insert(ConnectInfo("127.0.0.1:5555".parse::<SocketAddr>().unwrap()));
        assert_eq!(
            app.clone().oneshot(absent).await.unwrap().status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
    }
    assert!(!controller.status().await.enabled);
}

#[tokio::test]
async fn real_https_login_websocket_revocation_rotate_and_disable() {
    let ws = |upgrade: WebSocketUpgrade| async move {
        upgrade
            .on_upgrade(|mut socket| async move {
                while let Some(Ok(message)) = socket.recv().await {
                    if let Message::Text(text) = message {
                        let _ = socket.send(Message::Text(text)).await;
                    }
                }
            })
            .into_response()
    };
    let app = Router::new()
        .route("/api/ws", get(ws))
        .route("/api/health", get(|| async { "ok" }));
    let controller = LanController::new(app);
    let pairing = controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    let url = pairing.status.url.clone().unwrap();
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("{url}/api/health"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let login = client
        .post(format!("{url}/lan/login"))
        .header(header::ORIGIN, &url)
        .body(format!("secret={}", pairing.pairing_secret))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::SEE_OTHER);
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(
        client
            .get(format!("{url}/api/health"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let response = client
        .get(format!("{url}/api/ws"))
        .header(header::ORIGIN, &url)
        .header(header::COOKIE, &cookie)
        .header(header::CONNECTION, "upgrade")
        .header(header::UPGRADE, "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
    let mut socket = response.upgrade().await.unwrap();
    let rotated = controller.rotate().await.unwrap();
    use tokio::io::AsyncReadExt;
    let mut byte = [0u8; 1];
    let end = tokio::time::timeout(Duration::from_secs(2), socket.read(&mut byte))
        .await
        .unwrap();
    assert!(
        matches!(end, Ok(0) | Err(_)),
        "Upgraded transport survived revocation"
    );
    assert_ne!(pairing.pairing_secret, rotated.pairing_secret);
    let next_url = rotated.status.url.unwrap();
    assert_eq!(
        client
            .get(format!("{next_url}/api/health"))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    controller.disable().await.unwrap();
    assert!(!controller.status().await.enabled);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(
        client
            .get(format!("{next_url}/api/health"))
            .send()
            .await
            .is_err()
    );
}

#[tokio::test]
async fn real_https_logout_closes_stream_but_keeps_pairing_page_reachable() {
    let app = Router::new().route(
        "/api/events",
        get(|| async {
            let stream =
                futures_util::stream::once(async { Ok::<_, std::io::Error>("data: ready\n\n") })
                    .chain(futures_util::stream::pending());
            axum::response::Response::builder()
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap()
        }),
    );
    let controller = LanController::new(app);
    let pairing = controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    let url = pairing.status.url.unwrap();
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let login = client
        .post(format!("{url}/lan/login"))
        .header(header::ORIGIN, &url)
        .body(format!("secret={}", pairing.pairing_secret))
        .send()
        .await
        .unwrap();
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let mut stream = client
        .get(format!("{url}/api/events"))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .bytes_stream();
    assert_eq!(stream.next().await.unwrap().unwrap(), "data: ready\n\n");
    // The sign-out answer reaches the browser before its connections close.
    let logout = client
        .post(format!("{url}/lan/logout"))
        .header(header::ORIGIN, &url)
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);
    let end = tokio::time::timeout(Duration::from_secs(2), stream.next())
        .await
        .unwrap();
    assert!(end.is_none() || end.is_some_and(|chunk| chunk.is_err()));
    assert!(controller.status().await.enabled);
    assert_eq!(
        client.get(format!("{url}/")).send().await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(format!("{url}/api/events"))
            .header(header::COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let next = controller.rotate().await.unwrap();
    assert_eq!(next.status.url.as_deref(), Some(url.as_str()));
    // Rotation closes every previous transport, including idle keep-alive
    // connections. A newly loaded pairing page starts a fresh connection.
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let login = client
        .post(format!("{url}/lan/login"))
        .header(header::ORIGIN, &url)
        .body(format!("secret={}", next.pairing_secret))
        .send()
        .await
        .unwrap();
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let mut stream = client
        .get(format!("{url}/api/events"))
        .header(header::COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .bytes_stream();
    assert!(stream.next().await.unwrap().is_ok());
    controller.disable().await.unwrap();
    let end = tokio::time::timeout(Duration::from_secs(2), stream.next())
        .await
        .unwrap();
    assert!(end.is_none() || end.is_some_and(|chunk| chunk.is_err()));
}

#[tokio::test]
async fn pairing_consumption_is_atomic_under_concurrent_requests() {
    let (_, app, secret) = fixture();
    let (first, second) = tokio::join!(login(&app, &secret), login(&app, &secret));
    let mut statuses = [first.status().as_u16(), second.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [303, 401]);
}

#[tokio::test]
async fn real_local_control_http_receives_connect_info() {
    let controller = LanController::new(Router::new());
    let app =
        control_routes(controller.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let stop = CancellationToken::new();
    let cancelled = stop.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(cancelled.cancelled_owned())
            .await
            .unwrap();
    });
    let response = reqwest::get(format!("http://{address}/api/lan"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let status: serde_json::Value = response.json().await.unwrap();
    assert_eq!(status["enabled"], false);
    assert!(status["url"].is_null());
    stop.cancel();
    server.await.unwrap();
}

#[test]
fn tailscale_range_is_100_64_slash_10() {
    use super::is_tailscale;
    for inside in ["100.64.0.1", "100.92.72.38", "100.127.255.254"] {
        assert!(is_tailscale(inside.parse().unwrap()), "{inside}");
    }
    for outside in ["100.63.255.255", "100.128.0.1", "10.0.0.1", "192.168.1.10"] {
        assert!(!is_tailscale(outside.parse().unwrap()), "{outside}");
    }
}

#[test]
fn tailscale_listener_accepts_only_tailnet_peers() {
    use super::peer_allowed;
    let tailnet: std::net::IpAddr = "100.92.72.38".parse().unwrap();
    assert!(peer_allowed(tailnet, "100.83.115.16".parse().unwrap()));
    assert!(!peer_allowed(tailnet, "192.168.1.20".parse().unwrap()));
    assert!(!peer_allowed(tailnet, "127.0.0.1".parse().unwrap()));
    assert!(!peer_allowed(tailnet, "fd7a:115c:a1e0::1".parse().unwrap()));
    // A LAN listener keeps its existing behaviour.
    let lan: std::net::IpAddr = "192.168.1.10".parse().unwrap();
    assert!(peer_allowed(lan, "192.168.1.20".parse().unwrap()));
}

#[tokio::test]
async fn login_page_allows_only_its_own_pairing_script() {
    let (_, app, _) = fixture();
    let response = app
        .clone()
        .oneshot(
            request(Method::GET, "/", None, None)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // "no-referrer" makes browsers send `Origin: null` on the form post,
    // which the same-origin check then refuses.
    assert_eq!(
        response.headers().get(header::REFERRER_POLICY).unwrap(),
        "same-origin"
    );
    let csp = response
        .headers()
        .get("content-security-policy")
        .and_then(|value| value.to_str().ok())
        .unwrap()
        .to_string();
    use base64::Engine as _;
    let script = include_str!("login.js");
    let script_hash = base64::engine::general_purpose::STANDARD.encode(hash(script));
    assert!(
        csp.contains(&format!("script-src 'sha256-{script_hash}'")),
        "{csp}"
    );
    let body = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let html = String::from_utf8(body.to_vec()).unwrap();
    assert!(html.contains(&format!("<script>{script}</script>")));
    assert!(!html.contains("{{SCRIPT}}"));
}

#[tokio::test]
async fn paired_devices_cannot_list_or_resume_terminal_conversations() {
    let (_, app, secret) = fixture();
    let response = login(&app, &secret).await;
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap()
        .to_string();
    for (method, path) in [
        (Method::GET, "/api/chat/sessions/1/agents/2/cli-sessions"),
        (
            Method::POST,
            "/api/chat/sessions/1/agents/2/resume-cli-session",
        ),
        (Method::GET, "/api/approval-rules"),
        (Method::DELETE, "/api/approval-rules"),
        (Method::DELETE, "/api/approval-rules/1"),
        (Method::GET, "/api/projects/1/deny-rules"),
        (Method::POST, "/api/projects/1/deny-rules"),
        (Method::PUT, "/api/projects/1/deny-rules/2"),
        (Method::DELETE, "/api/projects/1/deny-rules/2/"),
        (Method::PUT, "/api/projects/1/build-settings"),
        (Method::POST, "/api/projects/1/builds"),
        (Method::GET, "/api/projects/1/builds/"),
        (Method::POST, "/api/projects/1/builds/2/cancel"),
        (Method::POST, "/api/chat/sessions/1/commit-reviews/push"),
        (Method::POST, "/api/projects/1/code-index"),
    ] {
        let response = app
            .clone()
            .oneshot(
                request(
                    method,
                    path,
                    Some(&cookie),
                    Some("https://192.168.1.2:4433"),
                )
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn access_comes_back_after_a_restart_with_the_same_url_certificate_and_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let first = LanController::with_store(Router::new(), path.clone());
    let pairing = first.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // A browser pairs, then the app quits without turning access off.
    let secret = "b".repeat(64);
    {
        let running = first.running.lock().await;
        let auth = &running.as_ref().unwrap().auth;
        let expires = Utc::now() + chrono::Duration::days(1);
        auth.save_session((hash(&secret), expires)).await;
    }
    first.running.lock().await.take().unwrap().stop.cancel();
    tokio::time::sleep(Duration::from_millis(100)).await;

    let second = LanController::with_store(Router::new(), path.clone());
    second.restore_with(true).await;
    let status = second.status().await;
    assert!(status.enabled);
    assert_eq!(status.url, pairing.status.url);
    assert_eq!(status.certificate_sha256, pairing.status.certificate_sha256);
    {
        let running = second.running.lock().await;
        let creds = running.as_ref().unwrap().auth.credentials.lock().await;
        assert_eq!(creds.session_hash, Some(hash(&secret)));
        assert!(
            creds.pairing_hash.is_none(),
            "a restore issues no pairing code"
        );
    }

    // Turned off on purpose: not restored, and the sign-in is forgotten.
    second.disable().await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let third = LanController::with_store(Router::new(), path.clone());
    third.restore_with(true).await;
    assert!(!third.status().await.enabled);

    // Turned on again: same address and certificate, but pairing afresh.
    let again = third.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    assert_eq!(again.status.url, pairing.status.url);
    assert_eq!(
        again.status.certificate_sha256,
        pairing.status.certificate_sha256
    );
    let running = third.running.lock().await;
    let creds = running.as_ref().unwrap().auth.credentials.lock().await;
    assert!(creds.session_hash.is_none());
    assert!(creds.pairing_hash.is_some());
}

#[test]
fn an_expired_saved_session_is_not_restored() {
    let mut saved = store::Saved {
        enabled: true,
        bind_address: Ipv4Addr::LOCALHOST,
        port: 1,
        cert_der: String::new(),
        key_der: String::new(),
        session_hash: None,
        session_expires_at: None,
        serve_port: None,
    };
    saved.set_session(Some((hash("x"), Utc::now() - chrono::Duration::seconds(1))));
    assert!(saved.session().is_none());
    saved.set_session(Some((hash("x"), Utc::now() + chrono::Duration::hours(1))));
    assert_eq!(saved.session().map(|(h, _)| h), Some(hash("x")));
}

#[tokio::test]
async fn a_restored_session_still_ends_on_time_and_closes_its_connections() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let first = LanController::with_store(Router::new(), path.clone());
    first.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    first.running.lock().await.take().unwrap().stop.cancel();
    let secret = "c".repeat(64);
    let secret_hash = hash(&secret);
    store::Store::new(path.clone())
        .update(&CancellationToken::new(), None, move |saved| {
            saved.set_session(Some((
                secret_hash,
                Utc::now() + chrono::Duration::milliseconds(800),
            )))
        })
        .await
        .unwrap();

    let second = LanController::with_store(Router::new(), path);
    second.restore_with(true).await;
    let connections = {
        let running = second.running.lock().await;
        let creds = running.as_ref().unwrap().auth.credentials.lock().await;
        assert_eq!(creds.session_hash, Some(hash(&secret)));
        creds.connections.clone()
    };
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        connections.is_cancelled(),
        "open connections close when a restored session expires"
    );
    let running = second.running.lock().await;
    let creds = running.as_ref().unwrap().auth.credentials.lock().await;
    assert!(creds.session_hash.is_none());
    assert!(creds.session_expires_at.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn turning_access_off_reports_when_it_cannot_be_recorded() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let controller = LanController::with_store(Router::new(), path.clone());
    controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    // The folder turns read-only: the file can be neither rewritten nor removed.
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let result = controller.disable().await;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        result.is_err(),
        "the user must hear that access may come back"
    );
    assert!(
        !controller.status().await.enabled,
        "access is off now regardless"
    );
}

#[tokio::test]
async fn a_revoke_that_cannot_be_written_removes_the_saved_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let controller = LanController::with_store(Router::new(), path.clone());
    controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    controller
        .running
        .lock()
        .await
        .take()
        .unwrap()
        .stop
        .cancel();
    // The rewrite fails, but the saved file itself can still be removed.
    let store = store::Store::new(path.clone());
    store.fail_writes();
    store.revoke(|saved| saved.enabled = false).await.unwrap();
    assert!(!path.exists());
    let again = LanController::with_store(Router::new(), path);
    again.restore_with(true).await;
    assert!(!again.status().await.enabled);
}

#[cfg(unix)]
#[tokio::test]
async fn turning_access_off_removes_a_saved_state_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let controller = LanController::with_store(Router::new(), path.clone());
    controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    controller.disable().await.unwrap();
    assert!(!path.exists(), "an unreadable state is removed, not kept");
    let again = LanController::with_store(Router::new(), path);
    again.restore_with(true).await;
    assert!(!again.status().await.enabled);
}

#[tokio::test]
async fn an_unreadable_saved_state_is_not_restored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    std::fs::write(&path, b"{not json").unwrap();
    let controller = LanController::with_store(Router::new(), path.clone());
    controller.restore_with(true).await;
    assert!(!controller.status().await.enabled);
    assert!(path.exists(), "a restore never deletes what it cannot read");
}

#[tokio::test]
async fn a_pairing_that_finishes_after_disable_does_not_bring_the_sign_in_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let controller = LanController::with_store(Router::new(), path.clone());
    controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    let auth = controller
        .running
        .lock()
        .await
        .as_ref()
        .unwrap()
        .auth
        .clone();
    let expires = Utc::now() + chrono::Duration::days(1);

    // Racing: whichever lands first, disable has the last word.
    let (_, disabled) = tokio::join!(
        auth.save_session((hash("racing"), expires)),
        controller.disable()
    );
    disabled.unwrap();
    // Arriving late, after disable finished.
    auth.save_session((hash("late"), expires)).await;

    let saved = store::Store::new(path.clone())
        .load()
        .await
        .unwrap()
        .unwrap();
    assert!(!saved.enabled);
    assert!(saved.session().is_none());
    let again = LanController::with_store(Router::new(), path);
    again.restore_with(true).await;
    assert!(!again.status().await.enabled);
}

#[tokio::test]
async fn a_session_ends_at_its_wall_clock_expiry_even_if_the_mac_slept() {
    let (auth, app, secret) = fixture();
    let response = login(&app, &secret).await;
    let cookie = response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    // The monotonic deadline is still ahead (it paused during sleep), but the
    // date shown to the user has passed.
    auth.credentials.lock().await.session_expires_at =
        Some(Utc::now() - chrono::Duration::seconds(1));
    let response = app
        .oneshot(
            request(Method::GET, "/api/events", Some(&cookie), None)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_save_abandoned_halfway_cannot_land_after_disable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let controller = LanController::with_store(Router::new(), path.clone());
    controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    let auth = controller
        .running
        .lock()
        .await
        .as_ref()
        .unwrap()
        .auth
        .clone();
    let expires = Utc::now() + chrono::Duration::days(1);
    for _ in 0..20 {
        // Start a save and stop waiting for it at once (its task cancelled).
        let save = auth.save_session((hash("abandoned"), expires));
        let _ = tokio::time::timeout(Duration::ZERO, save).await;
    }
    controller.disable().await.unwrap();
    // Let any file work that was already running finish.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let saved = store::Store::new(path).load().await.unwrap().unwrap();
    assert!(!saved.enabled);
    assert!(saved.session().is_none());
}

#[tokio::test]
async fn pairing_after_the_saved_file_was_removed_writes_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let controller = LanController::with_store(Router::new(), path.clone());
    let pairing = controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    // As when a reset could not rewrite the file and removed it instead.
    std::fs::remove_file(&path).unwrap();
    let auth = controller
        .running
        .lock()
        .await
        .as_ref()
        .unwrap()
        .auth
        .clone();
    auth.save_session((hash("again"), Utc::now() + chrono::Duration::days(1)))
        .await;
    let saved = store::Store::new(path.clone())
        .load()
        .await
        .unwrap()
        .unwrap();
    assert!(saved.enabled);
    assert_eq!(saved.session().map(|(h, _)| h), Some(hash("again")));
    controller
        .running
        .lock()
        .await
        .take()
        .unwrap()
        .stop
        .cancel();
    let again = LanController::with_store(Router::new(), path);
    again.restore_with(true).await;
    assert_eq!(again.status().await.url, pairing.status.url);
}

#[tokio::test]
async fn open_connections_close_when_the_date_passes_while_the_monotonic_clock_lags() {
    let (auth, _app, _secret) = fixture();
    let session = hash("slept");
    let connections = {
        let mut creds = auth.credentials.lock().await;
        creds.session_hash = Some(session);
        creds.session_deadline = Some(Instant::now() + SESSION_TTL);
        creds.session_expires_at = Some(Utc::now() + chrono::Duration::days(30));
        creds.connections.clone()
    };
    expire_session_after(auth.clone(), session, SESSION_TTL);
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(!connections.is_cancelled(), "not due yet");
    // As after a long sleep: the date has passed, the monotonic timer has not.
    auth.credentials.lock().await.session_expires_at =
        Some(Utc::now() - chrono::Duration::seconds(1));
    tokio::time::timeout(Duration::from_secs(1), connections.cancelled())
        .await
        .expect("the timer notices the passed date and closes the connections");
    assert!(auth.credentials.lock().await.session_hash.is_none());
}

#[tokio::test]
async fn the_tailscale_https_name_is_accepted_only_with_its_own_origin() {
    let (_, app, secret) = fixture();
    let via = |host: &str, origin: &str| {
        Request::builder()
            .method(Method::POST)
            .uri("/lan/login")
            .header(header::HOST, host)
            .header(header::ORIGIN, origin)
            .body(Body::from(format!("secret={secret}")))
            .unwrap()
    };
    // Through `tailscale serve`: the name, with its own https origin.
    let response = app
        .clone()
        .oneshot(via("mac.tail1234.ts.net", "https://mac.tail1234.ts.net"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    // The name with the address's origin, or another ts.net name: refused.
    for (host, origin) in [
        ("mac.tail1234.ts.net", "https://192.168.1.2:4433"),
        ("other.tail1234.ts.net", "https://other.tail1234.ts.net"),
    ] {
        let response = app.clone().oneshot(via(host, origin)).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{host} {origin}");
    }
}

#[test]
fn only_plain_ts_net_names_are_taken_from_tailscale() {
    assert!(valid_ts_net_name("mac.tail1234.ts.net"));
    for bad in [
        "mac.example.com",
        "ts.net",
        "a b.ts.net",
        "mac..ts.net",
        "x.ts.net;script-src *",
    ] {
        assert!(!valid_ts_net_name(bad), "{bad}");
    }
}

async fn sign_in(controller: &LanController, secret: &str) {
    let running = controller.running.lock().await;
    let mut creds = running.as_ref().unwrap().auth.credentials.lock().await;
    creds.session_hash = Some(hash(secret));
    creds.session_deadline = Some(Instant::now() + SESSION_TTL);
    creds.session_expires_at = Some(Utc::now() + chrono::Duration::days(1));
}

/// Push subscriptions made from a phone are tied to this tag: when it is
/// gone (access off) or different (paired again), the phone gets nothing.
#[tokio::test]
async fn the_push_session_tag_ends_with_a_pairing_reset_or_turning_access_off() {
    let controller = LanController::new(Router::new());
    assert_eq!(controller.session_tag().await, None);
    controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    assert_eq!(controller.session_tag().await, None, "nobody paired yet");

    sign_in(&controller, &"b".repeat(64)).await;
    let first = controller.session_tag().await.expect("paired");
    assert_eq!(first, push_session_tag(&hash(&"b".repeat(64))));

    // Reset pairing on the Mac: the old phone's tag is gone at once.
    controller.rotate().await.unwrap();
    assert_eq!(controller.session_tag().await, None);
    sign_in(&controller, &"c".repeat(64)).await;
    let second = controller.session_tag().await.expect("paired again");
    assert_ne!(first, second);

    // An expired sign-in has no tag either.
    {
        let running = controller.running.lock().await;
        let mut creds = running.as_ref().unwrap().auth.credentials.lock().await;
        creds.session_expires_at = Some(Utc::now() - chrono::Duration::seconds(1));
    }
    assert_eq!(controller.session_tag().await, None);

    // Turned off: no tag, so nothing is pushed to phones.
    sign_in(&controller, &"c".repeat(64)).await;
    assert!(controller.session_tag().await.is_some());
    controller.disable().await.unwrap();
    assert_eq!(controller.session_tag().await, None);
}

#[tokio::test]
async fn a_signed_in_request_carries_its_push_session_tag() {
    let (auth, _, secret) = fixture();
    let app = Router::new()
        .fallback(|session: Option<axum::Extension<LanSession>>| async move {
            session
                .map(|axum::Extension(LanSession(tag))| tag)
                .unwrap_or_default()
        })
        .layer(middleware::from_fn_with_state(auth.clone(), auth::gate));
    let response = login(&app, &secret).await;
    let cookie = response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let response = app
        .clone()
        .oneshot(
            request(Method::GET, "/api/x", Some(&cookie), None)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = axum::body::to_bytes(response.into_body(), 1024)
        .await
        .unwrap();
    let session_hash = auth.credentials.lock().await.session_hash.unwrap();
    assert_eq!(
        std::str::from_utf8(&body).unwrap(),
        push_session_tag(&session_hash)
    );
}

const TS_NAME: &str = "mac.tail1234.ts.net";

fn with_tailscale_name(controller: LanController) -> LanController {
    LanController {
        tailscale_name: Some(TS_NAME.into()),
        ..controller
    }
}

/// `tailscale serve` on macOS cannot reach the Mac's own 100.x address, so
/// access also listens on loopback for it: the same pairing, and only for
/// the Tailscale name.
#[tokio::test]
async fn the_loopback_entry_for_tailscale_serve_shares_the_pairing_and_takes_only_its_name() {
    let app = Router::new().route("/api/health", get(|| async { "ok" }));
    let controller = with_tailscale_name(LanController::new(app));
    let pairing = controller.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    let url = pairing.status.url.clone().unwrap();
    let target = pairing
        .status
        .tailscale_serve_target
        .clone()
        .expect("serve target");
    assert!(target.starts_with("127.0.0.1:"), "{target}");
    assert_ne!(format!("https://{target}"), url);
    assert_eq!(
        pairing.status.tailscale_https_url.as_deref(),
        Some("https://mac.tail1234.ts.net")
    );
    assert!(pairing.status.tailscale_serve_error.is_none());

    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    // A fresh connection each time: revoking closes the open ones.
    let via_serve = |cookie: Option<&str>, host: &str| {
        let mut request = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap()
            .get(format!("https://{target}/api/health"))
            .header(header::HOST, host);
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        request.send()
    };

    // Not paired: refused.
    assert_eq!(
        via_serve(None, TS_NAME).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Paired on the 100.x address: the same sign-in works through serve...
    let login = client
        .post(format!("{url}/lan/login"))
        .header(header::ORIGIN, &url)
        .body(format!("secret={}", pairing.pairing_secret))
        .send()
        .await
        .unwrap();
    let cookie = login.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(
        via_serve(Some(&cookie), TS_NAME).await.unwrap().status(),
        StatusCode::OK
    );
    // ...but only for the Tailscale name, not the 100.x address or loopback.
    let authority = url.trim_start_matches("https://").to_string();
    for host in [authority.as_str(), target.as_str(), "localhost"] {
        assert_eq!(
            via_serve(Some(&cookie), host).await.unwrap().status(),
            StatusCode::FORBIDDEN,
            "{host}"
        );
    }

    // Reset pairing: signed out here too.
    controller.rotate().await.unwrap();
    assert_eq!(
        via_serve(Some(&cookie), TS_NAME).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Turned off: the loopback entry closes with it.
    controller.disable().await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(via_serve(None, TS_NAME).await.is_err());
}

#[tokio::test]
async fn the_serve_port_is_kept_and_a_restore_never_moves_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lan_access.json");
    let first = with_tailscale_name(LanController::with_store(Router::new(), path.clone()));
    let pairing = first.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    let target = pairing.status.tailscale_serve_target.unwrap();

    // The app quits with access on, and comes back on the same port.
    first.running.lock().await.take().unwrap().stop.cancel();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let second = with_tailscale_name(LanController::with_store(Router::new(), path.clone()));
    second.restore_with(true).await;
    assert_eq!(
        second.status().await.tailscale_serve_target.as_deref(),
        Some(target.as_str())
    );

    // Another program takes that port while the app is closed: the restore
    // reports it instead of moving to a port serve does not point at.
    second.running.lock().await.take().unwrap().stop.cancel();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let squatter = std::net::TcpListener::bind(&target).unwrap();
    let third = with_tailscale_name(LanController::with_store(Router::new(), path.clone()));
    third.restore_with(true).await;
    let status = third.status().await;
    assert!(status.enabled);
    assert_eq!(status.tailscale_serve_target, None);
    let port = target.rsplit(':').next().unwrap();
    assert!(status.tailscale_serve_error.unwrap().contains(port));

    // Turning access on again by hand picks a new port, shown with its command.
    third.disable().await.unwrap();
    let again = third.enable(Ipv4Addr::LOCALHOST, true).await.unwrap();
    let moved = again.status.tailscale_serve_target.unwrap();
    assert_ne!(moved, target);
    assert!(again.status.tailscale_serve_error.is_none());
    drop(squatter);
}
