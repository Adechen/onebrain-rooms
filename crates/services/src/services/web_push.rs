//! Web Push to the user's phone or browser, for inbox items that need them:
//! approvals, failed runs, workflow questions, and agent replies addressed to
//! the user.
//!
//! The browser's push service only accepts a payload encrypted for the
//! subscription (RFC 8291, `aes128gcm`) and signed by this server's VAPID key
//! (RFC 8292). Both are done here; the key and the subscriptions live in
//! `web_push.json` next to the app's config, readable only by the user.

use std::{
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, OnceLock},
};

use aes_gcm::{
    Aes128Gcm, KeyInit,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hkdf::Hkdf;
use p256::{
    PublicKey, SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::sec1::ToEncodedPoint,
};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use thiserror::Error;
use ts_rs::TS;

#[derive(Debug, Error)]
pub enum WebPushError {
    #[error("invalid subscription: {0}")]
    InvalidSubscription(&'static str),
    #[error("push storage: {0}")]
    Storage(String),
    #[error("encryption failed")]
    Encryption,
    #[error("push service: {0}")]
    Send(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
pub struct PushSubscriptionKeys {
    pub p256dh: String,
    pub auth: String,
}

/// What `PushSubscription.toJSON()` gives in the browser.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
pub struct PushSubscriptionInput {
    pub endpoint: String,
    pub keys: PushSubscriptionKeys,
}

/// Where a subscription was made.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SubscriptionOrigin {
    /// In a browser on the Mac itself.
    Mac,
    /// From a paired device, signed in with this LAN session tag (see
    /// [`set_lan_session_source`]).
    Lan { session: String },
}

/// A subscription as stored: what the browser gave, and where it was made.
/// A phone's subscription lives only as long as its pairing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct StoredSubscription {
    #[serde(flatten)]
    subscription: PushSubscriptionInput,
    /// `None` only in a store written before origins were recorded: such a
    /// subscription cannot be told apart from a phone's, so it is dropped
    /// and the browser has to subscribe again (the VAPID key is kept).
    #[serde(default)]
    origin: Option<SubscriptionOrigin>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    /// The VAPID private key, base64url of the 32-byte scalar.
    vapid_private_key: Option<String>,
    subscriptions: Vec<StoredSubscription>,
}

/// Where the LAN session signed in right now comes from, as a tag: `None`
/// when LAN access is off or nobody is paired.
pub type LanSessionSource =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<String>> + Send>> + Send + Sync>;

static LAN_SESSION: OnceLock<LanSessionSource> = OnceLock::new();

/// Set once by the server, which knows the LAN pairing.
pub fn set_lan_session_source(source: LanSessionSource) {
    let _ = LAN_SESSION.set(source);
}

async fn current_lan_session() -> Option<String> {
    match LAN_SESSION.get() {
        Some(source) => source().await,
        None => None,
    }
}

fn store_path() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!(
            "onebrain-test-web-push-{}.json",
            std::process::id()
        ));
    }
    utils::assets::asset_dir().join("web_push.json")
}

static STORE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The store, or a fresh one when there is none yet. A store that cannot be
/// read is an error, so it is never overwritten (and its key never replaced).
fn read_store() -> Result<Store, WebPushError> {
    match std::fs::read(store_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| WebPushError::Storage(format!("web_push.json is unreadable: {e}"))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(err) => Err(WebPushError::Storage(err.to_string())),
    }
}

fn write_store(store: &Store) -> Result<(), WebPushError> {
    let path = store_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| WebPushError::Storage(e.to_string()))?;
    }
    let bytes =
        serde_json::to_vec_pretty(store).map_err(|e| WebPushError::Storage(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    let storage = |e: std::io::Error| WebPushError::Storage(e.to_string());
    // Readable only by the user from the moment it exists: it holds the
    // VAPID private key.
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).map_err(storage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(storage)?;
    }
    use std::io::Write;
    file.write_all(&bytes).map_err(storage)?;
    file.sync_all().map_err(storage)?;
    drop(file);
    std::fs::rename(&tmp, &path).map_err(storage)
}

/// This server's VAPID key, made on first use.
fn vapid_key(store: &mut Store) -> Result<(SecretKey, bool), WebPushError> {
    if let Some(key) = store
        .vapid_private_key
        .as_deref()
        .and_then(|raw| B64.decode(raw).ok())
        .and_then(|bytes| SecretKey::from_slice(&bytes).ok())
    {
        return Ok((key, false));
    }
    let key = SecretKey::random(&mut OsRng);
    store.vapid_private_key = Some(B64.encode(key.to_bytes()));
    Ok((key, true))
}

fn public_key_b64(key: &SecretKey) -> String {
    B64.encode(key.public_key().to_encoded_point(false).as_bytes())
}

/// The VAPID public key the browser subscribes with (`applicationServerKey`).
pub async fn public_key() -> Result<String, WebPushError> {
    let _guard = STORE_LOCK.lock().await;
    let mut store = read_store()?;
    let (key, created) = vapid_key(&mut store)?;
    if created {
        write_store(&store)?;
    }
    Ok(public_key_b64(&key))
}

/// The browsers' push services. Only these are posted to, so a subscription
/// cannot point this server at an address of its choosing.
const PUSH_SERVICE_SUFFIXES: &[&str] = &[
    // Safari and every browser on iOS.
    "push.apple.com",
    // Chrome, Edge on Android, and other Chromium browsers.
    "fcm.googleapis.com",
    // Firefox.
    "push.services.mozilla.com",
    // Edge on Windows.
    "notify.windows.com",
];

fn push_service_endpoint(endpoint: &str) -> Result<reqwest::Url, WebPushError> {
    let invalid = WebPushError::InvalidSubscription("endpoint is not a known push service");
    if endpoint.len() > 2048 {
        return Err(WebPushError::InvalidSubscription("endpoint is too long"));
    }
    let url = reqwest::Url::parse(endpoint).map_err(|_| invalid)?;
    let known = || WebPushError::InvalidSubscription("endpoint is not a known push service");
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some_and(|port| port != 443)
    {
        return Err(known());
    }
    let Some(url::Host::Domain(host)) = url.host() else {
        return Err(known());
    };
    let host = host.to_ascii_lowercase();
    if !PUSH_SERVICE_SUFFIXES
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
    {
        return Err(known());
    }
    Ok(url)
}

fn validate(sub: &PushSubscriptionInput) -> Result<(), WebPushError> {
    push_service_endpoint(&sub.endpoint)?;
    let p256dh = B64
        .decode(sub.keys.p256dh.trim_end_matches('='))
        .map_err(|_| WebPushError::InvalidSubscription("p256dh is not base64url"))?;
    PublicKey::from_sec1_bytes(&p256dh)
        .map_err(|_| WebPushError::InvalidSubscription("p256dh is not a P-256 key"))?;
    let auth = B64
        .decode(sub.keys.auth.trim_end_matches('='))
        .map_err(|_| WebPushError::InvalidSubscription("auth is not base64url"))?;
    if auth.len() != 16 {
        return Err(WebPushError::InvalidSubscription("auth must be 16 bytes"));
    }
    Ok(())
}

/// Subscribe a browser. `lan_session` is the tag of the LAN session the
/// request came in on, `None` when it came from the Mac itself.
pub async fn subscribe(
    sub: PushSubscriptionInput,
    lan_session: Option<String>,
) -> Result<(), WebPushError> {
    validate(&sub)?;
    let _guard = STORE_LOCK.lock().await;
    let mut store = read_store()?;
    store
        .subscriptions
        .retain(|known| known.subscription.endpoint != sub.endpoint);
    store.subscriptions.push(StoredSubscription {
        subscription: sub,
        origin: Some(match lan_session {
            None => SubscriptionOrigin::Mac,
            Some(session) => SubscriptionOrigin::Lan { session },
        }),
    });
    write_store(&store)
}

pub async fn unsubscribe(endpoint: &str) -> Result<(), WebPushError> {
    let _guard = STORE_LOCK.lock().await;
    let mut store = read_store()?;
    store
        .subscriptions
        .retain(|known| known.subscription.endpoint != endpoint);
    write_store(&store)
}

pub async fn is_subscribed(endpoint: &str) -> Result<bool, WebPushError> {
    let lan_session = current_lan_session().await;
    let _guard = STORE_LOCK.lock().await;
    Ok(read_store()?.subscriptions.iter().any(|known| {
        known.subscription.endpoint == endpoint
            && still_paired(known, lan_session.as_deref()) == Pairing::Valid
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pairing {
    Valid,
    /// LAN access is off: nothing goes to phones, but they come back when
    /// the Mac restarts with the same pairing.
    Paused,
    /// The phone's pairing was reset or replaced, or where the subscription
    /// was made is unknown: it is gone.
    Revoked,
}

fn still_paired(sub: &StoredSubscription, current: Option<&str>) -> Pairing {
    match (&sub.origin, current) {
        (None, _) => Pairing::Revoked,
        (Some(SubscriptionOrigin::Mac), _) => Pairing::Valid,
        (Some(SubscriptionOrigin::Lan { .. }), None) => Pairing::Paused,
        (Some(SubscriptionOrigin::Lan { session }), Some(current)) if session == current => {
            Pairing::Valid
        }
        (Some(SubscriptionOrigin::Lan { .. }), Some(_)) => Pairing::Revoked,
    }
}

/// RFC 8291: the payload encrypted for one subscription, as one `aes128gcm`
/// record with the header carrying the salt and this message's public key.
fn encrypt(
    plaintext: &[u8],
    ua_public: &[u8],
    auth_secret: &[u8],
    as_secret: &SecretKey,
    salt: &[u8; 16],
) -> Result<Vec<u8>, WebPushError> {
    let ua_key = PublicKey::from_sec1_bytes(ua_public).map_err(|_| WebPushError::Encryption)?;
    let as_public = as_secret.public_key().to_encoded_point(false);
    let shared = p256::ecdh::diffie_hellman(as_secret.to_nonzero_scalar(), ua_key.as_affine());

    let mut key_info = b"WebPush: info\0".to_vec();
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public.as_bytes());
    let mut ikm = [0u8; 32];
    Hkdf::<Sha256>::new(Some(auth_secret), shared.raw_secret_bytes())
        .expand(&key_info, &mut ikm)
        .map_err(|_| WebPushError::Encryption)?;

    let prk = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    prk.expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|_| WebPushError::Encryption)?;
    let mut nonce = [0u8; 12];
    prk.expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|_| WebPushError::Encryption)?;

    let mut padded = plaintext.to_vec();
    padded.push(0x02); // last (and only) record
    let ciphertext = Aes128Gcm::new_from_slice(&cek)
        .map_err(|_| WebPushError::Encryption)?
        .encrypt((&nonce).into(), padded.as_slice())
        .map_err(|_| WebPushError::Encryption)?;

    let mut body = Vec::with_capacity(16 + 4 + 1 + 65 + ciphertext.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&4096u32.to_be_bytes());
    body.push(as_public.as_bytes().len() as u8);
    body.extend_from_slice(as_public.as_bytes());
    body.extend_from_slice(&ciphertext);
    Ok(body)
}

/// RFC 8292: `vapid t=<ES256 JWT for the push service>, k=<public key>`.
fn vapid_header(key: &SecretKey, endpoint: &str) -> Result<String, WebPushError> {
    let url = reqwest::Url::parse(endpoint).map_err(|e| WebPushError::Send(e.to_string()))?;
    let audience = url.origin().ascii_serialization();
    let exp = chrono::Utc::now().timestamp() + 12 * 3600;
    let header = B64.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = B64.encode(
        serde_json::json!({ "aud": audience, "exp": exp, "sub": "mailto:onebrain@example.com" })
            .to_string(),
    );
    let signing_input = format!("{header}.{claims}");
    let signature: Signature = SigningKey::from(key).sign(signing_input.as_bytes());
    Ok(format!(
        "vapid t={signing_input}.{}, k={}",
        B64.encode(signature.to_bytes()),
        public_key_b64(key)
    ))
}

/// What the service worker shows.
#[derive(Debug, Clone, Serialize)]
pub struct PushMessage {
    pub title: String,
    pub body: String,
    /// The chat to open when the notification is tapped.
    pub session_id: Option<String>,
    /// Same tag replaces an older notification instead of stacking.
    pub tag: String,
}

async fn send_one(
    client: &reqwest::Client,
    key: &SecretKey,
    sub: &PushSubscriptionInput,
    payload: &[u8],
) -> Result<reqwest::StatusCode, WebPushError> {
    let ua_public = B64
        .decode(sub.keys.p256dh.trim_end_matches('='))
        .map_err(|_| WebPushError::Encryption)?;
    let auth = B64
        .decode(sub.keys.auth.trim_end_matches('='))
        .map_err(|_| WebPushError::Encryption)?;
    // A fresh key per message, as RFC 8291 requires.
    let as_secret = SecretKey::random(&mut OsRng);
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let body = encrypt(payload, &ua_public, &auth, &as_secret, &salt)?;
    let url = push_service_endpoint(&sub.endpoint)?;
    let authorization = vapid_header(key, &sub.endpoint)?;
    let response = client
        .post(url)
        .header("Authorization", authorization)
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header("TTL", "86400")
        .header("Urgency", "high")
        .body(body)
        .send()
        .await
        // The endpoint is a capability for the subscription: keep it out of logs.
        .map_err(|e| WebPushError::Send(e.without_url().to_string()))?;
    Ok(response.status())
}

/// Remove exactly these subscriptions: one the browser made again (same
/// endpoint, new keys or pairing) while a batch was sending is kept.
fn forget(store: &mut Store, subscriptions: &[StoredSubscription]) {
    store
        .subscriptions
        .retain(|known| !subscriptions.contains(known));
}

#[derive(Debug, Default, PartialEq, Eq)]
struct BatchOutcome {
    delivered: usize,
    /// Endpoints to forget: gone at the push service (404/410), or whose
    /// phone was unpaired.
    forget: Vec<StoredSubscription>,
}

/// Send to each subscription in turn, checking the LAN pairing again right
/// before each one: a pairing reset while an earlier send waits on the
/// network stops the rest.
async fn send_each<S, SF, L, LF>(
    subscriptions: &[StoredSubscription],
    mut send: S,
    lan_session: L,
) -> BatchOutcome
where
    S: FnMut(&PushSubscriptionInput) -> SF,
    SF: Future<Output = Result<reqwest::StatusCode, WebPushError>>,
    L: Fn() -> LF,
    LF: Future<Output = Option<String>>,
{
    let mut outcome = BatchOutcome::default();
    for sub in subscriptions {
        match still_paired(sub, lan_session().await.as_deref()) {
            Pairing::Valid => {}
            Pairing::Paused => continue,
            Pairing::Revoked => {
                outcome.forget.push(sub.clone());
                continue;
            }
        }
        match send(&sub.subscription).await {
            Ok(status) if status.is_success() => outcome.delivered += 1,
            Ok(status) if status.as_u16() == 404 || status.as_u16() == 410 => {
                outcome.forget.push(sub.clone());
            }
            Ok(status) => tracing::warn!(%status, "push service refused a notification"),
            Err(err) => tracing::warn!(error = %err, "could not send a push notification"),
        }
    }
    outcome
}

/// Send `message` to every subscription whose pairing still holds. One the
/// push service says is gone (404/410), or whose phone was unpaired, is
/// dropped. Returns how many accepted it.
pub async fn send_to_all(message: &PushMessage) -> Result<usize, WebPushError> {
    let (key, subscriptions) = {
        let _guard = STORE_LOCK.lock().await;
        let mut store = read_store()?;
        if store.subscriptions.is_empty() {
            return Ok(0);
        }
        let (key, created) = vapid_key(&mut store)?;
        if created {
            write_store(&store)?;
        }
        (key, store.subscriptions.clone())
    };
    let payload = serde_json::to_vec(message).map_err(|e| WebPushError::Send(e.to_string()))?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| WebPushError::Send(e.without_url().to_string()))?;
    let outcome = send_each(
        &subscriptions,
        |sub| {
            let (client, key, payload, sub) = (&client, &key, &payload, sub.clone());
            async move { send_one(client, key, &sub, payload).await }
        },
        current_lan_session,
    )
    .await;
    if !outcome.forget.is_empty() {
        let _guard = STORE_LOCK.lock().await;
        let mut store = read_store()?;
        forget(&mut store, &outcome.forget);
        write_store(&store)?;
    }
    Ok(outcome.delivered)
}

/// Push an inbox item in the background; never blocks or fails the caller.
/// The caller decides whether it is worth waking the phone for.
pub fn push_inbox_item(item: &db::models::inbox_item::InboxItem) {
    let message = PushMessage {
        title: item.title.clone(),
        body: item
            .body
            .as_deref()
            .map(|body| body.trim().to_string())
            .unwrap_or_default(),
        session_id: item.session_id.map(|id| id.to_string()),
        tag: item.dedupe_key.clone(),
    };
    tokio::spawn(async move {
        if let Err(err) = send_to_all(&message).await {
            tracing::warn!(error = %err, "push notification failed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8291 section 5's worked example: the same keys, secret and salt
    /// give the same message.
    #[test]
    fn encrypts_the_rfc_8291_example() {
        let ua_public = B64
            .decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4")
            .unwrap();
        let auth = B64.decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
        let salt: [u8; 16] = B64
            .decode("DGv6ra1nlYgDCS1FRnbzlw")
            .unwrap()
            .try_into()
            .unwrap();
        let as_private = B64
            .decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")
            .unwrap();
        let expected = B64
            .decode("DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN")
            .unwrap();
        // The example's sender key, in place of a fresh one.
        let ephemeral = SecretKey::from_slice(&as_private).unwrap();
        let body = encrypt(
            b"When I grow up, I want to be a watermelon",
            &ua_public,
            &auth,
            &ephemeral,
            &salt,
        )
        .unwrap();
        assert_eq!(B64.encode(&body), B64.encode(&expected));
    }

    #[test]
    fn vapid_header_is_a_verifiable_es256_token_for_the_endpoint_origin() {
        use p256::ecdsa::{VerifyingKey, signature::Verifier};
        let key = SecretKey::random(&mut OsRng);
        let header = vapid_header(&key, "https://web.push.apple.com/abc?x=1").unwrap();
        let (token, k) = header
            .strip_prefix("vapid t=")
            .unwrap()
            .split_once(", k=")
            .unwrap();
        assert_eq!(k, public_key_b64(&key));
        let (signing_input, signature) = token.rsplit_once('.').unwrap();
        let claims: serde_json::Value = serde_json::from_slice(
            &B64.decode(signing_input.split_once('.').unwrap().1)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        let signature = Signature::from_slice(&B64.decode(signature).unwrap()).unwrap();
        VerifyingKey::from(key.public_key())
            .verify(signing_input.as_bytes(), &signature)
            .unwrap();
    }

    fn stored(endpoint: &str, origin: Option<SubscriptionOrigin>) -> StoredSubscription {
        StoredSubscription {
            subscription: PushSubscriptionInput {
                endpoint: endpoint.to_string(),
                keys: PushSubscriptionKeys {
                    p256dh: "k".to_string(),
                    auth: "a".to_string(),
                },
            },
            origin,
        }
    }

    fn lan(session: &str) -> Option<SubscriptionOrigin> {
        Some(SubscriptionOrigin::Lan {
            session: session.to_string(),
        })
    }

    /// Runs a batch with a fake push service that accepts everything,
    /// returning what was sent and the outcome. `during_send` runs inside
    /// each send, as if the user acted while it waited on the network.
    async fn batch(
        subs: &[StoredSubscription],
        session: Option<&str>,
        during_send: impl Fn(&str, &std::sync::Mutex<Option<String>>),
    ) -> (Vec<String>, BatchOutcome) {
        let current = std::sync::Mutex::new(session.map(str::to_string));
        let sent = std::sync::Mutex::new(Vec::new());
        let outcome = send_each(
            subs,
            |sub| {
                sent.lock().unwrap().push(sub.endpoint.clone());
                during_send(&sub.endpoint, &current);
                async { Ok(reqwest::StatusCode::CREATED) }
            },
            || {
                let session = current.lock().unwrap().clone();
                async move { session }
            },
        )
        .await;
        (sent.into_inner().unwrap(), outcome)
    }

    fn endpoints(subs: &[StoredSubscription]) -> Vec<&str> {
        subs.iter()
            .map(|sub| sub.subscription.endpoint.as_str())
            .collect()
    }

    #[test]
    fn forgetting_keeps_a_subscription_made_again_meanwhile() {
        let old = stored(PHONE, lan("session-a"));
        let renewed = stored(PHONE, lan("session-b"));
        let mut store = Store {
            vapid_private_key: None,
            subscriptions: vec![renewed.clone(), stored(MAC, Some(SubscriptionOrigin::Mac))],
        };
        forget(&mut store, &[old]);
        assert_eq!(endpoints(&store.subscriptions), vec![PHONE, MAC]);
        forget(&mut store, &[renewed]);
        assert_eq!(endpoints(&store.subscriptions), vec![MAC]);
    }

    const MAC: &str = "https://web.push.apple.com/mac";
    const PHONE: &str = "https://web.push.apple.com/phone";
    const TABLET: &str = "https://web.push.apple.com/tablet";

    #[tokio::test]
    async fn a_phone_is_pushed_to_only_while_its_pairing_holds() {
        let subs = [
            stored(MAC, Some(SubscriptionOrigin::Mac)),
            stored(PHONE, lan("session-a")),
        ];
        let nothing = |_: &str, _: &std::sync::Mutex<Option<String>>| {};

        // Paired: both.
        let (sent, outcome) = batch(&subs, Some("session-a"), nothing).await;
        assert_eq!(sent, vec![MAC, PHONE]);
        assert_eq!(outcome.delivered, 2);
        assert!(outcome.forget.is_empty());

        // LAN access off: only the Mac's own browser, and the phone is kept
        // for when the same pairing comes back after a restart.
        let (sent, outcome) = batch(&subs, None, nothing).await;
        assert_eq!(sent, vec![MAC]);
        assert!(outcome.forget.is_empty());

        // Pairing reset (or access turned off and on again): a new session,
        // so the phone is forgotten and nothing goes to it.
        let (sent, outcome) = batch(&subs, Some("session-b"), nothing).await;
        assert_eq!(sent, vec![MAC]);
        assert_eq!(endpoints(&outcome.forget), vec![PHONE]);
    }

    #[tokio::test]
    async fn a_pairing_reset_during_a_batch_stops_the_sends_after_it() {
        let subs = [
            stored(PHONE, lan("session-a")),
            stored(TABLET, lan("session-a")),
            stored(MAC, Some(SubscriptionOrigin::Mac)),
        ];
        // The user resets pairing while the first send waits on the network.
        let (sent, outcome) = batch(&subs, Some("session-a"), |endpoint, current| {
            if endpoint == PHONE {
                *current.lock().unwrap() = Some("session-b".to_string());
            }
        })
        .await;
        assert_eq!(sent, vec![PHONE, MAC], "the tablet must not be sent to");
        assert_eq!(endpoints(&outcome.forget), vec![TABLET]);

        // Turning access off mid-batch stops them too, without forgetting.
        let (sent, outcome) = batch(&subs, Some("session-a"), |endpoint, current| {
            if endpoint == PHONE {
                *current.lock().unwrap() = None;
            }
        })
        .await;
        assert_eq!(sent, vec![PHONE, MAC]);
        assert!(outcome.forget.is_empty());
    }

    #[tokio::test]
    async fn a_subscription_from_an_older_store_is_not_trusted() {
        // Written before origins were recorded: it may be a phone's.
        let store: Store = serde_json::from_str(
            r#"{"vapid_private_key":"kept","subscriptions":[{"endpoint":"https://web.push.apple.com/old","keys":{"p256dh":"k","auth":"a"}}]}"#,
        )
        .unwrap();
        assert_eq!(store.vapid_private_key.as_deref(), Some("kept"));
        assert_eq!(
            store.subscriptions,
            vec![stored("https://web.push.apple.com/old", None)]
        );
        for session in [None, Some("session-a")] {
            let (sent, outcome) = batch(&store.subscriptions, session, |_, _| {}).await;
            assert!(sent.is_empty());
            assert_eq!(
                endpoints(&outcome.forget),
                vec!["https://web.push.apple.com/old"]
            );
        }

        let round = serde_json::to_string(&Store {
            vapid_private_key: None,
            subscriptions: vec![
                stored(MAC, Some(SubscriptionOrigin::Mac)),
                stored(PHONE, lan("t")),
            ],
        })
        .unwrap();
        assert!(round.contains(r#""origin":{"kind":"mac"}"#), "{round}");
        assert!(
            round.contains(r#""origin":{"kind":"lan","session":"t"}"#),
            "{round}"
        );
        let back: Store = serde_json::from_str(&round).unwrap();
        assert_eq!(back.subscriptions[1].origin, lan("t"));
    }

    #[test]
    fn only_the_browsers_push_services_are_accepted_as_endpoints() {
        for ok in [
            "https://web.push.apple.com/QGz",
            "https://api.push.apple.com/x",
            "https://fcm.googleapis.com/fcm/send/abc",
            "https://updates.push.services.mozilla.com/wpush/v2/abc",
            "https://wns2-par02p.notify.windows.com/w/?token=abc",
            "https://WEB.PUSH.APPLE.COM:443/x",
        ] {
            assert!(push_service_endpoint(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://web.push.apple.com/x",
            "https://push.example/1",
            "https://evilpush.apple.com/x",
            "https://web.push.apple.com.evil.example/x",
            "https://web.push.apple.com:8443/x",
            "https://user:pw@web.push.apple.com/x",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "https://localhost/x",
            "not a url",
        ] {
            assert!(push_service_endpoint(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_unreadable_store_is_an_error_and_is_not_overwritten() {
        let _guard = STORE_LOCK.blocking_lock();
        let path = store_path();
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(read_store().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{ not json");
        std::fs::remove_file(&path).unwrap();
        assert!(read_store().unwrap().subscriptions.is_empty());

        write_store(&Store::default()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn rejects_subscriptions_that_are_not_https_or_have_bad_keys() {
        let good_key = public_key_b64(&SecretKey::random(&mut OsRng));
        let sub = |endpoint: &str, p256dh: &str, auth: &str| PushSubscriptionInput {
            endpoint: endpoint.to_string(),
            keys: PushSubscriptionKeys {
                p256dh: p256dh.to_string(),
                auth: auth.to_string(),
            },
        };
        let auth = B64.encode([7u8; 16]);
        let endpoint = "https://web.push.apple.com/1";
        assert!(validate(&sub(endpoint, &good_key, &auth)).is_ok());
        assert!(validate(&sub("http://web.push.apple.com/1", &good_key, &auth)).is_err());
        assert!(validate(&sub(endpoint, "bad", &auth)).is_err());
        assert!(validate(&sub(endpoint, &good_key, "c2hvcnQ")).is_err());
    }
}
