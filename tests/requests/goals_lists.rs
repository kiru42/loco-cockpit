use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{SignedIn, app, before, submit};

#[tokio::test]
#[serial]
async fn objectifs_show_each_pillars_goals() {
    app(|request, _ctx| async move {
        let res = request.get("/goals").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let page = res.text();
        let html = &page[page.find("<main").unwrap()..];
        assert!(before(html, "Work", "Health"), "{html}");
        assert!(html.contains("class=\"w-25\""), "W-1 at 25 %");
        assert!(html.contains("En avance sur le plan"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn recompenses_show_the_balance_karma_and_tiers() {
    app(|request, _ctx| async move {
        let html = request.get("/rewards").signed_in().await.text();
        assert!(!html.contains("Private done"));
        assert!(html.contains("<b>-15</b> points"), "{html}");
        assert!(html.contains("<b>25</b> Karma"));
        assert!(before(&html, "Loisirs", "Mario (58€)"));
        assert!(before(&html, "Switch 2 (492€)", "100 Karma"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_list_item_is_added_ticked_and_moved_with_annuler() {
    let copy = Copy::new();
    let file = "resources/lists/Shopping.md";
    let dir = copy.dir.clone();
    app(|request, _ctx| async move {
        let page =
            submit(&request, "/lists/items", "/lists", &[("file", file), ("action", "add"), ("text", "Tea")]).await;
        assert!(page.contains("Liste mise à jour : Tea"), "{page}");
        submit(
            &request,
            "/lists/items",
            "/lists",
            &[("file", file), ("action", "toggle"), ("n", "0"), ("item", "Milk")],
        )
        .await;
        let page = submit(
            &request,
            "/lists/items",
            "/lists",
            &[("file", file), ("action", "move"), ("n", "3"), ("to", "0"), ("item", "Tea")],
        )
        .await;
        let head = std::process::Command::new("git").arg("-C").arg(&dir).args(["rev-parse", "HEAD"]).output().unwrap();
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        assert!(page.contains(&format!("value=\"{head}\"")), "Annuler offered");
        let page = submit(&request, "/undo", "/lists", &[("sha", &head)]).await;
        assert!(page.contains("Annulé."));
    })
    .await;
    assert!(copy.read(file).starts_with("# Shopping\n\n- [x] Milk [done:: 2026-12-07]\n"), "{}", copy.read(file));
    assert!(copy.read(file).contains("- [ ] Tea\n"));
}
