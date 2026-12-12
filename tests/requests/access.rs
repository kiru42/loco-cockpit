use std::sync::Arc;

use cockpit_loco::access::{Mode, TeamSettings, Verifier};
use serde_json::Value;
use serial_test::serial;

use crate::support::{AUDIENCE, EMAIL, HEADER, SignedIn, Team, app, now, team};

fn verifier() -> Verifier {
    Verifier::new(Mode::Verify(TeamSettings {
        url: team().url.clone(),
        audience: AUDIENCE.into(),
        allowed: vec![EMAIL.into()],
    }))
}

fn changed(team: &Team, change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Value {
    let mut claims = team.claims();
    change(claims.as_object_mut().unwrap());
    claims
}

// The token check itself.

#[tokio::test]
#[serial]
async fn a_valid_token_of_the_team_passes() {
    team().reset();
    assert_eq!(verifier().verify(&team().valid_token()).await.unwrap(), EMAIL);
}

#[tokio::test]
#[serial]
async fn the_email_is_compared_without_case() {
    let team = team();
    team.reset();
    let claims = changed(team, |c| drop(c.insert("email".into(), "Owner@Example.com".into())));
    verifier().verify(&team.token(&claims)).await.unwrap();
}

#[tokio::test]
#[serial]
async fn bad_tokens_are_refused() {
    let team = team();
    team.reset();
    let verifier = verifier();
    let cases: Vec<(&str, Value)> = vec![
        ("wrong audience", changed(team, |c| drop(c.insert("aud".into(), serde_json::json!(["another-app"]))))),
        ("no audience", changed(team, |c| drop(c.remove("aud")))),
        ("wrong issuer", changed(team, |c| drop(c.insert("iss".into(), "https://evil.cloudflareaccess.com".into())))),
        ("no issuer", changed(team, |c| drop(c.remove("iss")))),
        ("expired", changed(team, |c| drop(c.insert("exp".into(), (now() - 120).into())))),
        ("no expiry", changed(team, |c| drop(c.remove("exp")))),
        ("not yet valid", changed(team, |c| drop(c.insert("nbf".into(), (now() + 300).into())))),
        ("another email", changed(team, |c| drop(c.insert("email".into(), "someone@example.com".into())))),
        ("no email", changed(team, |c| drop(c.remove("email")))),
        ("email of wrong type", changed(team, |c| drop(c.insert("email".into(), 42.into())))),
    ];
    for (name, claims) in cases {
        assert!(verifier.verify(&team.token(&claims)).await.is_err(), "{name}: bad token accepted");
    }
}

#[tokio::test]
#[serial]
async fn a_small_clock_skew_is_tolerated() {
    let team = team();
    team.reset();
    let claims = changed(team, |c| drop(c.insert("exp".into(), (now() - 10).into())));
    verifier().verify(&team.token(&claims)).await.unwrap();
}

#[tokio::test]
#[serial]
async fn forged_tokens_are_refused() {
    let team = team();
    team.reset();
    let verifier = verifier();
    let claims = team.claims();
    for (name, token) in [
        ("missing", String::new()),
        ("garbage", "not-a-jwt".to_owned()),
        ("unknown key", team.token_signed_by_stranger(&claims)),
        ("HMAC with the public key", team.token_hs256(&claims)),
        ("alg none", team.token_none(&claims)),
    ] {
        assert!(verifier.verify(&token).await.is_err(), "{name}: forged token accepted");
    }
}

#[tokio::test]
#[serial]
async fn a_new_key_of_the_team_is_fetched_on_first_sight() {
    let team = team();
    team.reset();
    let verifier = verifier();
    verifier.verify(&team.valid_token()).await.unwrap();

    team.rotate();

    verifier.verify(&team.valid_token()).await.expect("token signed with the rotated key refused");
    assert_eq!(team.fetches(), 2);
}

#[tokio::test]
#[serial]
async fn unknown_keys_do_not_hammer_the_teams_certs() {
    let team = team();
    team.reset();
    let verifier = verifier();
    for _ in 0..5 {
        let _ = verifier.verify(&team.token_signed_by_stranger(&team.claims())).await;
    }
    assert!(team.fetches() <= 2, "certs fetched {} times for 5 unknown keys", team.fetches());
}

#[tokio::test]
#[serial]
async fn the_certs_are_cached() {
    let team = team();
    team.reset();
    let verifier = Arc::new(verifier());
    for _ in 0..3 {
        verifier.verify(&team.valid_token()).await.unwrap();
    }
    assert_eq!(team.fetches(), 1);
}

// Every request goes through the gate.

#[tokio::test]
#[serial]
async fn a_request_without_access_token_is_refused() {
    app(|request, _ctx| async move {
        for path in ["/", "/folders", "/notes?path=resources/reference/Guide.md", "/static/loco.css", "/nope"] {
            let res = request.get(path).await;
            assert_eq!(res.status_code(), 403, "{path}");
            assert!(!res.text().contains("Projet Alpha"), "{path}");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_forged_or_foreign_token_is_refused() {
    app(|request, _ctx| async move {
        let team = team();
        let claims = team.claims();
        let mut foreign = claims.clone();
        foreign["aud"] = serde_json::json!(["another-app"]);
        let mut stranger = claims.clone();
        stranger["email"] = "someone@example.com".into();
        for (name, token) in [
            ("stranger key", team.token_signed_by_stranger(&claims)),
            ("hs256", team.token_hs256(&claims)),
            ("none", team.token_none(&claims)),
            ("other app", team.token(&foreign)),
            ("other person", team.token(&stranger)),
        ] {
            let res = request.get("/").add_header(HEADER, token).await;
            assert_eq!(res.status_code(), 403, "{name}");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_valid_token_of_the_team_opens_the_cockpit() {
    app(|request, _ctx| async move {
        let res = request.get("/").signed_in().await;
        assert_eq!(res.status_code(), 200);
        assert!(res.text().contains("Todos"));
        assert_eq!(request.get("/static/loco.css").signed_in().await.status_code(), 200);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn healthz_answers_without_token() {
    app(|request, _ctx| async move {
        let res = request.get("/healthz").await;
        assert_eq!(res.status_code(), 200);
        let body: Value = res.json();
        assert_eq!(body["status"], "ok");
        assert!(body["version"].is_string());
        assert_eq!(request.method(axum::http::Method::HEAD, "/healthz").await.status_code(), 200);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn only_reading_healthz_skips_the_token() {
    app(|request, _ctx| async move {
        assert_eq!(request.post("/healthz").await.status_code(), 403);
        assert_eq!(request.get("/healthz/x").await.status_code(), 403);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn every_answer_carries_the_security_headers() {
    app(|request, _ctx| async move {
        for res in [
            request.get("/").signed_in().await,
            request.get("/").await,
            request.get("/healthz").await,
            request.get("/static/loco.css").signed_in().await,
            request.get("/nope").signed_in().await,
            request.get("/").add_header("host", "evil.example").await,
        ] {
            let csp = res.header("content-security-policy");
            let csp = csp.to_str().unwrap();
            assert!(csp.contains("default-src 'self'"));
            assert!(csp.contains("script-src 'self'") && !csp.contains("unsafe-inline"));
            assert!(csp.contains("frame-ancestors 'none'"));
            assert_eq!(res.header("x-content-type-options"), "nosniff");
            assert_eq!(res.header("x-frame-options"), "DENY");
            assert_eq!(res.header("referrer-policy"), "same-origin");
            assert!(res.header("strict-transport-security").to_str().unwrap().starts_with("max-age="));
            assert!(res.maybe_header("permissions-policy").is_some());
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_home_page_loads_no_third_party_resource() {
    app(|request, _ctx| async move {
        let html = request.get("/").signed_in().await.text();
        assert!(!html.contains("src=\"http"), "{html}");
        assert!(!html.contains("href=\"http"), "{html}");
        assert!(!html.contains("<script>"), "inline script");
        assert!(!html.contains("style=\""), "inline style");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_write_from_another_site_is_refused() {
    app(|request, _ctx| async move {
        let cross = request.post("/").signed_in().add_header("sec-fetch-site", "cross-site").await;
        assert_eq!(cross.status_code(), 403);
        let origin = request.post("/").signed_in().add_header("origin", "https://evil.example").await;
        assert_eq!(origin.status_code(), 403);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn only_the_cockpit_hosts_are_served() {
    app(|request, _ctx| async move {
        assert_eq!(request.get("/").signed_in().add_header("host", "evil.example").await.status_code(), 400);
        assert_eq!(request.get("/healthz").add_header("host", "evil.example").await.status_code(), 400);
        for host in ["cockpit-loco.example.com", "127.0.0.1:4387", "localhost"] {
            assert_eq!(request.get("/").signed_in().add_header("host", host).await.status_code(), 200, "{host}");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn there_is_no_signup_nor_login() {
    app(|request, _ctx| async move {
        for path in ["/api/auth/register", "/api/auth/login", "/api/auth/current", "/api/auth/magic-link"] {
            assert_eq!(request.get(path).signed_in().await.status_code(), 404, "{path}");
            let post = request.post(path).signed_in().await.status_code();
            assert!(post == 404 || post == 405, "{path}: {post}");
        }
    })
    .await;
}
