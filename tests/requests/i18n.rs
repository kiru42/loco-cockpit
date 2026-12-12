use serial_test::serial;

use crate::support::{SignedIn, app};

fn cookie_of(res: &axum_test::TestResponse) -> String {
    res.header("set-cookie").to_str().unwrap().split(';').next().unwrap().to_owned()
}

#[tokio::test]
#[serial]
async fn the_language_is_french_by_default_and_kept_in_a_cookie() {
    app(|request, _ctx| async move {
        let fr = request.get("/today").signed_in().await.text();
        assert!(fr.contains("<html lang=\"fr\""));
        assert!(fr.contains("Prochaine tâche"));

        let res = request.post("/settings/language").signed_in().form(&[("lang", "en"), ("back", "/settings")]).await;
        assert_eq!(res.status_code(), 303);
        assert_eq!(res.header("location"), "/settings");
        let cookie = cookie_of(&res);
        assert_eq!(cookie, "lang=en");

        let res = request.post("/settings/language").signed_in().form(&[("lang", "de"), ("back", "/settings")]).await;
        assert!(res.header("set-cookie").to_str().unwrap().contains("Max-Age=0"), "an unknown language is dropped");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn every_page_speaks_english_when_asked() {
    app(|request, _ctx| async move {
        for path in [
            "/today",
            "/",
            "/week",
            "/routines",
            "/brain",
            "/goals",
            "/rewards",
            "/lists",
            "/review",
            "/bookmarks",
            "/settings",
            "/ask",
            "/folders",
        ] {
            let html = request.get(path).signed_in().add_header("cookie", "lang=en").await.text();
            assert!(html.contains("<html lang=\"en\""), "{path}: {}", &html[..html.len().min(400)]);
            for french in [
                "Aujourd",
                "Semaine",
                "Récompenses",
                "Réglages",
                "Objectifs",
                "prévues",
                " libres",
                "Annuler",
                "Rien à",
                "Nouvelle todo",
                "Reporter",
            ] {
                let main = &html[html.find("<body").unwrap()..];
                let visible = strip_values(main);
                assert!(!visible.contains(french), "{path}: « {french} » left in English page:\n{visible}");
            }
        }
        let today = request.get("/today").signed_in().add_header("cookie", "lang=en").await.text();
        assert!(today.contains("1h planned · 30 min late · 6h free · 4h30 left"), "{today}");
        assert!(today.contains(">Today<"));
    })
    .await;
}

/// The page without attribute values a form sends back (todo texts, ids) — only what is read on screen.
fn strip_values(html: &str) -> String {
    let re =
        regex::Regex::new(r#" (value|name|href|action|id|class|data-[a-z-]+|method|type|for|rel)="[^"]*""#).unwrap();
    re.replace_all(html, "").into_owned()
}

#[tokio::test]
#[serial]
async fn a_palette_is_chosen_and_follows_the_system_with_a_night_one() {
    app(|request, _ctx| async move {
        let html = request.get("/today").signed_in().await.text();
        assert!(html.contains("data-palette=\"creme\""));
        assert!(html.contains("data-night=\"nuit\""), "follows the system by default");
        assert!(html.contains("/static/cockpit.css") && html.contains("/static/night.css"));

        let res = request
            .post("/settings/theme")
            .signed_in()
            .form(&[("palette", "sauge"), ("night", "nuit"), ("follow", "0"), ("back", "/settings")])
            .await;
        assert_eq!(res.status_code(), 303);
        let cookie = cookie_of(&res);
        let html = request.get("/settings").signed_in().add_header("cookie", cookie).await.text();
        assert!(html.contains("data-palette=\"sauge\""), "{html}");
        assert!(!html.contains("data-night="));
        assert!(html.contains("Sauge &amp; terracotta"));

        let res = request.post("/settings/theme").signed_in().form(&[("palette", "nope"), ("back", "/settings")]).await;
        let html = request.get("/today").signed_in().add_header("cookie", cookie_of(&res)).await.text();
        assert!(html.contains("data-palette=\"creme\""), "an unknown palette falls back");
    })
    .await;
}
