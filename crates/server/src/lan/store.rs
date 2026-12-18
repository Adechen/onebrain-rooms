//! What survives a restart of the app, so a paired phone keeps its address,
//! its trusted certificate and its sign-in: the address and port, the
//! certificate and key, and the hash of the current session (never the
//! session itself). Kept in one file readable only by this user.
//!
//! Each operation runs whole in one blocking task under the store's lock,
//! so writes land one after another, and callers persist while holding the
//! lock that guards the state they save (credentials or the listener).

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
    /// The loopback port `tailscale serve` proxies to. Kept, so the serve
    /// command the user ran keeps working across restarts.
    #[serde(default)]
    pub serve_port: Option<u16>,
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
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    /// Held by the blocking task that does the file work, from its first
    /// read to its last write or delete, so changes from the settings page,
    /// pairing and sign-out land one after another, even when the caller
    /// stops waiting (its task is cancelled) halfway.
    lock: std::sync::Mutex<()>,
    /// Tests: make every save fail, as a full or broken disk would.
    #[cfg(test)]
    fail_writes: std::sync::atomic::AtomicBool,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                path,
                lock: std::sync::Mutex::new(()),
                #[cfg(test)]
                fail_writes: Default::default(),
            }),
        }
    }

    #[cfg(test)]
    pub fn fail_writes(&self) {
        self.inner
            .fail_writes
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Run one whole operation off the async workers, under the lock.
    async fn run<T: Send + 'static>(
        &self,
        op: impl FnOnce(&Inner) -> T + Send + 'static,
    ) -> Result<T, tokio::task::JoinError> {
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let _guard = inner.lock.lock().unwrap_or_else(|e| e.into_inner());
            op(&inner)
        })
        .await
    }

    /// The saved state; `Ok(None)` only when there is no file. A file that
    /// cannot be read or parsed is an error, never "nothing saved".
    pub async fn load(&self) -> std::io::Result<Option<Saved>> {
        self.run(Inner::read).await.map_err(std::io::Error::other)?
    }

    /// Replace the saved state.
    pub async fn save(&self, saved: Saved) -> std::io::Result<()> {
        self.run(move |inner| inner.write(&saved))
            .await
            .map_err(std::io::Error::other)?
    }

    /// Change the saved state; with no file, start from `base` (the state
    /// this access instance started with), so a pairing after a revoke had
    /// to delete the file still comes back after a restart. `live` is
    /// checked under the lock: once it is cancelled (access was turned off
    /// or restarted) the change is dropped, so a late writer cannot undo a
    /// disable.
    pub async fn update(
        &self,
        live: &tokio_util::sync::CancellationToken,
        base: Option<Saved>,
        change: impl FnOnce(&mut Saved) + Send + 'static,
    ) -> std::io::Result<()> {
        let live = live.clone();
        self.run(move |inner| {
            if live.is_cancelled() {
                return Ok(());
            }
            let Some(mut saved) = inner.read()?.or(base) else {
                return Ok(());
            };
            change(&mut saved);
            inner.write(&saved)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    /// Apply a change that takes access away (sign-out, reset, disable). If
    /// the file cannot be read or rewritten, delete it instead, so the next
    /// start restores nothing; only if that fails too is it an error.
    pub async fn revoke(
        &self,
        change: impl FnOnce(&mut Saved) + Send + 'static,
    ) -> Result<(), String> {
        self.run(move |inner| {
            let result = match inner.read() {
                Ok(Some(mut saved)) => {
                    change(&mut saved);
                    inner.write(&saved)
                }
                Ok(None) => Ok(()),
                Err(err) => Err(err),
            };
            let Err(err) = result else {
                return Ok(());
            };
            tracing::warn!(
                ?err,
                "Could not save revoked LAN access; removing the saved state"
            );
            match std::fs::remove_file(&inner.path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err(format!(
                    "Access was revoked now, but the saved LAN state could not be updated or removed ({err}); delete {} before restarting.",
                    inner.path.display()
                )),
            }
        })
        .await
        .map_err(|e| format!("Could not record revoked LAN access: {e}"))?
    }
}

impl Inner {
    fn read(&self) -> std::io::Result<Option<Saved>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write(&self, saved: &Saved) -> std::io::Result<()> {
        #[cfg(test)]
        if self.fail_writes.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::other("writes fail in this test"));
        }
        let bytes = serde_json::to_vec_pretty(saved).map_err(std::io::Error::other)?;
        write_private(&self.path, &bytes)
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
