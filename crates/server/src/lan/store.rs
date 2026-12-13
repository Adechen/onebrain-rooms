//! What survives a restart of the app, so a paired phone keeps its address,
//! its trusted certificate and its sign-in: the address and port, the
//! certificate and key, and the hash of the current session (never the
//! session itself). Kept in one file readable only by this user.
//!
//! Callers persist while holding the lock that guards the state they save
//! (credentials or the running listener), so writes land in the order the
//! changes happened; the file work itself runs off the async workers.

use std::{
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// No `Debug`: it holds the TLS private key and must never reach a log.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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

#[derive(Clone)]
pub(super) struct Store {
    path: Arc<PathBuf>,
    /// Tests: make every save fail, as a full or broken disk would.
    #[cfg(test)]
    fail_writes: Arc<std::sync::atomic::AtomicBool>,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path: Arc::new(path),
            #[cfg(test)]
            fail_writes: Default::default(),
        }
    }

    #[cfg(test)]
    pub fn fail_writes(&self) {
        self.fail_writes
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The saved state. A missing, unreadable or malformed file is `None`:
    /// nothing is restored from a state that cannot be read.
    pub async fn load(&self) -> Option<Saved> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let text = std::fs::read_to_string(&*path).ok()?;
            serde_json::from_str(&text).ok()
        })
        .await
        .ok()
        .flatten()
    }

    pub async fn save(&self, saved: Saved) -> std::io::Result<()> {
        #[cfg(test)]
        if self.fail_writes.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::other("writes fail in this test"));
        }
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let bytes = serde_json::to_vec_pretty(&saved).map_err(std::io::Error::other)?;
            write_private(&path, &bytes)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    /// Change the saved state, if there is one.
    pub async fn update(&self, change: impl FnOnce(&mut Saved)) -> std::io::Result<()> {
        match self.load().await {
            Some(mut saved) => {
                change(&mut saved);
                self.save(saved).await
            }
            None => Ok(()),
        }
    }

    /// Apply a change that takes access away (sign-out, reset, disable). If
    /// it cannot be written, delete the file instead, so the next start
    /// restores nothing; only if that fails too is it an error.
    pub async fn revoke(&self, change: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let Err(err) = self.update(change).await else {
            return Ok(());
        };
        tracing::warn!(
            ?err,
            "Could not save revoked LAN access; removing the saved state"
        );
        let path = self.path.clone();
        match tokio::task::spawn_blocking(move || std::fs::remove_file(&*path)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(format!(
                "Access was revoked now, but the saved LAN state could not be updated or removed ({err}); delete {} before restarting.",
                self.path.display()
            )),
        }
    }
}

/// Write via a uniquely named temporary file created with mode 0600, then
/// rename over, so a reader never sees a half-written file.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let tmp = path.with_extension(format!("tmp-{}", super::random_secret()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
