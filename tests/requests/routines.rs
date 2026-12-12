use cockpit_loco::brain::hash_line;
use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{SignedIn, app, before, submit};

#[tokio::test]
#[serial]
async fn the_routines_page_groups_todays_routines_by_part_of_the_day() {
    app(|request, _ctx| async move {
        let res = request.get("/routines").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let html = res.text();
        assert!(!html.contains("Family dinner"));
        assert!(before(&html, "Matin", "Stretch"));
        assert!(before(&html, "Stretch", "Après-midi"));
        assert!(before(&html, "Après-midi", "Soir"));
        assert!(before(&html, "Soir", "N’importe quand"));
        assert!(before(&html, "N’importe quand", "Daily standup"));
        assert!(before(&html, "Pas aujourd’hui", "Weekly review"), "{html}");
    })
    .await;
}

#[tokio::test]
#[serial]
async fn validating_a_routine_writes_the_routine_log() {
    let copy = Copy::new();
    let alpha = "projects/alpha/Roadmap.md";
    let source = copy.read(alpha);
    let (index, line) = source.split('\n').enumerate().find(|(_, line)| line.contains("Daily standup")).unwrap();
    let (id, hash) = (format!("{alpha}#{index}"), hash_line(line));

    app(|request, _ctx| async move {
        let page = submit(&request, "/checkins", "/routines", &[("id", &id), ("hash", &hash), ("done", "1")]).await;
        assert!(page.contains("Validée : Daily standup"), "{page}");
        assert!(page.contains("class=\"r-row done\""), "{page}");
    })
    .await;
    assert!(copy.read("projects/alpha/Routine Log.md").contains("- 2026-12-07 · Daily standup\n"));
}
