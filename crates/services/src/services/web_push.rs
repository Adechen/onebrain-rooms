//! Web Push to the user's phone or browser, for inbox items that need them:
//! approvals, failed runs, workflow questions, and agent replies addressed to
//! the user.
//!
//! The browser's push service only accepts a payload encrypted for the
//! subscription (RFC 8291, `aes128gcm`) and signed by this server's VAPID key
//! (RFC 8292). Both are done here; the key and the subscriptions live in
//! `web_push.json` next to the app's config, readable only by the user.

use std::path::PathBuf;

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

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    /// The VAPID private key, base64url of the 32-byte scalar.
    vapid_private_key: Option<String>,
    subscriptions: Vec<PushSubscriptionInput>,
}

fn store_path() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("onebrain-test-web-push-{}.json", std::process::id()));
    }
    utils::assets::asset_dir().join("web_push.json")
}

static STORE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn read_store() -> Store {
    std::fs::read(store_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_store(store: &Store) -> Result<(), WebPushError> {
    let path = store_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| WebPushError::Storage(e.to_string()))?;
    }
    let bytes = serde_json::to_vec_pretty(store).map_err(|e| WebPushError::Storage(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| WebPushError::Storage(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| WebPushError::Storage(e.to_string()))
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
    let mut store = read_store();
    let (key, created) = vapid_key(&mut store)?;
    if created {
        write_store(&store)?;
    }
    Ok(public_key_b64(&key))
}

fn validate(sub: &PushSubscriptionInput) -> Result<(), WebPushError> {
    if !sub.endpoint.starts_with("https://") || sub.endpoint.len() > 2048 {
        return Err(WebPushError::InvalidSubscription("endpoint must be an https URL"));
    }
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

pub async fn subscribe(sub: PushSubscriptionInput) -> Result<(), WebPushError> {
    validate(&sub)?;
    let _guard = STORE_LOCK.lock().await;
    let mut store = read_store();
    store.subscriptions.retain(|known| known.endpoint != sub.endpoint);
    store.subscriptions.push(sub);
    write_store(&store)
}

pub async fn unsubscribe(endpoint: &str) -> Result<(), WebPushError> {
    let _guard = STORE_LOCK.lock().await;
    let mut store = read_store();
    store.subscriptions.retain(|known| known.endpoint != endpoint);
    write_store(&store)
}

pub async fn is_subscribed(endpoint: &str) -> bool {
    let _guard = STORE_LOCK.lock().await;
    read_store()
        .subscriptions
        .iter()
        .any(|known| known.endpoint == endpoint)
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
    let response = client
        .post(&sub.endpoint)
        .header("Authorization", vapid_header(key, &sub.endpoint)?)
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header("TTL", "86400")
        .header("Urgency", "high")
        .body(body)
        .send()
        .await
        .map_err(|e| WebPushError::Send(e.to_string()))?;
    Ok(response.status())
}

/// Send `message` to every subscription. A subscription the push service
/// says is gone (404/410) is dropped. Returns how many accepted it.
pub async fn send_to_all(message: &PushMessage) -> Result<usize, WebPushError> {
    let (key, subscriptions) = {
        let _guard = STORE_LOCK.lock().await;
        let mut store = read_store();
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
        .build()
        .map_err(|e| WebPushError::Send(e.to_string()))?;
    let mut delivered = 0;
    let mut gone = Vec::new();
    for sub in &subscriptions {
        match send_one(&client, &key, sub, &payload).await {
            Ok(status) if status.is_success() => delivered += 1,
            Ok(status) if status.as_u16() == 404 || status.as_u16() == 410 => {
                gone.push(sub.endpoint.clone());
            }
            Ok(status) => tracing::warn!(%status, "push service refused a notification"),
            Err(err) => tracing::warn!(error = %err, "could not send a push notification"),
        }
    }
    if !gone.is_empty() {
        let _guard = STORE_LOCK.lock().await;
        let mut store = read_store();
        store.subscriptions.retain(|known| !gone.contains(&known.endpoint));
        write_store(&store)?;
    }
    Ok(delivered)
}

/// Whether an inbox item is worth waking the phone for: everything that
/// needs the user, and agent replies addressed to them (`@you`), but not
/// the agents' messages to each other.
pub fn worth_pushing(kind: &str, body: Option<&str>) -> bool {
    kind != "chat_message" || body.is_some_and(|body| body.contains("@you"))
}

/// Push an inbox item in the background; never blocks or fails the caller.
pub fn push_inbox_item(item: &db::models::inbox_item::InboxItem) {
    if !worth_pushing(&item.kind, item.body.as_deref()) {
        return;
    }
    let message = PushMessage {
        title: item.title.clone(),
        body: item
            .body
            .as_deref()
            .map(|body| body.trim_start_matches("@you").trim().to_string())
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
            &B64.decode(signing_input.split_once('.').unwrap().1).unwrap(),
        )
        .unwrap();
        assert_eq!(claims["aud"], "https://web.push.apple.com");
        let signature = Signature::from_slice(&B64.decode(signature).unwrap()).unwrap();
        VerifyingKey::from(key.public_key())
            .verify(signing_input.as_bytes(), &signature)
            .unwrap();
    }

    #[test]
    fn only_what_needs_the_user_is_pushed() {
        assert!(worth_pushing("executor_approval", None));
        assert!(worth_pushing("chat_agent_failed", Some("anything")));
        assert!(worth_pushing("chat_message", Some("@you 完成了")));
        assert!(!worth_pushing("chat_message", Some("@codex 請複審")));
        assert!(!worth_pushing("chat_message", None));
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
        assert!(validate(&sub("https://push.example/1", &good_key, &auth)).is_ok());
        assert!(validate(&sub("http://push.example/1", &good_key, &auth)).is_err());
        assert!(validate(&sub("https://push.example/1", "bad", &auth)).is_err());
        assert!(validate(&sub("https://push.example/1", &good_key, "c2hvcnQ")).is_err());
    }
}
