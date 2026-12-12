use std::process::Command;

use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{SignedIn, app, before, submit};

/// Appends text to a brain file and commits it on the given day.
fn commit_at(copy: &Copy, file: &str, text: &str, day: &str) {
    let old = copy.read(file);
    copy.write(file, &format!("{old}{text}"));
    let at = format!("{day}T10:00:00Z");
    for args in [
        vec!["add", "--", file],
        vec!["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "-m", "hand edit"],
    ] {
        let status = Command::new("git")
            .arg("-C")
            .arg(&copy.dir)
            .args(args)
            .env("GIT_AUTHOR_DATE", &at)
            .env("GIT_COMMITTER_DATE", &at)
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[tokio::test]
#[serial]
async fn echanger_ticks_the_reward_and_logs_the_points_in_one_commit_with_annuler() {
    let copy = Copy::new();
    let (jeux, log) = ("resources/lists/Jeux.md", "resources/lists/Points Log.md");
    let dir = copy.dir.clone();
    let git = move |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };

    app(|request, _ctx| async move {
        let page = request.get("/rewards").signed_in().await.text();
        assert!(page.contains("action=\"/rewards/redemptions\""), "Échanger offered");
        let redeem = |n: &'static str, item: &'static str| {
            let request = &request;
            async move {
                submit(request, "/rewards/redemptions", "/rewards", &[("file", jeux), ("n", n), ("item", item)]).await
            }
        };
        assert!(redeem("1", "Mario (58€)").await.contains("Pas assez de points pour cet échange."));
        assert!(redeem("0", "Switch 2 (492€)").await.contains("Cette demande n’est pas valide."));

        commit_at(&copy, log, "- 2026-12-02 · +300 · Bonus · Test\n", "2026-12-02");
        let page = redeem("1", "Mario (58€)").await;
        let head = git(&["rev-parse", "HEAD"]);
        assert!(page.contains("Échangé : Mario (58€) (-232 pts)"), "{page}");
        assert!(page.contains(&format!("value=\"{head}\"")));
        assert!(page.contains("<b>53</b> points"), "{page}");
        assert!(copy.read(jeux).contains("- [x] Mario (58€) [done:: 2026-12-07]\n"));
        assert!(copy.read(log).ends_with("- 2026-12-07 · -232 · Loisirs · Mario (58€)\n"));
        let files = git(&["show", "--name-only", "--format=", &head]);
        assert_eq!(files.lines().count(), 2, "one commit, two files: {files:?}");

        let page = submit(&request, "/undo", "/rewards", &[("sha", &head)]).await;
        assert!(page.contains("<b>285</b> points"), "{page}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn revue_lists_old_todos_and_brain_lines_to_fix() {
    let copy = Copy::new();
    let file = "projects/alpha/Roadmap.md";
    commit_at(&copy, file, "- [ ] Old idea [est:: 10m]\n- [ ] Old but kept [kept:: 2026-12-01]\n", "2026-10-01");
    commit_at(
        &copy,
        file,
        "- [ ] Bad slot [slot:: whenever]\n- [ ] Bad when [every:: day] [when:: lunchtime]\n- [ ] Unknown goal [goal:: Z-9]\n",
        "2026-12-06",
    );
    app(|request, _ctx| async move {
        let res = request.get("/review").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let page = res.text();
        let html = &page[page.find("<main").unwrap()..];
        let triage = &html[html.find("id=\"triage\"").unwrap()..html.find("id=\"issues\"").unwrap()];
        assert!(triage.contains("Old idea") && triage.contains("67 jours"), "{triage}");
        assert!(!triage.contains("Old but kept"));
        let issues = &html[html.find("id=\"issues\"").unwrap()..];
        assert!(before(issues, "Bad slot", "moment de la journée illisible : whenever"));
        assert!(before(issues, "Bad when", "moment de la journée illisible : lunchtime"));
        assert!(before(issues, "Unknown goal", "objectif inconnu : Z-9"));
        assert!(issues.contains("Projet Alpha"));
    })
    .await;
}
