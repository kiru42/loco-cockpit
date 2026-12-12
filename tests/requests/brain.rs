use serial_test::serial;

use crate::support::{EnvGuard, SignedIn, app, before};

// config/test.yaml freezes the clock on Monday 2026-12-07 09:00 UTC and reads tests/fixtures/brain.

#[tokio::test]
#[serial]
async fn the_home_page_lists_dated_todos_by_day() {
    app(|request, _ctx| async move {
        let res = request.get("/").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let html = res.text();

        assert!(html.contains("lundi 7 décembre"), "{html}");
        assert!(before(&html, "En retard", "Month deadline"));
        assert!(before(&html, "Month deadline", "Write the overdue report"));
        assert!(html.contains("1 déc."));
        assert!(html.contains("Projet Alpha"));
        assert!(before(&html, "Write the overdue report", "id=\"tl-today\""));
        assert!(before(&html, "Book the doctor", "Call the bank today"));
        assert!(html.contains("5 min"));
        assert!(before(&html, "À venir", "Ship the beta"));
        assert!(html.contains("T1 2027"));
        assert!(html.contains("<b>1</b> sans échéance"), "{html}");
        assert!(!html.to_lowercase().contains("secret"));
        assert!(!html.contains("[due::"), "brain syntax on screen");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_home_page_shows_private_todos_only_when_asked() {
    let _private = EnvGuard::set("BRAIN_SHOW_PRIVATE", "true");
    app(|request, _ctx| async move {
        let res = request.get("/").signed_in().await;
        assert_eq!(res.status_code(), 200);
        assert!(res.text().contains("Family secret todo"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_folders_page_lists_areas_and_projects() {
    app(|request, _ctx| async move {
        let res = request.get("/folders").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let html = res.text();

        assert!(!html.contains("Famille"));
        assert!(html.contains("Santé"));
        assert!(html.contains("/notes?path=areas%2Fhealth%2FAbout.md"), "{html}");
        assert!(before(&html, "Beta — a paused project", "Projet Alpha"));
        assert!(html.contains("Le projet alpha, un projet de test"));
        assert!(html.contains("5 todos"));
        assert!(html.contains("en pause"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_note_renders_as_html() {
    app(|request, _ctx| async move {
        let res = request.get("/notes?path=resources/reference/Guide.md").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let html = res.text();

        assert!(html.contains("<h1>Guide</h1>") || html.contains(">Guide</h1>"), "{html}");
        assert!(html.contains("resources"));
        assert!(html.contains("<strong>bold</strong>"));
        assert!(html.contains("/notes?path="), "in-app links stay in the app");
        assert!(!html.contains("<script>alert"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn private_and_unsafe_notes_are_refused() {
    app(|request, _ctx| async move {
        for path in [
            "/notes?path=areas/family/About.md",
            "/notes?path=../../README.md",
            "/notes?path=areas/health/files/Secret%20scan.md",
            "/notes?path=projects/alpha/Nope.md",
        ] {
            let res = request.get(path).signed_in().await;
            assert_eq!(res.status_code(), 404, "{path}");
            assert!(!res.text().contains("secret"), "{path}");
        }
        assert_eq!(request.get("/notes").signed_in().await.status_code(), 400);
    })
    .await;
}
