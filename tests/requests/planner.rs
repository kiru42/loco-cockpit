use cockpit_loco::brain::hash_line;
use serial_test::serial;

use crate::support::brain::Copy;
use crate::support::{SignedIn, app, before, submit};

#[tokio::test]
#[serial]
async fn today_shows_the_load_the_next_task_and_seven_days() {
    app(|request, _ctx| async move {
        let res = request.get("/today").signed_in().await;
        assert_eq!(res.status_code(), 200);
        let html = res.text();
        assert!(html.contains("1h prévues · 30 min en retard · 6h libres · reste 4h30"), "{html}");
        assert!(html.contains("class=\"load lv-ok\""));
        // the next task is highlighted in place, as in the TS cockpit (« Prochaine tâche », #256 there)
        assert!(html.contains("is-next\" role=\"group\" aria-label=\"Prochaine tâche : Write the overdue report\""));
        assert!(html.contains("2026-12-08"));
        let due = &html[html.find("id=\"due-now\"").unwrap()..];
        assert!(before(due, "Write the overdue report", "Call the bank today"));
    })
    .await;
}

#[tokio::test]
#[serial]
async fn the_planner_zooms_day_three_days_week_and_month() {
    app(|request, _ctx| async move {
        let days = |html: &str| html.matches(" data-day=").count();
        let week = request.get("/week").signed_in().await.text();
        assert_eq!(days(&week), 7);
        assert!(before(&week, "data-day=\"2026-12-07\"", "data-day=\"2026-12-13\""));
        assert!(week.contains("aria-current=\"true\"><span>Semaine</span>"));

        let day = request.get("/week?zoom=day&start=2026-12-08").signed_in().await.text();
        assert_eq!(days(&day), 1);
        assert!(day.contains("data-day=\"2026-12-08\""));

        let three = request.get("/week?zoom=3days").signed_in().await.text();
        assert_eq!(days(&three), 3);
        assert!(three.contains("start=2026-12-10"));
        assert!(three.contains("start=2026-12-04"));

        let month = request.get("/week?zoom=month").signed_in().await.text();
        assert_eq!(days(&month), 31);
        assert!(before(&month, "data-day=\"2026-12-01\"", "data-day=\"2026-12-31\""));
        assert_eq!(month.matches("class=\"p-day p-lead\"").count(), 1);

        let odd = request.get("/week?zoom=year").signed_in().await.text();
        assert_eq!(days(&odd), 7);
    })
    .await;
}

#[tokio::test]
#[serial]
async fn an_overloaded_day_is_red() {
    // Tuesday has 30 min free; the 2h beta moved there runs past it
    let copy = Copy::new();
    let alpha = "projects/alpha/Roadmap.md";
    let source = copy.read(alpha);
    let (index, line) = source.split('\n').enumerate().find(|(_, l)| l.starts_with("- [ ] Ship the beta ")).unwrap();
    let (id, hash) = (format!("{alpha}#{index}"), hash_line(line));
    app(|request, _ctx| async move {
        submit(&request, "/postponements", "/", &[("id", &id), ("hash", &hash), ("day", "2026-12-08")]).await;
        let html = request.get("/week?zoom=day&start=2026-12-08").signed_in().await.text();
        assert!(html.contains("class=\"load lv-over over\""), "{html}");
        assert!(html.contains("2h10 prévues · 30 min libres · dépasse de 1h40 — au-delà du temps libre"));
    })
    .await;
}
