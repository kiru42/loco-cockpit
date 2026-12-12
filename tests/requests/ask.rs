use axum::{Json, Router, routing::post};
use cockpit_loco::ask::{Claude, Error};
use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{EnvGuard, SignedIn, app};

fn fake_engine(text: &str) -> (EnvGuard, EnvGuard) {
    (EnvGuard::set("ASK_ENGINE", "fake"), EnvGuard::set("ASK_FAKE_TEXT", text))
}

#[tokio::test]
#[serial]
async fn a_question_gets_an_answer_citing_its_notes() {
    let _engine = fake_engine("Les petites habitudes se cumulent [1].");
    app(|request, _ctx| async move {
        let page = request.get("/ask").signed_in().await.text();
        assert!(page.contains("name=\"question\""));
        assert!(!page.contains("pas branché"));

        let res = request.post("/ask").signed_in().form(&[("question", "what about habits?")]).await;
        assert_eq!(res.status_code(), 200);
        let html = res.text();
        assert!(html.contains("Les petites habitudes se cumulent [1]."), "{html}");
        assert!(html.contains("resources%2Freference%2FBooks%2FBook+-+Atomic+Habits.md"), "{html}");
        assert!(html.contains("0,00 $") || html.contains("0.00"), "spend shown: {html}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn asking_is_refused_past_the_hourly_limit() {
    let _engine = fake_engine("ok [1]");
    let _limit = EnvGuard::set("ASK_PER_HOUR", "2");
    app(|request, _ctx| async move {
        for _ in 0..2 {
            let html = request.post("/ask").signed_in().form(&[("question", "habits")]).await.text();
            assert!(!html.contains("questions dans l’heure"));
        }
        let html = request.post("/ask").signed_in().form(&[("question", "habits")]).await.text();
        assert!(html.contains("Tu as déjà posé 2 questions dans l’heure : réessaie un peu plus tard."), "{html}");
        assert!(!html.contains("class=\"answer\""));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn asking_is_refused_past_the_monthly_cap() {
    let _engine = fake_engine("ok [1]");
    let _cap = EnvGuard::set("ASK_CAP_CENTS", "0");
    app(|request, _ctx| async move {
        let html = request.post("/ask").signed_in().form(&[("question", "habits")]).await.text();
        assert!(html.contains("Plafond du mois atteint : plus de question payante avant le mois prochain."), "{html}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn without_an_engine_asking_says_it_is_not_set_up_and_never_writes() {
    let copy = Copy::new();
    app(|request, _ctx| async move {
        let page = request.get("/ask").signed_in().await.text();
        assert!(page.contains("Demander au brain n’est pas branché sur cette instance."), "{page}");
        let html = request.post("/ask").signed_in().form(&[("question", "habits")]).await.text();
        assert!(html.contains("Demander au brain n’est pas branché sur cette instance."));
    })
    .await;
    assert_eq!(copy.commits(), "1");
}

#[tokio::test]
async fn claude_sends_the_key_from_its_file_and_counts_the_cost() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let keep = seen.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let api = Router::new().route(
        "/v1/messages",
        post(move |headers: axum::http::HeaderMap| async move {
            *keep.lock().unwrap() = headers.get("x-api-key").unwrap().to_str().unwrap().to_owned();
            Json(serde_json::json!({
                "content": [{ "type": "text", "text": "ok [1]" }],
                "usage": { "input_tokens": 1_000_000, "output_tokens": 0 },
            }))
        }),
    );
    tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("cockpit-loco-key-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("key");
    std::fs::write(&key, "sk-test\n").unwrap();

    let claude = Claude { key_file: key.to_string_lossy().into_owned(), model: String::new(), base_url: base.clone() };
    let reply = claude.complete("s", "u").await.unwrap();
    assert_eq!((reply.text.as_str(), reply.cost_usd), ("ok [1]", 1.0));
    assert_eq!(*seen.lock().unwrap(), "sk-test");

    let missing = Claude { key_file: "/nope".into(), model: String::new(), base_url: base };
    assert!(matches!(missing.complete("s", "u").await, Err(Error::NotConfigured)));
    std::fs::remove_dir_all(dir).unwrap();
}
