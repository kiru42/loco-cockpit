use cockpit_loco::brain::{Change, Error};
use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{SignedIn, app, submit};

const ROADMAP: &str = "projects/alpha/Roadmap.md";

#[tokio::test]
#[serial]
async fn annuler_undoes_a_cockpit_commit() {
    let copy = Copy::new();
    let before = copy.read(ROADMAP);
    let commit = copy
        .brain()
        .apply(|tx| {
            tx.write(ROADMAP, &format!("{before}- [ ] x\n"))?;
            Ok::<_, Error>(Change::new(ROADMAP, "alpha", "add", "x"))
        })
        .unwrap();

    app(|request, _ctx| async move {
        let page = submit(&request, "/undo", "/folders", &[("sha", commit.sha.as_str())]).await;
        assert!(page.contains("Annulé."), "{page}");
    })
    .await;

    assert_eq!(copy.read(ROADMAP), before);
    assert!(copy.subject().starts_with("done: alpha: cockpit undo"));
}

#[tokio::test]
#[serial]
async fn annuler_refuses_a_commit_not_from_the_cockpit() {
    let copy = Copy::new();
    let head = copy.git(&["rev-parse", "HEAD"]);

    app(|request, _ctx| async move {
        let page = submit(&request, "/undo", "/", &[("sha", head.as_str())]).await;
        assert!(page.contains("Ce changement ne vient pas du cockpit : rien n’a été annulé."), "{page}");
    })
    .await;

    assert_eq!(copy.commits(), "1");
}

#[tokio::test]
#[serial]
async fn the_message_shows_once() {
    let copy = Copy::new();
    let head = copy.git(&["rev-parse", "HEAD"]);

    app(|request, _ctx| async move {
        let res = request.post("/undo").signed_in().form(&[("sha", head.as_str()), ("back", "/")]).await;
        let cookie = res.header("set-cookie").to_str().unwrap().split(';').next().unwrap().to_owned();
        let first = request.get("/").signed_in().add_header("cookie", cookie).await;
        assert!(first.header("set-cookie").to_str().unwrap().contains("Max-Age=0"), "the flash is not cleared");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn a_write_only_sends_back_inside_the_cockpit() {
    let _copy = Copy::new();
    app(|request, _ctx| async move {
        for back in ["https://evil.example/", "//evil.example/", "/\\evil.example"] {
            let res = request.post("/undo").signed_in().form(&[("sha", "abc1234"), ("back", back)]).await;
            assert_eq!(res.status_code(), 303);
            assert_eq!(res.header("location"), "/", "{back}");
        }
    })
    .await;
}
