//! Test helpers: a fake Cloudflare Access team (a real local HTTP server serving its certs, RSA keys generated when the
//! tests run — nothing committed, nothing else trusts them), signed-in requests, environment overrides.
#![allow(dead_code)]

pub mod brain;

use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::{Json, Router, routing::get};
use axum_test::{TestRequest, TestServer};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cockpit_loco::app::App;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use loco_rs::app::AppContext;
use loco_rs::testing::prelude::request;
use rsa::PrivateKey;
use rsa::pkcs1::EncodeRsaPrivateKey;
use rsa::traits::PublicKeyParts;
use serde_json::{Value, json};

pub const AUDIENCE: &str = "test-audience";
pub const EMAIL: &str = "owner@example.com";
pub const HEADER: &str = "cf-access-jwt-assertion";

/// A test-only RSA key: the private key (PKCS#1 DER) and its public JWK.
struct TestKey {
    der: Vec<u8>,
    jwk: Value,
}

/// The keys `team-1`, `team-2` and `stranger`, each generated once per test binary on first use.
fn key(kid: &str) -> &'static TestKey {
    static KEYS: [OnceLock<TestKey>; 3] = [const { OnceLock::new() }; 3];
    let (slot, kid) = match kid {
        "team-1" => (0, "team-1"),
        "team-2" => (1, "team-2"),
        _ => (2, "stranger"),
    };
    KEYS[slot].get_or_init(|| {
        let private = PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap();
        TestKey {
            der: private.to_pkcs1_der().unwrap().as_bytes().to_vec(),
            jwk: json!({
                "kid": kid,
                "kty": "RSA",
                "alg": "RS256",
                "use": "sig",
                "n": URL_SAFE_NO_PAD.encode(private.n_bytes()),
                "e": URL_SAFE_NO_PAD.encode(private.e_bytes()),
            }),
        }
    })
}

/// The fake team: `GET /cdn-cgi/access/certs` answers the public keys it serves. One per test binary.
pub struct Team {
    pub url: String,
    current: Mutex<&'static str>,
    served: Arc<Mutex<Vec<&'static str>>>,
    fetches: Arc<AtomicUsize>,
}

/// The team, started on first use; `ACCESS_TEAM_DOMAIN` points `config/test.yaml` at it.
pub fn team() -> &'static Team {
    static TEAM: OnceLock<Team> = OnceLock::new();
    TEAM.get_or_init(|| {
        let served = Arc::new(Mutex::new(vec!["team-1"]));
        let fetches = Arc::new(AtomicUsize::new(0));
        let (serving, counting) = (Arc::clone(&served), Arc::clone(&fetches));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());

        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            runtime.block_on(async move {
                let app = Router::new().route(
                    "/cdn-cgi/access/certs",
                    get(move || {
                        counting.fetch_add(1, Ordering::SeqCst);
                        let keys: Vec<Value> = serving.lock().unwrap().iter().map(|kid| key(kid).jwk.clone()).collect();
                        async move { Json(json!({ "keys": keys })) }
                    }),
                );
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        // SAFETY: set once, before the first app boots; request tests are `#[serial]`.
        unsafe { std::env::set_var("ACCESS_TEAM_DOMAIN", &url) };
        Team { url, current: Mutex::new("team-1"), served, fetches }
    })
}

impl Team {
    /// Back to one served key (`team-1`) and no fetch counted.
    pub fn reset(&self) {
        *self.current.lock().unwrap() = "team-1";
        *self.served.lock().unwrap() = vec!["team-1"];
        self.fetches.store(0, Ordering::SeqCst);
    }

    pub fn fetches(&self) -> usize {
        self.fetches.load(Ordering::SeqCst)
    }

    /// Signs with a new key from now on and serves it next to the old one, as Cloudflare does.
    pub fn rotate(&self) {
        *self.current.lock().unwrap() = "team-2";
        self.served.lock().unwrap().push("team-2");
    }

    /// The claims of a valid Access token for the owner, valid for an hour.
    pub fn claims(&self) -> Value {
        let now = now();
        json!({
            "aud": [AUDIENCE],
            "iss": self.url,
            "email": EMAIL,
            "sub": "user-id",
            "iat": now,
            "nbf": now,
            "exp": now + 3600,
            "type": "app",
        })
    }

    pub fn valid_token(&self) -> String {
        self.token(&self.claims())
    }

    /// Signs claims with the team's current key.
    pub fn token(&self, claims: &Value) -> String {
        let kid = *self.current.lock().unwrap();
        sign(kid, kid, claims)
    }

    /// Signs claims with a key the team never served.
    pub fn token_signed_by_stranger(&self, claims: &Value) -> String {
        sign("stranger", "stranger", claims)
    }

    /// Signs claims with HMAC, using the team key's public modulus as the secret (the classic alg confusion).
    pub fn token_hs256(&self, claims: &Value) -> String {
        let modulus = URL_SAFE_NO_PAD.decode(key("team-1").jwk["n"].as_str().unwrap()).unwrap();
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some("team-1".into());
        encode(&header, claims, &EncodingKey::from_secret(&modulus).unwrap()).unwrap()
    }

    /// An unsigned token (`alg: none`).
    pub fn token_none(&self, claims: &Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(json!({ "alg": "none", "typ": "JWT", "kid": "team-1" }).to_string());
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        format!("{header}.{payload}.")
    }
}

pub fn now() -> i64 {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap()
}

fn sign(kid: &str, with: &str, claims: &Value) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.to_owned());
    encode(&header, claims, &EncodingKey::from_rsa_der(&key(with).der)).unwrap()
}

/// Boots the app (test environment, fixture brain, fake Access team) and runs `test` against it.
pub async fn app<F, Fut>(test: F)
where
    F: FnOnce(TestServer, AppContext) -> Fut,
    Fut: Future<Output = ()>,
{
    team().reset();
    // config/test.yaml keeps the test database and VAPID keys under ./target, which may not exist when
    // CARGO_TARGET_DIR points elsewhere (fresh checkout, side builds).
    std::fs::create_dir_all("target").unwrap();
    request::<App, _, _>(test).await;
}

/// Sends the request as the owner through Cloudflare Access.
pub trait SignedIn {
    fn signed_in(self) -> Self;
}

impl SignedIn for TestRequest {
    fn signed_in(self) -> Self {
        self.add_header(HEADER, team().valid_token())
    }
}

/// Sets an environment variable read by `config/test.yaml` for the life of the guard. Tests using it are `#[serial]`.
pub struct EnvGuard(&'static str);

impl EnvGuard {
    pub fn set(key: &'static str, value: &str) -> Self {
        // SAFETY: request tests run one at a time (`#[serial]`) and nothing else reads the environment meanwhile.
        unsafe { std::env::set_var(key, value) };
        Self(key)
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        // SAFETY: see `EnvGuard::set`.
        unsafe { std::env::remove_var(self.0) };
    }
}

/// `needle` appears in `haystack` before `after`.
pub fn before(haystack: &str, needle: &str, after: &str) -> bool {
    match (haystack.find(needle), haystack.find(after)) {
        (Some(a), Some(b)) => a < b,
        _ => false,
    }
}

/// Posts a form as the owner from page `back`, checks the redirect (303 to `back`) and returns the page it leads to,
/// with the flashed message.
pub async fn submit(request: &TestServer, path: &str, back: &str, fields: &[(&str, &str)]) -> String {
    let mut form: Vec<(String, String)> = fields.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    form.push(("back".into(), back.into()));
    let res = request.post(path).signed_in().form(&form).await;
    assert_eq!(res.status_code(), 303, "{path}: {}", res.text());
    assert_eq!(res.header("location"), back);
    let cookie = res
        .maybe_header("set-cookie")
        .map(|value| value.to_str().unwrap().split(';').next().unwrap().to_owned())
        .unwrap_or_default();
    let page = request.get(back).signed_in().add_header("cookie", cookie).await;
    assert_eq!(page.status_code(), 200);
    page.text()
}
