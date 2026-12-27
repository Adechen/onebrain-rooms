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
    /// This Mac's Tailscale HTTPS name (`https://<name>.ts.net`), accepted
    /// besides the address above when `tailscale serve` proxies to it. A
    /// trusted certificate there is what phone push notifications need.
    pub tailscale_https_url: Option<String>,
    /// What `tailscale serve` should proxy to (`127.0.0.1:<port>`): the
    /// Tailscale app on macOS cannot reach this Mac's own 100.x address, so
    /// the same access also listens on loopback for it.
    pub tailscale_serve_target: Option<String>,
    /// Why that loopback listener is not running, when it should be.
    pub tailscale_serve_error: Option<String>,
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
    /// Tests: the Tailscale name to use instead of asking Tailscale.
    #[cfg(test)]
    tailscale_name: Option<String>,
}

struct Running {
    address: SocketAddr,
    fingerprint: String,
    auth: Arc<AuthState>,
    stop: CancellationToken,
}

struct AuthState {
    authority: String,
    /// Other names this access answers to: the Mac's own Tailscale HTTPS
    /// name, reached through `tailscale serve` on port 443.
    aliases: Vec<String>,
    /// The loopback address `tailscale serve` proxies to, when listening.
    serve_target: Option<SocketAddr>,
    /// Why it is not listening although there is a Tailscale name.
    serve_error: Option<String>,
    stop: CancellationToken,
    credentials: Mutex<Credentials>,
    /// Where the session is saved so it outlives a restart (`None` in tests).
    store: Option<store::Store>,
    /// What this access instance saved at start: rebuilt from when a revoke
    /// had to delete the file and a browser pairs again.
    saved_base: Option<store::Saved>,
}

impl AuthState {
    /// Save a new session for the next start. Call with the credentials
    /// lock held, so saves land in the order the sessions changed.
    async fn save_session(&self, session: ([u8; 32], DateTime<Utc>)) {
        if let Some(store) = &self.store
            && let Err(err) = store
                .update(&self.stop, self.saved_base.clone(), move |saved| {
                    saved.set_session(Some(session))
                })
                .await
        {
            // Only costs a re-pair after the next restart.
            tracing::warn!(?err, "Could not save the LAN session");
        }
    }

    /// Forget the saved session. Call with the credentials lock held.
    async fn forget_session(&self) -> Result<(), String> {
        match &self.store {
            Some(store) => store.revoke(|saved| saved.set_session(None)).await,
            None => Ok(()),
        }
    }
}

/// How often an expiry timer also checks the wall clock: `Instant` (and so
/// `tokio::time::sleep`) pauses while the Mac sleeps, so a session whose date
/// passed during sleep would otherwise keep its open connections longer.
#[cfg(not(test))]
const EXPIRY_CHECK: Duration = Duration::from_secs(30);
#[cfg(test)]
const EXPIRY_CHECK: Duration = Duration::from_millis(50);

/// End a session when it expires, closing the connections it opened, unless
/// it was replaced or revoked by then. It expires when `after` has run on the
/// monotonic clock or its wall-clock date (`session_expires_at`) has passed,
/// whichever comes first.
fn expire_session_after(auth: Arc<AuthState>, session_hash: [u8; 32], after: Duration) {
    tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + after;
        loop {
            let wait = deadline
                .saturating_duration_since(tokio::time::Instant::now())
                .min(EXPIRY_CHECK);
            tokio::select! {
                _ = auth.stop.cancelled() => return,
                _ = tokio::time::sleep(wait) => {}
            }
            let mut creds = auth.credentials.lock().await;
            if creds.session_hash != Some(session_hash) {
                return;
            }
            let due = tokio::time::Instant::now() >= deadline
                || creds
                    .session_expires_at
                    .is_none_or(|expires| expires <= Utc::now());
            if due {
                creds.session_hash = None;
                creds.session_deadline = None;
                creds.session_expires_at = None;
                creds.connections.cancel();
                creds.connections = auth.stop.child_token();
                return;
            }
        }
    });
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartMode {
    /// The user turned access on: pair afresh.
    Enable,
    /// The app started: bring back what was on, sign-in included.
    Restore,
}

impl LanController {
    pub fn new(app: Router) -> Self {
        Self {
            app,
            running: Arc::new(Mutex::new(None)),
            store: None,
            #[cfg(test)]
            tailscale_name: None,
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
            tailscale_https_url: tailscale_https_url(&active.auth),
            tailscale_serve_target: tailscale_serve_target(&active.auth),
            tailscale_serve_error: active.auth.serve_error.clone(),
        }
    }

    /// The tag of the browser signed in right now, `None` when access is off
    /// or nobody is paired (or the sign-in expired).
    pub async fn session_tag(&self) -> Option<String> {
        let running = self.running.lock().await;
        let active = running
            .as_ref()
            .filter(|active| !active.stop.is_cancelled())?;
        let creds = active.auth.credentials.lock().await;
        let valid = creds
            .session_expires_at
            .is_some_and(|expires| expires > Utc::now())
            && creds
                .session_deadline
                .is_some_and(|deadline| deadline > Instant::now());
        creds
            .session_hash
            .as_ref()
            .filter(|_| valid)
            .map(push_session_tag)
    }

    /// Let Web Push check, before each send, that a phone's pairing holds.
    pub fn register_push_session_source(&self) {
        let controller = self.clone();
        services::services::web_push::set_lan_session_source(Arc::new(move || {
            let controller = controller.clone();
            Box::pin(async move { controller.session_tag().await })
        }));
    }

    /// Stop access now. Keep the address, port and certificate for the next
    /// enable, but not the sign-in, and do not turn access back on at the
    /// next start. Err when that could not be recorded (access is off anyway).
    pub async fn disable(&self) -> Result<LanStatus, String> {
        let mut running = self.running.lock().await;
        if let Some(active) = running.take() {
            active.stop.cancel();
        }
        if let Some(store) = &self.store {
            store
                .revoke(|saved| {
                    saved.enabled = false;
                    saved.set_session(None);
                })
                .await?;
        }
        Ok(disabled_status())
    }

    /// Turn access back on as it was when the app last ran: same address,
    /// port and certificate, and the paired browser still signed in. Does
    /// nothing when access was off or nothing was saved.
    pub async fn restore(&self) {
        self.restore_with(false).await;
    }

    async fn restore_with(&self, allow_loopback: bool) {
        match self.start(None, allow_loopback, StartMode::Restore).await {
            Ok(_) => {}
            Err(err) => tracing::warn!(%err, "Could not restore LAN access"),
        }
    }

    async fn enable(&self, address: Ipv4Addr, allow_loopback: bool) -> Result<LanPairing, String> {
        self.start(Some(address), allow_loopback, StartMode::Enable)
            .await?
            .ok_or_else(|| "LAN access did not issue a pairing code.".to_string())
    }

    /// Start the listener. The saved state is read under the listener lock,
    /// so a restore cannot race a disable. For the saved address, reuse its
    /// port (when free) and certificate. A restore brings back the saved
    /// session, issues no pairing code and returns `None`; it does nothing
    /// unless access was on.
    async fn start(
        &self,
        requested: Option<Ipv4Addr>,
        allow_loopback: bool,
        mode: StartMode,
    ) -> Result<Option<LanPairing>, String> {
        let mut running = self.running.lock().await;
        if running
            .as_ref()
            .is_some_and(|active| !active.stop.is_cancelled())
        {
            return match mode {
                StartMode::Restore => Ok(None),
                StartMode::Enable => Err(
                    "LAN access is already enabled. Disable it before changing the address.".into(),
                ),
            };
        }
        let saved = match &self.store {
            Some(store) => match store.load().await {
                Ok(saved) => saved,
                // Restore nothing from a state that cannot be read; a fresh
                // enable starts over and replaces it.
                Err(err) if mode == StartMode::Restore => {
                    return Err(format!("Cannot read the saved LAN access state: {err}"));
                }
                Err(err) => {
                    tracing::warn!(?err, "Ignoring unreadable saved LAN access state");
                    None
                }
            },
            None => None,
        };
        let address = match (mode, requested) {
            (StartMode::Enable, Some(address)) => address,
            (StartMode::Restore, _) => match saved.as_ref().filter(|saved| saved.enabled) {
                Some(saved) => saved.bind_address,
                None => return Ok(None),
            },
            (StartMode::Enable, None) => return Err("An address is required.".into()),
        };
        if !(address.is_private()
            || is_tailscale(address)
            || allow_loopback && address.is_loopback())
        {
            return Err(
                "Choose this Mac's Tailscale address (100.x) or private IPv4 address (10.x, 172.16–31.x, or 192.168.x)."
                    .into(),
            );
        }
        let same_address = saved.filter(|saved| saved.bind_address == address);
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
            .filter(|_| mode == StartMode::Restore)
            .and_then(store::Saved::session);
        let secret = (mode == StartMode::Enable).then(random_secret);
        let stop = CancellationToken::new();
        let session_left = session
            .map(|(hash, expires)| (hash, (expires - Utc::now()).to_std().unwrap_or_default()));
        let aliases: Vec<String> = self
            .tailscale_name(address.ip())
            .await
            .into_iter()
            .collect();
        // `tailscale serve` reaches the access through loopback (see
        // `LanStatus::tailscale_serve_target`), on a port kept across
        // restarts so the command the user ran keeps working. A restore never
        // moves it: serve would then point at whatever took the old port.
        let saved_serve_port = same_address.as_ref().and_then(|saved| saved.serve_port);
        let (serve_listener, serve_error) = if aliases.is_empty() {
            (None, None)
        } else {
            bind_serve_listener(saved_serve_port, address.port(), mode).await
        };
        let serve_target = serve_listener
            .as_ref()
            .and_then(|listener| listener.local_addr().ok());
        let saved_base = self.store.as_ref().map(|_| {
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
                // A port that could not be had this time is still the one
                // the user's serve command points at.
                serve_port: serve_target
                    .map(|target| target.port())
                    .or(saved_serve_port),
            };
            next.set_cert(&tls.cert_der, &tls.key_der);
            next.set_session(session);
            next
        });
        let auth = Arc::new(AuthState {
            saved_base: saved_base.clone(),
            authority: address.to_string(),
            aliases,
            serve_target,
            serve_error,
            stop: stop.clone(),
            credentials: Mutex::new(Credentials {
                pairing_hash: secret.as_deref().map(hash),
                pairing_deadline: Instant::now() + PAIRING_TTL,
                session_hash: session.map(|(hash, _)| hash),
                session_deadline: session_left.map(|(_, left)| Instant::now() + left),
                session_expires_at: session.map(|(_, expires)| expires),
                attempts: vec![],
                connections: stop.child_token(),
            }),
            store: self.store.clone(),
        });
        if let Some((hash, left)) = session_left {
            expire_session_after(auth.clone(), hash, left);
        }
        if let (Some(store), Some(next)) = (&self.store, saved_base)
            && let Err(err) = store.save(next).await
        {
            // Access works; it just will not come back after a restart.
            tracing::warn!(?err, "Could not save LAN access state");
        }
        let app = self
            .app
            .clone()
            .layer(middleware::from_fn_with_state(auth.clone(), auth::gate));
        if let Some(serve_listener) = serve_listener {
            // Only `tailscale serve` should come in here, with the Mac's
            // Tailscale name as the host.
            let serve_app = app.clone().layer(middleware::from_fn_with_state(
                auth.clone(),
                auth::alias_host_only,
            ));
            transport::spawn(serve_listener, tls.config.clone(), serve_app, auth.clone());
        }
        transport::spawn(listener, tls.config, app, auth.clone());
        let status = LanStatus {
            enabled: true,
            url: Some(format!("https://{address}")),
            certificate_sha256: Some(tls.fingerprint.clone()),
            session_expires_at: session.map(|(_, expires)| expires.to_rfc3339()),
            suggested_bind_address: suggested_address(),
            tailscale_https_url: tailscale_https_url(&auth),
            tailscale_serve_target: tailscale_serve_target(&auth),
            tailscale_serve_error: auth.serve_error.clone(),
        };
        *running = Some(Running {
            address,
            fingerprint: tls.fingerprint,
            auth,
            stop,
        });
        if mode == StartMode::Restore {
            tracing::info!("LAN access restored");
        }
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
        active.auth.forget_session().await?;
        drop(creds);
        Ok(LanPairing {
            status: LanStatus {
                enabled: true,
                url: Some(format!("https://{}", active.address)),
                certificate_sha256: Some(active.fingerprint.clone()),
                session_expires_at: None,
                suggested_bind_address: suggested_address(),
                tailscale_https_url: tailscale_https_url(&active.auth),
                tailscale_serve_target: tailscale_serve_target(&active.auth),
                tailscale_serve_error: active.auth.serve_error.clone(),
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
        tailscale_https_url: None,
        tailscale_serve_target: None,
        tailscale_serve_error: None,
    }
}

fn tailscale_serve_target(auth: &AuthState) -> Option<String> {
    auth.serve_target.map(|target| target.to_string())
}

fn tailscale_https_url(auth: &AuthState) -> Option<String> {
    auth.aliases.first().map(|name| format!("https://{name}"))
}

/// Whether `name` is a plain `*.ts.net` host name, safe to compare with a
/// Host header and to put in an origin.
fn valid_ts_net_name(name: &str) -> bool {
    name.len() <= 253
        && name.ends_with(".ts.net")
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Listen on loopback for `tailscale serve`: on the saved port, or, the
/// first time, on the access's own port number when free (any port if not).
/// When the user turns access on, a saved port someone else took is replaced
/// (the settings page shows the new command); a restore at start keeps it
/// and reports the error instead.
async fn bind_serve_listener(
    saved: Option<u16>,
    access_port: u16,
    mode: StartMode,
) -> (Option<tokio::net::TcpListener>, Option<String>) {
    let bind = |port: u16| tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port));
    let first = saved.unwrap_or(access_port);
    match bind(first).await {
        Ok(listener) => (Some(listener), None),
        Err(err) if saved.is_some() && mode == StartMode::Restore => {
            tracing::warn!(%err, port = first, "The tailscale serve port is taken");
            (
                None,
                Some(format!(
                    "Port {first} on this Mac, which tailscale serve forwards to, is used by another program. Run `tailscale serve reset`, then turn remote access off and on again and run the new command."
                )),
            )
        }
        Err(_) => match bind(0).await {
            Ok(listener) => (Some(listener), None),
            Err(err) => (
                None,
                Some(format!("Could not listen for tailscale serve: {err}")),
            ),
        },
    }
}

impl LanController {
    /// This Mac's Tailscale name, when access is bound to its Tailscale address.
    async fn tailscale_name(&self, ip: std::net::IpAddr) -> Option<String> {
        #[cfg(test)]
        if self.tailscale_name.is_some() {
            return self.tailscale_name.clone();
        }
        match ip {
            std::net::IpAddr::V4(ip) if is_tailscale(ip) => tailscale_dns_name().await,
            _ => None,
        }
    }
}

/// This Mac's MagicDNS name, from `tailscale status --json` (`Self.DNSName`),
/// or `None` when Tailscale is not installed, not running, or has no name.
async fn tailscale_dns_name() -> Option<String> {
    const CANDIDATES: [&str; 4] = [
        "tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/opt/homebrew/bin/tailscale",
        "/usr/local/bin/tailscale",
    ];
    for program in CANDIDATES {
        let run = tokio::process::Command::new(program)
            .args(["status", "--json"])
            .kill_on_drop(true)
            .output();
        let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(5), run).await else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let name = serde_json::from_slice::<serde_json::Value>(&output.stdout)
            .ok()?
            .get("Self")?
            .get("DNSName")?
            .as_str()?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        return valid_ts_net_name(&name).then_some(name);
    }
    None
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
/// A LAN sign-in as push subscriptions record it: derived from the stored
/// session hash, so it changes when the phone is paired again.
fn push_session_tag(session_hash: &[u8; 32]) -> String {
    let mut digest = Sha256::new();
    digest.update(b"onebrain-web-push-session:");
    digest.update(session_hash);
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The LAN sign-in a request came in on (see [`push_session_tag`]).
#[derive(Clone, Debug)]
pub struct LanSession(pub String);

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

/// A request made on this Mac itself (the desktop app or a local browser),
/// not over LAN access: a loopback peer, a loopback `Host` (so not
/// `tailscale serve`, which also connects from loopback) and, when sent, an
/// `Origin` matching that host.
pub(crate) fn is_local_request(request: &axum::extract::Request) -> bool {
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
    is_local_peer && local_host && origin_ok
}

async fn local_only(
    request: axum::extract::Request,
    next: middleware::Next,
) -> axum::response::Response {
    if !is_local_request(&request) {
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
async fn disable(
    State(controller): State<LanController>,
) -> Result<Json<LanStatus>, (StatusCode, String)> {
    controller
        .disable()
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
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
