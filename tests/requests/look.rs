//! #33: cockpit-loco wears the TS cockpit's look — its stylesheet, app shell and components.

use serial_test::serial;

use crate::support::{SignedIn, app};

/// The main pages and the view id the TS cockpit's CSS knows them by (`body[data-view]`).
const PAGES: [(&str, &str); 12] = [
    ("/", "timeline"),
    ("/today", "today"),
    ("/week", "planner"),
    ("/brain", "brain"),
    ("/brain/tree", "brain"),
    ("/brain/search?q=guide", "brain"),
    ("/notes?path=resources/reference/Guide.md", "brain"),
    ("/goals", "goals"),
    ("/routines", "routines"),
    ("/settings", "settings"),
    ("/whatsapp", "whatsapp"),
    ("/lists", "lists"),
];

#[tokio::test]
#[serial]
async fn every_page_wears_the_ts_cockpit_shell() {
    app(|request, _ctx| async move {
        for (path, view) in PAGES {
            let res = request.get(path).signed_in().await;
            assert_eq!(res.status_code(), 200, "{path}");
            let html = res.text();
            for landmark in [
                "href=\"/static/cockpit.css\"",
                "href=\"/static/night.css\"",
                "<aside id=\"side\" class=\"side\">",
                "<nav class=\"tabs\" aria-label=\"Vues\">",
                "<header class=\"top\">",
                "<h1 id=\"view-title\">",
                "<main class=\"wrap\">",
                "<div id=\"view\">",
                "<nav id=\"bnav\" class=\"bnav\" aria-label=\"Navigation\">",
                "id=\"plus\"",
                "<div id=\"toasts\" role=\"status\"",
            ] {
                assert!(html.contains(landmark), "{path}: {landmark}");
            }
            assert!(html.contains(&format!("<body data-view=\"{view}\">")), "{path}");
            assert_eq!(html.matches("class=\"nav-g\"").count(), 3, "{path}: Jour, Long terme, Ressources");
            assert!(html.contains("<use href=\"/static/icons.svg#"), "{path}: the cockpit's line icons");
        }
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_current_page_is_lit_in_the_side_navigation_and_the_tab_bar() {
    app(|request, _ctx| async move {
        let today = request.get("/today").signed_in().await.text();
        assert!(today.contains("data-view=\"today\" title=\"Aujourd’hui\" class=\"active\" aria-current=\"page\""));
        assert!(today.contains("<a href=\"/today\" data-view=\"today\" class=\"active\" aria-current=\"page\">"));

        let lists = request.get("/lists").signed_in().await.text();
        assert!(lists.contains("data-view=\"lists\" title=\"Listes\" class=\"active\""));
        assert!(
            lists.contains("id=\"bnav-more\" href=\"#plus\" aria-haspopup=\"menu\" class=\"active\""),
            "« Plus » holds Listes"
        );
    })
    .await;
}

#[tokio::test]
#[serial]
async fn pages_use_the_ts_cockpit_components() {
    app(|request, _ctx| async move {
        let today = request.get("/today").signed_in().await.text();
        for class in
            ["class=\"sec-n\">01</span>", "class=\"today-task", "class=\"tick\"", "class=\"load lv-", "class=\"w7-day"]
        {
            assert!(today.contains(class), "/today: {class}");
        }
        let timeline = request.get("/").signed_in().await.text();
        for class in ["class=\"panel bucket", "class=\"row-task", "class=\"chip est\"", "class=\"tt-more\""] {
            assert!(timeline.contains(class), "/: {class}");
        }
        let week = request.get("/week").signed_in().await.text();
        for class in ["class=\"planner", "class=\"p-day", "class=\"seg p-zoom\"", "class=\"ph-btn ph-step\""] {
            assert!(week.contains(class), "/week: {class}");
        }
        let brain = request.get("/brain").signed_in().await.text();
        assert!(brain.contains("class=\"br-search\"") && brain.contains("class=\"panel br-pan"), "/brain");
        let note = request.get("/notes?path=resources/reference/Guide.md").signed_in().await.text();
        assert!(note.contains("class=\"br-card\"") && note.contains("class=\"md-body note\""), "a note");
        let goals = request.get("/goals").signed_in().await.text();
        assert!(goals.contains("class=\"panel g-table\"") && goals.contains("class=\"goal-card"), "/goals");
        let settings = request.get("/settings").signed_in().await.text();
        assert_eq!(settings.matches("class=\"pal-card").count(), 21, "the 21 palettes as the TS cockpit's cards");
        assert!(settings.contains("role=\"switch\""), "« Suivre le système » is a switch");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_look_keeps_the_strict_csp() {
    app(|request, _ctx| async move {
        for (path, _) in PAGES {
            let html = request.get(path).signed_in().await.text();
            assert!(!html.contains(" style=\""), "{path}: no inline style (bar sizes are classes of bars.css)");
            assert!(!html.contains("<style"), "{path}");
            assert_eq!(
                html.matches("<script").count(),
                html.matches("<script src=").count(),
                "{path}: no inline script"
            );
        }
        for file in
            ["/static/cockpit.css", "/static/night.css", "/static/bars.css", "/static/loco.css", "/static/icons.svg"]
        {
            assert_eq!(request.get(file).signed_in().await.status_code(), 200, "{file}");
        }
        let font = request.get("/static/fonts/inter-latin-wght-normal.woff2").signed_in().await;
        assert_eq!(font.status_code(), 200, "self-hosted fonts");
    })
    .await;
}
