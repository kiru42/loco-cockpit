use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{SignedIn, app, before, submit};

const FILE: &str = "resources/bookmarks/Bookmarks.md";

#[tokio::test]
#[serial]
async fn favoris_show_pinned_first_then_folders() {
    app(|request, _ctx| async move {
        let res = request.get("/bookmarks").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let page = res.text();
        let html = &page[page.find("<main").unwrap()..];
        assert!(!html.contains("Une note en prose"));
        assert!(before(html, "Épinglés", "Pinned tool"));
        let html = &html[html.find("Épinglés").unwrap()..];
        assert!(before(html, "Pinned tool", "0 INBOX"));
        assert!(before(html, "0 INBOX", "Example news"));
        assert!(before(html, "Tech", "go.example.dev"), "{html}");
        assert!(html.contains("href=\"https://news.example.com\""));
        assert!(html.contains("rel=\"noopener noreferrer\""));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_favori_is_added_to_the_inbox_then_moved_keeping_its_fields_with_annuler() {
    let copy = Copy::new();
    let dir = copy.dir.clone();
    app(|request, _ctx| async move {
        let page = submit(
            &request,
            "/bookmarks",
            "/bookmarks",
            &[("action", "add"), ("url", "new.example.com/page"), ("title", "New page")],
        )
        .await;
        assert!(page.contains("Favoris mis à jour : New page"), "{page}");
        assert!(page.contains("href=\"https://new.example.com/page\""));

        let page = submit(
            &request,
            "/bookmarks",
            "/bookmarks",
            &[("action", "move"), ("n", "2"), ("item", "https://go.example.dev"), ("folder", "0 INBOX")],
        )
        .await;
        let got = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(
            got.contains("## 0 INBOX\n\n- [Example news](https://news.example.com)\n- [New page](https://new.example.com/page)\n- [Go docs](https://go.example.dev) [goal:: W-1] [project:: projects/alpha] [problem:: 2]\n\n## 3 RESOURCES"),
            "file:\n{got}"
        );
        let head = std::process::Command::new("git").arg("-C").arg(&dir).args(["rev-parse", "HEAD"]).output().unwrap();
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        assert!(page.contains(&format!("value=\"{head}\"")));
        submit(&request, "/undo", "/bookmarks", &[("sha", &head)]).await;

        let page = submit(
            &request,
            "/bookmarks",
            "/bookmarks",
            &[("action", "move"), ("n", "0"), ("item", "https://stale.example"), ("folder", "0 INBOX")],
        )
        .await;
        assert!(page.contains("La page n’était plus à jour : recharge et réessaie."), "{page}");
    })
    .await;
    assert!(copy.read(FILE).contains("## 3 RESOURCES"));
}
