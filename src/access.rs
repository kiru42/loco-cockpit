//! Checks that a request comes from the owner through Cloudflare Access: the `Cf-Access-Jwt-Assertion` token must be
//! signed (RS256) by one of the team's keys, for this application (`aud`), by the team (`iss`), still valid (`exp`,
//! `nbf`) and for an allowed email. Anything else is refused: the app fails closed, and refuses to start without its
//! settings.

use std::collections::HashMap;
use std::fmt;
use std::time::{Duration, Instant};

use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use loco_rs::environment::Environment;
use serde::Deserialize;
use tokio::sync::Mutex;

/// The token Cloudflare Access adds to every request it lets through.
pub const HEADER: &str = "cf-access-jwt-assertion";

/// The clock skew tolerated on `exp` and `nbf`, in seconds.
pub const LEEWAY: u64 = 30;

/// The owner, the only person allowed unless `ACCESS_ALLOWED_EMAILS` says otherwise.
pub const OWNER: &str = "owner@example.com";

/// The team's certs are fetched again after this, even if every kid is known.
const KEYS_TTL: Duration = Duration::from_secs(3600);

/// Once a fetch missed the kid it was made for, unknown kids wait this long before the next fetch, so forged kids
/// can't flood the team's certs (a real rotation is found by the first fetch after a good one).
const REFETCH_EVERY: Duration = Duration::from_secs(30);

/// The `settings.access` block (`ACCESS_*` variables).
#[derive(Clone, Default, Deserialize)]
pub struct AccessSettings {
    #[serde(default)]
    pub team_domain: String,
    #[serde(default)]
    pub aud: String,
    #[serde(default)]
    pub allowed_emails: String,
    #[serde(default)]
    pub dev_bypass: bool,
}

impl fmt::Debug for AccessSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessSettings")
            .field("team_domain", &self.team_domain)
            .field("aud", &"<hidden>")
            .field("allowed_emails", &self.allowed_emails)
            .field("dev_bypass", &self.dev_bypass)
            .finish()
    }
}

/// The Access team (`https://<team>.cloudflareaccess.com`), the application's AUD tag and the allowed emails, lower
/// case. The AUD tag is never printed.
#[derive(Clone)]
pub struct TeamSettings {
    pub url: String,
    pub audience: String,
    pub allowed: Vec<String>,
}

impl fmt::Debug for TeamSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TeamSettings")
            .field("url", &self.url)
            .field("audience", &"<hidden>")
            .field("allowed", &self.allowed)
            .finish()
    }
}

/// `Bypass` lets everything in (development on 127.0.0.1 only); `Verify` checks every request's token.
#[derive(Debug, Clone)]
pub enum Mode {
    Bypass,
    Verify(TeamSettings),
}

/// Decides how requests are let in, or why the app must not start.
///
/// # Errors
/// A missing or unsafe setting: the app refuses to start (the message never contains the AUD tag).
pub fn resolve(environment: &Environment, binding: &str, settings: &AccessSettings) -> Result<Mode, String> {
    if settings.dev_bypass {
        return if *environment == Environment::Development && binding == "127.0.0.1" {
            Ok(Mode::Bypass)
        } else {
            Err("ACCESS_DEV_BYPASS=true is only allowed with LOCO_ENV=development on 127.0.0.1".into())
        };
    }
    let url = team_url(&settings.team_domain, *environment == Environment::Test)?;
    let audience = settings.aud.trim().to_owned();
    if audience.is_empty() {
        return Err("ACCESS_AUD is not set".into());
    }
    let mut allowed: Vec<String> = settings
        .allowed_emails
        .split(',')
        .map(|email| email.trim().to_lowercase())
        .filter(|email| !email.is_empty())
        .collect();
    if allowed.is_empty() {
        allowed.push(OWNER.to_owned());
    }
    Ok(Mode::Verify(TeamSettings { url, audience, allowed }))
}

/// The team's address, `https://<host>` with no path, stored without a trailing slash. Tests may use a local
/// `http://127.0.0.1:<port>` team.
fn team_url(value: &str, testing: bool) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("ACCESS_TEAM_DOMAIN is not set".into());
    }
    let (scheme, rest) = value.split_once("://").ok_or("ACCESS_TEAM_DOMAIN isn't the team's https:// address")?;
    let host = rest.trim_end_matches('/');
    let host_ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    let scheme_ok = scheme == "https" || (testing && scheme == "http" && host.starts_with("127.0.0.1:"));
    if host_ok && scheme_ok {
        Ok(format!("{scheme}://{host}"))
    } else {
        Err("ACCESS_TEAM_DOMAIN isn't the team's https:// address".into())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error("no token")]
    Missing,
    #[error("invalid token: {0}")]
    Invalid(String),
    #[error("unknown kid")]
    UnknownKey,
    #[error("team certs unavailable: {0}")]
    Certs(String),
    #[error("email not allowed")]
    Email,
}

/// Checks Access tokens against the team's certs, cached by kid.
pub struct Verifier {
    mode: Mode,
    keys: Mutex<KeySet>,
    http: reqwest::Client,
}

#[derive(Default)]
struct KeySet {
    keys: HashMap<String, DecodingKey>,
    fetched: Option<Instant>,
    missed: bool,
}

#[derive(Deserialize)]
struct Claims {
    #[serde(default)]
    email: serde_json::Value,
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Verifier").field("mode", &self.mode).finish_non_exhaustive()
    }
}

impl Verifier {
    pub fn new(mode: Mode) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        Self { mode, keys: Mutex::new(KeySet::default()), http }
    }

    /// Local development on 127.0.0.1 only: every request comes in.
    pub fn is_bypassed(&self) -> bool {
        matches!(self.mode, Mode::Bypass)
    }

    /// The token's email when the token is valid for this application and the email is allowed.
    ///
    /// # Errors
    /// Why the token is refused.
    pub async fn verify(&self, token: &str) -> Result<String, Refusal> {
        let Mode::Verify(team) = &self.mode else {
            return Err(Refusal::Invalid("bypass mode checks no token".into()));
        };
        if token.is_empty() {
            return Err(Refusal::Missing);
        }
        let header = decode_header(token).map_err(|error| Refusal::Invalid(error.to_string()))?;
        if header.alg != Algorithm::RS256 {
            return Err(Refusal::Invalid(format!("algorithm {:?}", header.alg)));
        }
        let kid = header.kid.filter(|kid| !kid.is_empty()).ok_or(Refusal::Invalid("no kid".into()))?;
        let key = self.key(team, &kid).await?;

        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&team.audience]);
        validation.set_issuer(&[&team.url]);
        validation.set_required_spec_claims(&["exp", "aud", "iss"]);
        validation.validate_nbf = true;
        validation.leeway = LEEWAY;
        let claims =
            decode::<Claims>(token, &key, &validation).map_err(|error| Refusal::Invalid(error.to_string()))?.claims;

        let email = claims.email.as_str().unwrap_or_default().to_lowercase();
        if email.is_empty() || !team.allowed.contains(&email) {
            return Err(Refusal::Email);
        }
        Ok(email)
    }

    async fn key(&self, team: &TeamSettings, kid: &str) -> Result<DecodingKey, Refusal> {
        let mut set = self.keys.lock().await;
        let known = set.keys.get(kid).cloned();
        let age = set.fetched.map(|at| at.elapsed());

        match (&known, age) {
            (Some(key), Some(age)) if age < KEYS_TTL => return Ok(key.clone()),
            (None, Some(age)) if set.missed && age < REFETCH_EVERY => {
                return Err(Refusal::UnknownKey);
            }
            _ => {}
        }

        set.fetched = Some(Instant::now());
        match self.fetch(&format!("{}/cdn-cgi/access/certs", team.url)).await {
            Ok(keys) => set.keys = keys,
            Err(error) => {
                set.missed = true;
                // Cloudflare unreachable: a key it served before stays good until it answers again.
                return known.ok_or(error);
            }
        }
        let key = set.keys.get(kid).cloned();
        set.missed = key.is_none();
        key.ok_or(Refusal::UnknownKey)
    }

    async fn fetch(&self, url: &str) -> Result<HashMap<String, DecodingKey>, Refusal> {
        let response = self.http.get(url).send().await.map_err(|error| Refusal::Certs(error.to_string()))?;
        if !response.status().is_success() {
            return Err(Refusal::Certs(format!("status {}", response.status())));
        }
        let jwks: Jwks = response.json().await.map_err(|error| Refusal::Certs(error.to_string()))?;
        let keys: HashMap<_, _> = jwks
            .keys
            .into_iter()
            // at least 2048-bit moduli (342 base64url characters)
            .filter(|jwk| jwk.kty == "RSA" && !jwk.kid.is_empty() && jwk.n.trim_end_matches('=').len() >= 342)
            .filter_map(|jwk| Some((jwk.kid, DecodingKey::from_rsa_components(&jwk.n, &jwk.e).ok()?)))
            .collect();
        if keys.is_empty() {
            return Err(Refusal::Certs("no RSA key".into()));
        }
        Ok(keys)
    }
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    #[serde(default)]
    kid: String,
    #[serde(default)]
    kty: String,
    #[serde(default)]
    n: String,
    #[serde(default)]
    e: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(team: &str, aud: &str) -> AccessSettings {
        AccessSettings { team_domain: team.into(), aud: aud.into(), ..AccessSettings::default() }
    }

    #[test]
    fn production_without_settings_refuses_to_start() {
        let error = resolve(&Environment::Production, "127.0.0.1", &AccessSettings::default()).unwrap_err();
        assert!(error.contains("ACCESS_TEAM_DOMAIN"));
        let error = resolve(&Environment::Production, "127.0.0.1", &settings("https://t.cloudflareaccess.com", ""))
            .unwrap_err();
        assert!(error.contains("ACCESS_AUD"));
    }

    #[test]
    fn development_without_settings_refuses_to_start_too() {
        assert!(resolve(&Environment::Development, "127.0.0.1", &AccessSettings::default()).is_err());
    }

    #[test]
    fn the_team_must_be_https() {
        for team in [
            "http://example-team.cloudflareaccess.com",
            "example-team.cloudflareaccess.com",
            "https://x.com/path",
            "http://127.0.0.1:9999",
        ] {
            assert!(resolve(&Environment::Production, "127.0.0.1", &settings(team, "aud")).is_err(), "{team}");
        }
    }

    #[test]
    fn only_tests_may_use_a_local_team() {
        let mode = resolve(&Environment::Test, "127.0.0.1", &settings("http://127.0.0.1:9999/", "aud")).unwrap();
        let Mode::Verify(team) = mode else { panic!("bypass") };
        assert_eq!(team.url, "http://127.0.0.1:9999");
    }

    #[test]
    fn production_settings() {
        let mut access = settings("https://example-team.cloudflareaccess.com/", "secret-aud");
        access.allowed_emails = "A@x.fr, b@y.fr".into();
        let Mode::Verify(team) = resolve(&Environment::Production, "127.0.0.1", &access).unwrap() else {
            panic!("bypass")
        };
        assert_eq!(team.url, "https://example-team.cloudflareaccess.com");
        assert_eq!(team.allowed, ["a@x.fr", "b@y.fr"]);
        assert!(!format!("{team:?}").contains("secret-aud"), "the AUD tag is printed");
        assert!(!format!("{access:?}").contains("secret-aud"), "the AUD tag is printed");
    }

    #[test]
    fn only_the_owner_is_allowed_by_default() {
        let Mode::Verify(team) =
            resolve(&Environment::Production, "127.0.0.1", &settings("https://t.cloudflareaccess.com", "aud")).unwrap()
        else {
            panic!("bypass")
        };
        assert_eq!(team.allowed, [OWNER]);
    }

    #[test]
    fn the_dev_bypass_needs_development_on_loopback() {
        let bypass = AccessSettings { dev_bypass: true, ..AccessSettings::default() };
        for (environment, binding) in [
            (Environment::Production, "127.0.0.1"),
            (Environment::Test, "127.0.0.1"),
            (Environment::Development, "0.0.0.0"),
            (Environment::Development, "localhost"),
        ] {
            assert!(resolve(&environment, binding, &bypass).is_err(), "{environment:?} {binding}");
        }
        assert!(matches!(resolve(&Environment::Development, "127.0.0.1", &bypass), Ok(Mode::Bypass)));
    }
}
