//! Explicit HTTPS sharing, off by default; once on, it comes back after a restart (see `store`). The ordinary desktop listener stays local.
use std::{
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{ConnectInfo, State},
    http::{StatusCode, header},
    middleware,
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

mod auth;
mod store;
#[cfg(test)]
mod tests;
mod transport;

const PAIRING_TTL: Duration = Duration::from_secs(600);
/// A paired phone stays signed in this long, across app restarts; "reset
/// pairing" or "disable" on the Mac ends it sooner.
const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
const COOKIE: &str = "__Host-openteams_lan";

#[derive(Debug, Deserialize, TS)]
pub struct LanEnableRequest {
    pub bind_address: String,
}

#[derive(Debug, Serialize, TS)]
pub struct LanStatus {
    pub enabled: bool,
    pub url: Option<String>,
    pub certificate_sha256: Option<String>,
    pub session_expires_at: Option<String>,
    pub suggested_bind_address: Option<String>,
}

#[derive(Debug, Serialize, TS)]
pub struct LanPairing {
    pub status: LanStatus,
    pub pairing_secret: String,
}

#[derive(Clone)]
pub struct LanController {
    app: Router,
    running: Arc<Mutex<Option<Running>>>,
    store: Option<store::Store>,
}

struct Running {
    address: SocketAddr,
    fingerprint: String,
    auth: Arc<AuthState>,
    stop: CancellationToken,
}

struct AuthState {
    authority: String,
    stop: CancellationToken,
    credentials: Mutex<Credentials>,
    /// Where the session is saved so it outlives a restart (`None` in tests).
    store: Option<store::Store>,
}

impl AuthState {
    /// Save the current session (or its absence) for the next start.
    fn save_session(&self, session: Option<([u8; 32], DateTime<Utc>)>) {
        if let Some(store) = &self.store {
            store.update(|saved| saved.set_session(session));
        }
    }
}

struct Credentials {
    pairing_hash: Option<[u8; 32]>,
    pairing_deadline: Instant,
    session_hash: Option<[u8; 32]>,
    session_deadline: Option<Instant>,
    session_expires_at: Option<DateTime<Utc>>,
    attempts: Vec<Instant>,
    connections: CancellationToken,
}

impl LanController {
    pub fn new(app: Router) -> Self {
        Self {
            app,
            running: Arc::new(Mutex::new(None)),
            store: None,
        }
    }

    /// A controller that remembers access across restarts in `path`.
    pub fn with_store(app: Router, path: std::path::PathBuf) -> Self {
        Self {
            store: Some(store::Store::new(path)),
            ..Self::new(app)
        }
    }

    pub async fn status(&self) -> LanStatus {
        let running = self.running.lock().await;
        let Some(active) = running
            .as_ref()
            .filter(|active| !active.stop.is_cancelled())
        else {
            return disabled_status();
        };
        let creds = active.auth.credentials.lock().await;
        LanStatus {
            enabled: true,
            url: Some(format!("https://{}", active.address)),
            certificate_sha256: Some(active.fingerprint.clone()),
            session_expires_at: creds.session_expires_at.map(|date| date.to_rfc3339()),
            suggested_bind_address: suggested_address(),
        }
    }

    pub async fn disable(&self) -> LanStatus {
        if let Some(active) = self.running.lock().await.take() {
            active.stop.cancel();
        }
        // Keep the address, port and certificate for the next enable, but not
        // the sign-in, and do not turn access back on at the next start.
        if let Some(store) = &self.store {
            store.update(|saved| {
                saved.enabled = false;
                saved.set_session(None);
            });
        }
        disabled_status()
    }

    /// Turn access back on as it was when the app last ran: same address,
    /// port and certificate, and the paired browser still signed in. Does
    /// nothing when access was off or nothing was saved.
    pub async fn restore(&self) {
        self.restore_with(false).await;
    }

    async fn restore_with(&self, allow_loopback: bool) {
        let Some(saved) = self.store.as_ref().and_then(store::Store::load) else {
            return;
        };
        if !saved.enabled {
            return;
        }
        match self
            .start(saved.bind_address, allow_loopback, Some(saved.clone()))
            .await
        {
            Ok(_) => tracing::info!("LAN access restored"),
            Err(err) => tracing::warn!(%err, "Could not restore LAN access"),
        }
    }

    async fn enable(&self, address: Ipv4Addr, allow_loopback: bool) -> Result<LanPairing, String> {
        // Reuse the saved port and certificate, never a saved sign-in: an
        // explicit enable always pairs afresh.
        let saved = self
            .store
            .as_ref()
            .and_then(store::Store::load)
            .map(|mut saved| {
                saved.enabled = false;
                saved
            });
        let pairing = self.start(address, allow_loopback, saved).await?;
        pairing.ok_or_else(|| "LAN access did not issue a pairing code.".to_string())
    }

    /// Start the listener. With `saved` for the same address, reuse its port
    /// (when free) and certificate. A saved session is kept only by a
    /// restore (`saved.enabled`); then no pairing code is issued and `None`
    /// is returned in place of a pairing.
    async fn start(
        &self,
        address: Ipv4Addr,
        allow_loopback: bool,
        saved: Option<store::Saved>,
    ) -> Result<Option<LanPairing>, String> {
        if !(address.is_private()
            || is_tailscale(address)
            || allow_loopback && address.is_loopback())
        {
            return Err(
                "Choose this Mac's Tailscale address (100.x) or private IPv4 address (10.x, 172.16–31.x, or 192.168.x)."
                    .into(),
            );
        }
        let mut running = self.running.lock().await;
        if running
            .as_ref()
            .is_some_and(|active| !active.stop.is_cancelled())
        {
            return Err(
                "LAN access is already enabled. Disable it before changing the address.".into(),
            );
        }
        let same_address = saved.filter(|saved| saved.bind_address == address);
        let restoring = same_address.as_ref().is_some_and(|saved| saved.enabled);
        // The saved port keeps the phone's URL the same; if something else
        // took it meanwhile, any free port will do.
        let saved_port = same_address.as_ref().map_or(0, |saved| saved.port);
        let listener = match tokio::net::TcpListener::bind((address, saved_port)).await {
            Ok(listener) => Ok(listener),
            Err(_) if saved_port != 0 => tokio::net::TcpListener::bind((address, 0)).await,
            Err(err) => Err(err),
        }
        .map_err(|e| format!("Cannot bind that local address: {e}"))?;
        let address = listener.local_addr().map_err(|e| e.to_string())?;
        let tls = transport::tls_config(
            address.ip(),
            same_address.as_ref().and_then(store::Saved::cert),
        )?;
        let session = same_address
            .as_ref()
            .filter(|_| restoring)
            .and_then(store::Saved::session);
        let secret = (!restoring).then(random_secret);
        let stop = CancellationToken::new();
        let auth = Arc::new(AuthState {
            authority: address.to_string(),
            stop: stop.clone(),
            credentials: Mutex::new(Credentials {
                pairing_hash: secret.as_deref().map(hash),
                pairing_deadline: Instant::now() + PAIRING_TTL,
                session_hash: session.map(|(hash, _)| hash),
                session_deadline: session.map(|(_, expires)| {
                    let left = (expires - Utc::now()).to_std().unwrap_or_default();
                    Instant::now() + left
                }),
                session_expires_at: session.map(|(_, expires)| expires),
                attempts: vec![],
                connections: stop.child_token(),
            }),
            store: self.store.clone(),
        });
        if let Some(store) = &self.store {
            let mut next = store::Saved {
                enabled: true,
                bind_address: match address.ip() {
                    std::net::IpAddr::V4(ip) => ip,
                    std::net::IpAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
                },
                port: address.port(),
                cert_der: String::new(),
                key_der: String::new(),
                session_hash: None,
                session_expires_at: None,
            };
            next.set_cert(&tls.cert_der, &tls.key_der);
            next.set_session(session);
            store.save(&next);
        }
        let app = self
            .app
            .clone()
            .layer(middleware::from_fn_with_state(auth.clone(), auth::gate));
        transport::spawn(listener, tls.config, app, auth.clone());
        let status = LanStatus {
            enabled: true,
            url: Some(format!("https://{address}")),
            certificate_sha256: Some(tls.fingerprint.clone()),
            session_expires_at: session.map(|(_, expires)| expires.to_rfc3339()),
            suggested_bind_address: suggested_address(),
        };
        *running = Some(Running {
            address,
            fingerprint: tls.fingerprint,
            auth,
            stop,
        });
        Ok(secret.map(|pairing_secret| LanPairing {
            status,
            pairing_secret,
        }))
    }

    async fn rotate(&self) -> Result<LanPairing, String> {
        let running = self.running.lock().await;
        let active = running
            .as_ref()
            .filter(|active| !active.stop.is_cancelled())
            .ok_or("Enable LAN access first.")?;
        let secret = random_secret();
        let mut creds = active.auth.credentials.lock().await;
        creds.connections.cancel();
        creds.connections = active.stop.child_token();
        creds.pairing_hash = Some(hash(&secret));
        creds.pairing_deadline = Instant::now() + PAIRING_TTL;
        creds.session_hash = None;
        creds.session_deadline = None;
        creds.session_expires_at = None;
        creds.attempts.clear();
        drop(creds);
        active.auth.save_session(None);
        Ok(LanPairing {
            status: LanStatus {
                enabled: true,
                url: Some(format!("https://{}", active.address)),
                certificate_sha256: Some(active.fingerprint.clone()),
                session_expires_at: None,
                suggested_bind_address: suggested_address(),
            },
            pairing_secret: secret,
        })
    }
}

fn disabled_status() -> LanStatus {
    LanStatus {
        enabled: false,
        url: None,
        certificate_sha256: None,
        session_expires_at: None,
        suggested_bind_address: suggested_address(),
    }
}

/// Tailscale gives each device an address in 100.64.0.0/10.
pub(crate) fn is_tailscale(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..128).contains(&b)
}

/// Which peers may connect to a listener bound to `bound`. On a Tailscale
/// address only other tailnet devices are accepted: macOS delivers packets
/// for any local address on every interface, so a device on the same Wi-Fi
/// could otherwise reach the listener by routing to the 100.x address.
pub(crate) fn peer_allowed(bound: std::net::IpAddr, peer: std::net::IpAddr) -> bool {
    match (bound, peer) {
        (std::net::IpAddr::V4(bound), std::net::IpAddr::V4(peer)) if is_tailscale(bound) => {
            is_tailscale(peer)
        }
        (std::net::IpAddr::V4(bound), _) if is_tailscale(bound) => false,
        _ => true,
    }
}

/// Prefer the Tailscale address: the traffic is encrypted end to end and only
/// the owner's own devices can reach it. Fall back to the LAN address.
fn suggested_address() -> Option<String> {
    // Connecting a UDP socket only picks a route; no datagram is sent.
    // 100.100.100.100 is Tailscale's own resolver, reachable only over the tailnet.
    let local_route = |target: Ipv4Addr| -> Option<Ipv4Addr> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        socket.connect((target, 53)).ok()?;
        match socket.local_addr().ok()?.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            std::net::IpAddr::V6(_) => None,
        }
    };
    if let Some(ip) = local_route(Ipv4Addr::new(100, 100, 100, 100)).filter(|ip| is_tailscale(*ip))
    {
        return Some(ip.to_string());
    }
    local_route(Ipv4Addr::new(192, 0, 2, 1))
        .filter(|ip| ip.is_private())
        .map(|ip| ip.to_string())
}

fn random_secret() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
fn hash(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}
fn same_hash(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |diff, (a, b)| diff | (a ^ b)) == 0
}

pub fn control_routes(controller: LanController) -> Router {
    Router::new()
        .route("/api/lan", get(status))
        .route("/api/lan/enable", post(enable))
        .route("/api/lan/disable", post(disable))
        .route("/api/lan/rotate", post(rotate))
        .layer(middleware::from_fn(local_only))
        .with_state(controller)
}

async fn local_only(
    request: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    let is_local_peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|peer| peer.0.ip().is_loopback());
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<axum::http::uri::Authority>().ok());
    let local_host = host.as_ref().is_some_and(|host| {
        host.host() == "localhost"
            || host
                .host()
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    let origin_ok = request
        .headers()
        .get(header::ORIGIN)
        .map(|value| {
            value.to_str().is_ok_and(|origin| {
                host.as_ref()
                    .is_some_and(|host| origin == format!("http://{host}"))
            })
        })
        .unwrap_or(true);
    if !is_local_peer || !local_host || !origin_ok {
        return auth::error(
            StatusCode::FORBIDDEN,
            "LAN settings are available only on this Mac.",
        );
    }
    next.run(request).await
}

async fn status(State(controller): State<LanController>) -> Json<LanStatus> {
    Json(controller.status().await)
}
async fn enable(
    State(controller): State<LanController>,
    Json(request): Json<LanEnableRequest>,
) -> Result<Json<LanPairing>, (StatusCode, String)> {
    let ip = request.bind_address.parse::<Ipv4Addr>().map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "A Tailscale or private IPv4 address is required.".into(),
        )
    })?;
    controller
        .enable(ip, false)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}
async fn disable(State(controller): State<LanController>) -> Json<LanStatus> {
    Json(controller.disable().await)
}
async fn rotate(
    State(controller): State<LanController>,
) -> Result<Json<LanPairing>, (StatusCode, String)> {
    controller
        .rotate()
        .await
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}
