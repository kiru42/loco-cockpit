//! Web Push notifications (VAPID, RFC 8291/8292) to the subscriptions the settings page saved. The keys belong to
//! cockpit-loco (made on first use in the data folder), never the TS cockpit's. Tests point a subscription at a local
//! fake push service.

use std::fs;
use std::path::Path;
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::elliptic_curve::sec1::ToSec1Point;
use serde::{Deserialize, Serialize};
use serde_json::json;
use web_push_native::WebPushBuilder;

use crate::brain::Push;

/// What the browser's PushManager gives.
#[derive(Debug, Clone)]
pub struct Subscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The push service says the subscription no longer exists (it is removed).
    #[error("push: subscription gone")]
    Gone,
    #[error("push: {0}")]
    Failed(String),
}

/// The VAPID key pair, base64url: the public key uncompressed (65 bytes), the private scalar (32 bytes).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Keys {
    pub public: String,
    pub private: String,
}

static KEYS: Mutex<()> = Mutex::new(());

/// Reads the VAPID keys from `file`, making them (0600) on first use.
pub fn load_keys(file: &Path) -> Result<Keys, Error> {
    let _lock = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(text) = fs::read_to_string(file)
        && let Ok(keys) = serde_json::from_str::<Keys>(&text)
        && !keys.public.is_empty()
    {
        return Ok(keys);
    }
    let secret = p256::SecretKey::generate();
    let keys = Keys {
        public: URL_SAFE_NO_PAD.encode(secret.public_key().as_affine().to_sec1_point(false).as_bytes()),
        private: URL_SAFE_NO_PAD.encode(secret.to_bytes()),
    };
    let failed = |error: std::io::Error| Error::Failed(format!("keys: {error}"));
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    fs::write(file, serde_json::to_string(&keys).expect("keys serialize")).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).map_err(failed)?;
    }
    Ok(keys)
}

/// The `Authorization: vapid t=…, k=…` header for an endpoint (RFC 8292), valid 12 hours.
fn vapid(keys: &Keys, subject: &str, endpoint: &str, now: i64) -> Result<String, Error> {
    let bad = |what: &str| Error::Failed(format!("vapid: {what}"));
    let private = URL_SAFE_NO_PAD.decode(&keys.private).map_err(|_| bad("private key"))?;
    let secret = p256::SecretKey::from_slice(&private).map_err(|_| bad("private key"))?;
    let origin = endpoint.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    let header = URL_SAFE_NO_PAD.encode(json!({ "typ": "JWT", "alg": "ES256" }).to_string());
    let claims = URL_SAFE_NO_PAD.encode(json!({ "aud": origin, "exp": now + 12 * 3600, "sub": subject }).to_string());
    let signed = format!("{header}.{claims}");
    let signature: Signature = SigningKey::from(&secret).sign(signed.as_bytes());
    let token = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
    Ok(format!("vapid t={token}, k={}", keys.public))
}

/// Sends one notification to one subscription through its push service.
pub async fn send(keys: &Keys, subject: &str, subscription: &Subscription, push: &Push, now: i64) -> Result<(), Error> {
    let bad = |what: &str| Error::Failed(format!("subscription: {what}"));
    let p256dh = URL_SAFE_NO_PAD.decode(subscription.p256dh.trim_end_matches('=')).map_err(|_| bad("p256dh"))?;
    let auth: [u8; 16] = URL_SAFE_NO_PAD
        .decode(subscription.auth.trim_end_matches('='))
        .ok()
        .and_then(|auth| auth.try_into().ok())
        .ok_or_else(|| bad("auth"))?;
    let public = p256::PublicKey::from_sec1_bytes(&p256dh).map_err(|_| bad("p256dh"))?;
    let endpoint = subscription.endpoint.parse().map_err(|_| bad("endpoint"))?;
    let request = WebPushBuilder::new(endpoint, public, auth)
        .build(serde_json::to_vec(push).expect("a push serializes"))
        .map_err(|error| Error::Failed(error.to_string()))?;

    let mut pending = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| Error::Failed(error.to_string()))?
        .post(subscription.endpoint.clone())
        .header("authorization", vapid(keys, subject, &subscription.endpoint, now)?)
        .header("ttl", "3600")
        .header("topic", push.tag.clone())
        .header("content-type", "application/octet-stream");
    for (name, value) in request.headers() {
        if let Ok(value) = value.to_str()
            && name.as_str() != "content-type"
        {
            pending = pending.header(name.as_str(), value);
        }
    }
    let response = pending
        .body(request.into_body())
        .send()
        .await
        .map_err(|error| Error::Failed(format!("unreachable: {error}")))?;
    match response.status().as_u16() {
        404 | 410 => Err(Error::Gone),
        status if status >= 300 => Err(Error::Failed(format!("service answered {status}"))),
        _ => Ok(()),
    }
}
