use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode};
use axum::{Router, routing::post};
use cockpit_loco::recap;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serial_test::serial;

use crate::support::{EnvGuard, SignedIn, app, submit};

// a real P-256 public key and auth secret, as a browser's PushManager gives them (RFC 8291 test vector)
const P256DH: &str = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
const ENDPOINT: &str = "https://push.example.com/abc";

fn keys_file() -> EnvGuard {
    let file = std::env::temp_dir().join(format!("cockpit-loco-vapid-{}.json", std::process::id()));
    EnvGuard::set("PUSH_KEYS_FILE", &file.to_string_lossy())
}

#[tokio::test]
#[serial]
async fn notifications_are_turned_on_and_off_from_the_settings() {
    let _keys = keys_file();
    app(|request, _ctx| async move {
        let page = request.get("/settings").signed_in().await.text();
        assert!(page.contains("<b>0</b> appareil"), "{page}");
        assert!(page.contains("data-vapid=\"B"), "the public key is given to the page");

        let fields = [("endpoint", ENDPOINT), ("p256dh", P256DH), ("auth", AUTH)];
        let page = submit(&request, "/push/subscriptions", "/settings", &fields).await;
        assert!(page.contains("Notifications activées sur cet appareil."), "{page}");
        assert!(page.contains("<b>1</b> appareil"));
        let page = submit(&request, "/push/subscriptions", "/settings", &fields).await;
        assert!(page.contains("<b>1</b> appareil"), "same endpoint replaced");

        let page = submit(&request, "/push/subscriptions/delete", "/settings", &[("endpoint", ENDPOINT)]).await;
        assert!(page.contains("Notifications désactivées sur cet appareil."));
        assert!(page.contains("<b>0</b> appareil"));

        let page = submit(
            &request,
            "/push/subscriptions",
            "/settings",
            &[("endpoint", "http://evil/x"), ("p256dh", P256DH), ("auth", AUTH)],
        )
        .await;
        assert!(page.contains("Cette demande n’est pas valide."), "{page}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_evening_recap_goes_to_every_subscribed_browser() {
    let _keys = keys_file();
    let _evening = EnvGuard::set("COCKPIT_NOW", "2026-12-07T20:00:00Z");
    let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let status = Arc::new(Mutex::new(StatusCode::CREATED));
    let (keep, answer) = (seen.clone(), status.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let service = Router::new().route(
        "/abc",
        post(move |headers: HeaderMap| async move {
            let get = |name: &str| headers.get(name).map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
            keep.lock().unwrap().push((get("authorization"), get("content-encoding")));
            *answer.lock().unwrap()
        }),
    );
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });

    app(|_request, ctx| async move {
        ctx.db
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "INSERT INTO push_subscriptions (endpoint, p256dh, auth, created_at) VALUES (?, ?, ?, 0)",
                [format!("{base}/abc").into(), P256DH.into(), AUTH.into()],
            ))
            .await
            .unwrap();

        assert_eq!(recap::send_recap(&ctx).await.unwrap(), 1);
        let (authorization, encoding) = seen.lock().unwrap()[0].clone();
        assert!(authorization.starts_with("vapid t="), "{authorization}");
        assert_eq!(encoding, "aes128gcm");

        *status.lock().unwrap() = StatusCode::GONE;
        recap::send_recap(&ctx).await.unwrap();
        assert_eq!(recap::subscriptions(&ctx).await.unwrap(), 0, "a gone subscription is removed");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn without_an_agenda_the_load_has_no_busy_time() {
    app(|request, _ctx| async move {
        let html = request.get("/today").signed_in().await.text();
        assert!(html.contains("1h prévues · 30 min en retard · 6h libres · reste 4h30"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_agenda_counts_in_the_load_when_one_is_plugged_in() {
    let _agenda = EnvGuard::set("CALENDAR", "fixed");
    app(|request, _ctx| async move {
        let html = request.get("/today").signed_in().await.text();
        assert!(
            html.contains("1h prévues · 30 min en retard · 1h d’agenda · 6h libres · reste 3h30")
                || html.contains("1h prévues · 30 min en retard · 1h d&#39;agenda · 6h libres · reste 3h30"),
            "{html}"
        );
    })
    .await;
}
