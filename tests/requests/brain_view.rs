use serial_test::serial;

use crate::support::{EnvGuard, SignedIn, app, before};

#[tokio::test]
#[serial]
async fn the_brain_home_shows_where_to_start_and_its_health() {
    app(|request, _ctx| async move {
        let res = request.get("/brain").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let html = res.text();
        assert!(!html.contains("Passport"));
        assert!(before(&html, "Par où commencer", "Atomic Habits"), "{html}");
        assert!(
            html.contains("resources%2Fsources%2F2026-12-01%20A%20talk.md") || html.contains("2026-12-01+A+talk.md")
        );
        assert!(html.contains("Missing"), "broken link shown");
        assert!(html.contains("Projets"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_brain_tree_hides_private_parts() {
    app(|request, _ctx| async move {
        let page = request.get("/brain/tree").signed_in().await.text();
        let html = &page[page.find("class=\"br-side").unwrap()..];
        assert!(!html.contains("areas%2Ffinance"));
        assert!(!html.contains("Passport"));
        assert!(before(html, "Projets", "Domaines"), "{html}");
        assert!(html.contains("Guide"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_brain_search_filters_by_scope() {
    app(|request, _ctx| async move {
        let html = request.get("/brain/search?q=habits&scope=books").signed_in().await.text();
        assert_eq!(html.matches("class=\"hit\"").count(), 1, "{html}");
        assert!(html.contains("Atomic Habits"));
        assert!(
            html.contains("value=\"books\" selected") || html.contains("aria-current=\"true\"><span>Livres</span>")
        );
        let odd = request.get("/brain/search?q=habits&scope=nope").signed_in().await.text();
        assert!(odd.contains("aria-current=\"true\"><span>Tout</span>"), "{odd}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_brain_map_can_hide_the_private() {
    let _private = EnvGuard::set("BRAIN_SHOW_PRIVATE", "true");
    app(|request, _ctx| async move {
        let shown = request.get("/brain/map").signed_in().await.text();
        assert!(shown.contains("<svg"));
        assert!(shown.contains("areas%2Ffinance%2FAbout.md"), "{shown}");
        let hidden = request.get("/brain/map?private=hide").signed_in().await.text();
        assert!(!hidden.contains("areas%2Ffinance%2FAbout.md"));
        assert!(hidden.contains("<circle"));
    })
    .await;
}
