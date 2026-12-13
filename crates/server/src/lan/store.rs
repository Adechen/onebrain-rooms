//! What survives a restart of the app, so a paired phone keeps its address,
//! its trusted certificate and its sign-in: the address and port, the
//! certificate and key, and the hash of the current session (never the
//! session itself). Kept in one file readable only by this user.

use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Saved {
    /// Whether access was on when the app last ran; it is turned back on at start.
    pub enabled: bool,
    pub bind_address: Ipv4Addr,
    pub port: u16,
    pub cert_der: String,
    pub key_der: String,
    pub session_hash: Option<String>,
    pub session_expires_at: Option<DateTime<Utc>>,
}

impl Saved {
    pub fn cert(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        let b64 = base64::engine::general_purpose::STANDARD;
        Some((
            b64.decode(&self.cert_der).ok()?,
            b64.decode(&self.key_der).ok()?,
        ))
    }

    pub fn set_cert(&mut self, cert: &[u8], key: &[u8]) {
        let b64 = base64::engine::general_purpose::STANDARD;
        self.cert_der = b64.encode(cert);
        self.key_der = b64.encode(key);
    }

    /// The saved session, if it has not expired.
    pub fn session(&self) -> Option<([u8; 32], DateTime<Utc>)> {
        let expires = self.session_expires_at.filter(|at| *at > Utc::now())?;
        let hex = self.session_hash.as_deref()?;
        let mut hash = [0u8; 32];
        if hex.len() != 64 {
            return None;
        }
        for (i, byte) in hash.iter_mut().enumerate() {
            *byte = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
        }
        Some((hash, expires))
    }

    pub fn set_session(&mut self, session: Option<([u8; 32], DateTime<Utc>)>) {
        self.session_hash =
            session.map(|(hash, _)| hash.iter().map(|b| format!("{b:02x}")).collect());
        self.session_expires_at = session.map(|(_, at)| at);
    }
}

#[derive(Debug, Clone)]
pub(super) struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> Option<Saved> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, saved: &Saved) {
        if let Err(err) = write_private(
            &self.path,
            &serde_json::to_vec_pretty(saved).unwrap_or_default(),
        ) {
            tracing::warn!(?err, "Could not save LAN access state");
        }
    }

    /// Change the saved state, if there is one.
    pub fn update(&self, change: impl FnOnce(&mut Saved)) {
        if let Some(mut saved) = self.load() {
            change(&mut saved);
            self.save(&saved);
        }
    }
}

/// Write via a temporary file created with mode 0600, then rename over.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}
