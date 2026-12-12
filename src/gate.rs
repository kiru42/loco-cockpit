//! The outermost layer every request goes through (pages, static files, errors): trusted proxy, allowed hosts,
//! `/healthz`, the Cloudflare Access token, and the security headers on every answer.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::access::{HEADER, Verifier};

/// Answers without a token, for GET and HEAD only.
pub const HEALTH_PATH: &str = "/healthz";

/// The app's own scripts, styles, images and requests only; no inline script or style, no eval, never framed.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; \
    img-src 'self' data:; font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; \
    object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Every browser feature the cockpit never asks for.
const PERMISSIONS: &str = "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), bluetooth=(), \
    hid=(), midi=(), magnetometer=(), gyroscope=(), accelerometer=(), display-capture=(), browsing-topics=()";

/// Headers only the local proxy (nginx on 127.0.0.1) may set.
const FORWARDED: &[&str] = &["x-forwarded-for", "x-forwarded-proto", "x-forwarded-host", "x-real-ip", "forwarded"];

#[derive(Debug)]
pub struct Gate {
    pub verifier: Verifier,
    pub hosts: Vec<String>,
    pub version: String,
}

pub async fn layer(State(gate): State<Arc<Gate>>, mut request: Request, next: Next) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0.ip());
    let trusted = peer.is_some_and(|ip| ip.is_loopback());
    if !trusted {
        for name in FORWARDED {
            request.headers_mut().remove(*name);
        }
    }
    let ip = client_ip(peer, request.headers());
    let response = admit(&gate, request, next, ip).await;
    with_security_headers(response)
}

async fn admit(gate: &Gate, request: Request, next: Next, ip: String) -> Response {
    let host = request_host(&request);
    if !gate.hosts.contains(&host) {
        tracing::warn!(host = %host, ip = %ip, "host refused");
        return (StatusCode::BAD_REQUEST, "Bad Request").into_response();
    }
    if request.uri().path() == HEALTH_PATH && matches!(*request.method(), Method::GET | Method::HEAD) {
        return health(&gate.version);
    }
    if gate.verifier.is_bypassed() {
        return next.run(request).await;
    }
    let token = request.headers().get(HEADER).and_then(|value| value.to_str().ok()).unwrap_or_default();
    match gate.verifier.verify(token).await {
        Ok(_) => next.run(request).await,
        Err(refusal) => {
            tracing::warn!(reason = %refusal, ip = %ip, path = request.uri().path(), "access refused");
            (StatusCode::FORBIDDEN, "Forbidden").into_response()
        }
    }
}

fn health(version: &str) -> Response {
    let mut response = axum::Json(serde_json::json!({ "status": "ok", "version": version })).into_response();
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The host the request was sent to, lower case, without port.
fn request_host(request: &Request) -> String {
    let raw = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
        .or_else(|| request.uri().host().map(str::to_owned))
        .unwrap_or_default();
    strip_port(&raw).to_ascii_lowercase()
}

fn strip_port(host: &str) -> &str {
    if host.starts_with('[') {
        return host.split_once(']').map_or(host, |(inner, _)| inner.trim_start_matches('['));
    }
    host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map_or(host, |(name, _)| name)
}

/// The client's address: the peer, or what the local proxy says (last `X-Forwarded-For` entry) when the peer is it.
fn client_ip(peer: Option<IpAddr>, headers: &HeaderMap) -> String {
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|list| list.rsplit(',').next())
        .map(str::trim)
        .filter(|ip| ip.parse::<IpAddr>().is_ok());
    match (peer, forwarded) {
        (Some(peer), Some(ip)) if peer.is_loopback() => ip.to_owned(),
        (Some(peer), _) => peer.to_string(),
        (None, _) => "unknown".into(),
    }
}

fn with_security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        ("content-security-policy", CONTENT_SECURITY_POLICY),
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "same-origin"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-resource-policy", "same-origin"),
        ("permissions-policy", PERMISSIONS),
        ("strict-transport-security", "max-age=31536000; includeSubDomains"),
    ] {
        headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
    headers.remove("x-powered-by");
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_lose_their_port() {
        assert_eq!(strip_port("cockpit-loco.example.com"), "cockpit-loco.example.com");
        assert_eq!(strip_port("127.0.0.1:4387"), "127.0.0.1");
        assert_eq!(strip_port("[::1]:4387"), "::1");
    }

    #[test]
    fn forwarded_for_is_believed_only_from_the_local_proxy() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("6.6.6.6, 203.0.113.9"));
        let local: IpAddr = "127.0.0.1".parse().unwrap();
        let remote: IpAddr = "198.51.100.7".parse().unwrap();

        assert_eq!(client_ip(Some(local), &headers), "203.0.113.9");
        assert_eq!(client_ip(Some(remote), &headers), "198.51.100.7");
        assert_eq!(client_ip(None, &headers), "unknown");
    }
}
