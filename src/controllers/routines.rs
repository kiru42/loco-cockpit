use axum::Form;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::brain::{PARTS, TodoRef};
use crate::cockpit::Cockpit;
use crate::controllers::todos::{clip, day_title};
use crate::controllers::writes;
use crate::views;

fn part_label(part: &str) -> &'static str {
    match part {
        "morning" => "Matin",
        "afternoon" => "Après-midi",
        "evening" => "Soir",
        _ => "N’importe quand",
    }
}

/// Today's routines by part of the day, and the ones not due today.
#[debug_handler]
async fn index(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let today = cockpit.today();
    let reader = cockpit.brain();
    let mut all = views::blocking(move || reader.routines(today)).await?.map_err(|e| Error::string(&e.to_string()))?;
    all.sort_by(|a, b| a.name.cmp(&b.name));

    let (due, done) = all
        .iter()
        .filter(|r| r.due_today || r.done_today)
        .fold((0, 0), |(due, done), r| if r.done_today { (due, done + 1) } else { (due + 1, done) });
    let groups: Vec<_> = PARTS
        .iter()
        .map(|part| {
            let routines: Vec<_> = all.iter().filter(|r| (r.due_today || r.done_today) && r.part == *part).collect();
            json!({ "label": part_label(part), "routines": routines })
        })
        .collect();
    let later: Vec<_> = all.iter().filter(|r| !r.due_today && !r.done_today).collect();

    page.render(
        &v,
        "routines/index.html",
        "routines",
        json!({ "day": day_title(today), "groups": groups, "later": later, "due": due, "done": done }),
    )
}

#[derive(Debug, Deserialize)]
pub struct CheckinForm {
    id: String,
    hash: String,
    done: Option<String>,
    back: Option<String>,
}

/// Validates a routine for today, or takes the validation back.
#[debug_handler]
async fn checkin(State(ctx): State<AppContext>, Form(form): Form<CheckinForm>) -> Result<Response> {
    let today = Cockpit::of(&ctx)?.today();
    let routine = TodoRef { id: clip(&form.id, 1024), hash: clip(&form.hash, 40) };
    let done = matches!(form.done.as_deref(), Some("1" | "true" | "on"));
    let (text, outcome) =
        writes::run(&ctx, move |brain| (brain.todo_text(&routine), brain.check_in(&routine, today, done))).await?;
    let message = if done { format!("Validée : {text}") } else { format!("Plus validée aujourd’hui : {text}") };
    writes::done(outcome, &message, form.back.as_deref())
}

pub fn routes() -> Routes {
    Routes::new().add("/routines", get(index)).add("/checkins", post(checkin))
}
