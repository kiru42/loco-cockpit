use serial_test::serial;

use crate::support::{SignedIn, app};

#[tokio::test]
#[serial]
async fn the_app_can_be_installed_with_the_cockpit_icon() {
    app(|request, _ctx| async move {
        let manifest = request.get("/manifest.webmanifest").signed_in().await;
        assert_eq!(manifest.status_code(), 200);
        assert!(manifest.header("content-type").to_str().unwrap().starts_with("application/manifest+json"));
        let text = manifest.text();
        assert!(text.contains("\"short_name\": \"Cockpit Loco\""), "{text}");
        assert!(text.contains("/static/icons/icon-512.png"));
        assert_eq!(request.get("/static/icons/icon-192.png").signed_in().await.status_code(), 200);

        let page = request.get("/today").signed_in().await.text();
        assert!(page.contains("rel=\"manifest\""));
        assert!(page.contains("rel=\"apple-touch-icon\""));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn pages_seen_are_kept_offline_and_ticks_are_replayed() {
    app(|request, _ctx| async move {
        let sw = request.get("/sw.js").signed_in().await.text();
        assert!(sw.contains("networkFirst"), "pages: network first, the last copy offline");
        assert!(sw.contains("caches.open"));
        let js = request.get("/static/app.js").signed_in().await.text();
        assert!(js.contains("outbox"), "ticks queued offline");
        assert!(js.contains("addEventListener(\"online\""), "replayed when the network is back");
    })
    .await;
}
