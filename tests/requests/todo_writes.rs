use cockpit_loco::brain::hash_line;
use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{SignedIn, app, before, submit};

const ALPHA: &str = "projects/alpha/Roadmap.md";

fn todo_ref(copy: &Copy, text: &str) -> (String, String) {
    let source = copy.read(ALPHA);
    let (index, line) = source
        .split('\n')
        .enumerate()
        .find(|(_, line)| line.starts_with(&format!("- [ ] {text} ")))
        .unwrap_or_else(|| panic!("no line {text:?}"));
    (format!("{ALPHA}#{index}"), hash_line(line))
}

#[tokio::test]
#[serial]
async fn ticking_a_todo_writes_it_done_and_offers_annuler() {
    let copy = Copy::new();
    let (id, hash) = todo_ref(&copy, "Call the bank today");

    let dir = copy.dir.clone();
    app(|request, _ctx| async move {
        let page = submit(&request, "/completions", "/", &[("id", &id), ("hash", &hash)]).await;
        let head = std::process::Command::new("git").arg("-C").arg(&dir).args(["rev-parse", "HEAD"]).output().unwrap();
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        assert!(page.contains("Fait : Call the bank today"), "{page}");
        assert!(page.contains(&format!("name=\"sha\" value=\"{head}\"")), "no Annuler for {head}");
        let today = &page[page.find("id=\"tl-today\"").unwrap()..page.find("id=\"tl-next\"").unwrap()];
        assert!(!today.contains("Call the bank today"));

        let page = submit(&request, "/undo", "/", &[("sha", &head)]).await;
        assert!(page.contains("Call the bank today"));
    })
    .await;
    assert!(copy.read(ALPHA).contains("- [ ] Call the bank today [due:: 2026-12-07] [est:: 15m]"));
    assert_eq!(copy.commits(), "3");
}

#[tokio::test]
#[serial]
async fn creating_a_todo_adds_it_to_the_project() {
    let copy = Copy::new();
    app(|request, _ctx| async move {
        let page = submit(
            &request,
            "/todos",
            "/",
            &[("folder", "projects/beta"), ("text", "Send the invoice"), ("due", "2026-12-15"), ("est", "45m")],
        )
        .await;
        assert!(page.contains("Ajoutée : Send the invoice"), "{page}");
    })
    .await;
    assert!(copy.read("projects/beta/Roadmap.md").contains("- [ ] Send the invoice [due:: 2026-12-15] [est:: 45m]\n"));
    assert!(copy.subject().starts_with("done: beta: cockpit "), "{}", copy.subject());
}

#[tokio::test]
#[serial]
async fn creating_a_todo_refuses_a_bad_due() {
    let copy = Copy::new();
    app(|request, _ctx| async move {
        let page =
            submit(&request, "/todos", "/", &[("folder", "projects/beta"), ("text", "x"), ("due", "bientôt")]).await;
        assert!(page.contains("Cette demande n’est pas valide."), "{page}");
    })
    .await;
    assert_eq!(copy.commits(), "1");
}

#[tokio::test]
#[serial]
async fn postponing_moves_the_due() {
    let copy = Copy::new();
    let (id, hash) = todo_ref(&copy, "Ship the beta");
    app(|request, _ctx| async move {
        let page =
            submit(&request, "/postponements", "/", &[("id", &id), ("hash", &hash), ("day", "2026-12-22")]).await;
        assert!(page.contains("Reportée au 22 déc. : Ship the beta"), "{page}");
    })
    .await;
    assert!(copy.read(ALPHA).contains("- [ ] Ship the beta [due:: 2026-12-22] [est:: 2h]"));
}

#[tokio::test]
#[serial]
async fn editing_a_todo_rewrites_it() {
    let copy = Copy::new();
    let (id, hash) = todo_ref(&copy, "Ship the beta");
    app(|request, _ctx| async move {
        let page = submit(
            &request,
            "/todos/edit",
            "/",
            &[("id", &id), ("hash", &hash), ("text", "Ship the beta v2"), ("due", "2027-01"), ("est", "3h")],
        )
        .await;
        assert!(page.contains("Modifiée : Ship the beta v2"), "{page}");
    })
    .await;
    assert!(copy.read(ALPHA).contains("- [ ] Ship the beta v2 [due:: 2027-01] [est:: 3h]"));
}

#[tokio::test]
#[serial]
async fn a_stale_todo_is_refused_with_a_plain_reason() {
    let copy = Copy::new();
    app(|request, _ctx| async move {
        let id = format!("{ALPHA}#4");
        let page = submit(&request, "/completions", "/", &[("id", &id), ("hash", "000000000000")]).await;
        assert!(page.contains("La page n’était plus à jour : recharge et réessaie."), "{page}");
    })
    .await;
    assert_eq!(copy.commits(), "1");
}

#[tokio::test]
#[serial]
async fn the_home_page_offers_the_actions() {
    app(|request, _ctx| async move {
        let html = request.get("/").signed_in().await.text();
        assert!(html.contains("action=\"/completions\""));
        assert!(html.contains("action=\"/postponements\""));
        assert!(html.contains("action=\"/todos/edit\""));
        assert!(html.contains("value=\"projects/alpha/Roadmap.md#4\""), "{html}");
        assert!(before(&html, "Demain", "2026-12-08") || html.contains("value=\"2026-12-08\">Demain"));
        assert!(before(&html, "Nouvelle todo", "Beta — a paused project"));
    })
    .await;
}
