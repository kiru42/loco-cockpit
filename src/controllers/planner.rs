use axum::extract::Query;
use jiff::ToSpan;
use jiff::civil::Date;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::brain::{self, Todo};
use crate::cockpit::Cockpit;
use crate::controllers::todos::{cards, day_title};
use crate::views;

const SHORT_DAYS: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];

fn add_days(day: Date, n: i64) -> Date {
    day.checked_add(n.days()).unwrap_or(day)
}

fn add_months(day: Date, n: i32) -> Date {
    day.checked_add(n.months()).unwrap_or(day)
}

/// `part` of `scale` as a whole percent (0–100), the width class of a load bar's segment (`w-N`, `cap-N`).
fn pct(part: i64, scale: i64) -> i64 {
    if part <= 0 { 0 } else { ((part * 100 + scale / 2) / scale).clamp(1, 100) }
}

/// The phrase of a load cut into its parts, each with the legend colour of the TS cockpit (`lp-own`, `lp-late`…).
fn phrase_parts(phrase: &str) -> Vec<Value> {
    phrase
        .split(" · ")
        .map(|text| {
            let kind = if text.contains("prévu") {
                "own"
            } else if text.contains("en retard") {
                "late"
            } else if text.contains("agenda") {
                "busy"
            } else if text.contains("libres") {
                "cap"
            } else {
                "rest"
            };
            json!({ "kind": kind, "text": text })
        })
        .collect()
}

/// A day's load as the templates use it: the phrase, the level, the bar, and its todos when asked.
fn load_view(load: &brain::Load, today: Date, with_items: bool) -> Value {
    let day = brain::valid_day(&load.day).unwrap_or(today);
    let items: Vec<Todo> = load.items.clone().unwrap_or_default();
    let scale = load.cap.max(load.total).max(1);
    json!({
        "day": load.day,
        "label": format!("{} {}", SHORT_DAYS[usize::from(day.weekday().to_monday_zero_offset().unsigned_abs())], day.day()),
        "today": day == today,
        "past": day < today,
        "phrase": load.phrase,
        "figure": load.figure,
        "level": load.level,
        "total": load.total,
        "cap": load.cap.max(0),
        "cap_pct": pct(load.cap.max(0), scale),
        "own_pct": pct(load.own, scale),
        "busy_pct": pct(load.busy, scale),
        "late_pct": pct(load.late, scale),
        "parts": phrase_parts(&load.phrase),
        "items": if with_items { cards(&items) } else { Vec::new() },
        "routines": if with_items { load.routine_items.clone().unwrap_or_default().into_iter().map(|r| r.name).collect() } else { Vec::new() },
    })
}

const WEEKDAYS: [&str; 7] = ["Lun.", "Mar.", "Mer.", "Jeu.", "Ven.", "Sam.", "Dim."];

/// A load as « 7 jours » writes it over its column: « 1h25 », « 35m », « — » for nothing.
fn compact(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, 0) => "—".to_owned(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}"),
    }
}

/// « 7 jours » (the TS cockpit's weekCard): one column per day on ONE minute scale — its free time an outlined column,
/// its load a bar inside, split into agenda, todos and routines, late.
fn seven_days(loads: &[brain::Load], today: Date) -> Vec<Value> {
    let scale = loads.iter().map(|l| l.cap.max(l.total)).max().unwrap_or(0).max(1);
    loads
        .iter()
        .map(|load| {
            let day = brain::valid_day(&load.day).unwrap_or(today);
            let total = load.total.max(1);
            let mut view = load_view(load, today, false);
            view["w7"] = json!({
                "n": compact(load.total),
                "lab": WEEKDAYS[usize::from(day.weekday().to_monday_zero_offset().unsigned_abs())],
                "cap": pct(load.cap.max(0), scale),
                "tot": pct(load.total, scale),
                "pl": pct(load.own, total),
                "ag": pct(load.busy, total),
                "late": pct(load.late, total),
            });
            view
        })
        .collect()
}

/// « Aujourd'hui »: today's load against the free time, the next task, the 7 next days, what is due now.
#[debug_handler]
async fn today(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let today = cockpit.today();
    let reader = cockpit.brain();
    let (mut planner, folders) =
        views::blocking(move || Ok::<_, brain::Error>((reader.planner(today)?, reader.folders()?)))
            .await?
            .map_err(|e| Error::string(&e.to_string()))?;
    planner.busy = cockpit.busy();

    let loads: Vec<_> = (0..7).map(|i| planner.day(add_days(today, i))).collect();
    let week = seven_days(&loads, today);
    let load = planner.day(today);
    let t = today.to_string();
    let (mut due_now, mut focus): (Vec<Todo>, Vec<Todo>) = (Vec::new(), Vec::new());
    for todo in &planner.todos {
        let overdue = brain::period(&todo.due).is_some_and(|(_, end)| end < today);
        if todo.doing {
            focus.push(todo.clone());
        } else if overdue || todo.due == t || (!todo.plan.is_empty() && todo.plan <= t) {
            let mut todo = todo.clone();
            todo.due_label = brain::due_label(&todo.due, today);
            due_now.push(todo);
        }
    }
    due_now.sort_by_key(|todo| -brain::score(todo, today).0);
    // a todo late before today is red, one due today the accent (the TS cockpit's due chip: overdue / soon)
    let due_now_cards: Vec<Value> = cards(&due_now)
        .into_iter()
        .zip(&due_now)
        .map(|(mut card, todo)| {
            let late = brain::period(&todo.due).is_some_and(|(_, end)| end < today);
            card["tone"] = json!(if late { "late" } else { "today" });
            card
        })
        .collect();
    let next = planner.next().map(|(mut todo, why)| {
        todo.due_label = brain::due_label(&todo.due, today);
        json!({ "todo": cards(std::slice::from_ref(&todo))[0], "why": why.join(" · ") })
    });

    page.render(
        &v,
        "planner/today.html",
        "today",
        json!({
            "day": capitalised(&day_title(today)),
            "sub": format!("{} prévues sur {} de temps libre", brain::fmt_min(load.total), brain::fmt_min(load.cap.max(0))),
            "load": load_view(&load, today, false),
            "week": week,
            "due_now": due_now_cards,
            "focus": cards(&focus),
            "next": next,
            "moves": brain::moves(today),
            "folders": folders,
        }),
    )
}

#[derive(Debug, Deserialize)]
pub struct PlannerQuery {
    zoom: Option<String>,
    start: Option<String>,
}

/// The planner: the load and the content of each day, zoomed on a day, 3 days, a week or a month.
#[debug_handler]
async fn week(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
    Query(query): Query<PlannerQuery>,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let today = cockpit.today();
    let start = query.start.as_deref().and_then(brain::valid_day).unwrap_or(today);
    let zoom = query.zoom.as_deref().filter(|zoom| matches!(*zoom, "day" | "3days" | "month")).unwrap_or("week");
    let (first, n, prev, next) = match zoom {
        "day" => (start, 1, add_days(start, -1), add_days(start, 1)),
        "3days" => (start, 3, add_days(start, -3), add_days(start, 3)),
        "month" => {
            let first = start.first_of_month();
            (first, i64::from(first.days_in_month()), add_months(first, -1), add_months(first, 1))
        }
        _ => {
            let first = add_days(start, -i64::from(start.weekday().to_monday_zero_offset()));
            (first, 7, add_days(first, -7), add_days(first, 7))
        }
    };
    let reader = cockpit.brain();
    let mut planner =
        views::blocking(move || reader.planner(today)).await?.map_err(|e| Error::string(&e.to_string()))?;
    planner.busy = cockpit.busy();
    let days: Vec<_> = (0..n)
        .map(|i| {
            let mut load = planner.day(add_days(first, i));
            if let Some(items) = load.items.as_mut() {
                for todo in items {
                    todo.due_label = brain::due_label(&todo.due, today);
                }
            }
            load_view(&load, today, zoom != "month")
        })
        .collect();
    let lead = if zoom == "month" { first.weekday().to_monday_zero_offset() } else { 0 };
    let zooms: Vec<_> = [("day", "Jour"), ("3days", "3 jours"), ("week", "Semaine"), ("month", "Mois")]
        .iter()
        .map(|(key, label)| json!({ "key": key, "label": label, "current": *key == zoom }))
        .collect();

    let end = add_days(first, n - 1);
    let in_window = |due: &str| brain::period(due).is_some_and(|(from, to)| to >= first && from <= end);
    let (mut this_week, mut undated) = (Vec::new(), Vec::new());
    for todo in planner.todos.iter().filter(|todo| todo.plan.is_empty()) {
        let mut todo = todo.clone();
        todo.due_label = brain::due_label(&todo.due, today);
        if todo.due.is_empty() {
            undated.push(todo);
        } else if in_window(&todo.due) {
            this_week.push(todo);
        }
    }
    let planned: i64 = days.iter().filter_map(|day| day["total"].as_i64()).sum();
    let to_plan = this_week.len() + undated.len();
    let title = match zoom {
        "day" => capitalised(&day_title(first)),
        "month" => format!("{} {}", MONTHS[usize::from(first.month().unsigned_abs()) - 1], first.year()),
        _ if first.month() == end.month() => {
            format!("Semaine du {} au {} {}", first.day(), end.day(), short_month(end))
        }
        _ => format!("Semaine du {} {} au {} {}", first.day(), short_month(first), end.day(), short_month(end)),
    };
    let title = if zoom == "3days" { title.replacen("Semaine du", "Du", 1) } else { title };
    page.render(
        &v,
        "planner/week.html",
        "week",
        json!({
            "zoom": zoom,
            "zooms": zooms,
            "day": capitalised(&day_title(today)),
            "title": title,
            "short_title": match zoom { "day" => "Jour", "3days" => "3 jours", "month" => "Mois", _ => "Semaine" },
            "sub": format!("{} prévues · {to_plan} todo{} à planifier", brain::fmt_min(planned), if to_plan > 1 { "s" } else { "" }),
            "start": first.to_string(),
            "prev": prev.to_string(),
            "next": next.to_string(),
            "lead": (0..lead).collect::<Vec<_>>(),
            "days": days,
            "this_week": cards(&this_week),
            "undated": cards(&undated),
            "moves": brain::moves(today),
        }),
    )
}

const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// « déc. » (the TS cockpit's short month).
fn short_month(day: Date) -> &'static str {
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."]
        [usize::from(day.month().unsigned_abs()) - 1]
}

/// « Mardi 8 décembre » (the page's eyebrow).
pub fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

pub fn routes() -> Routes {
    Routes::new().add("/today", get(today)).add("/week", get(week))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_bar_is_drawn_in_whole_percents_of_the_larger_of_load_and_free_time() {
        assert_eq!((pct(0, 150), pct(85, 150), pct(150, 150), pct(1, 1000)), (0, 57, 100, 1));
    }

    #[test]
    fn titles_are_capitalised_like_the_ts_cockpit() {
        assert_eq!(capitalised("mardi 8 décembre"), "Mardi 8 décembre");
        assert_eq!(short_month(jiff::civil::date(2026, 12, 8)), "déc.");
    }

    #[test]
    fn seven_days_writes_its_figures_like_the_ts_cockpit() {
        assert_eq!([compact(0), compact(35), compact(60), compact(85)], ["—", "35m", "1h", "1h25"]);
    }

    #[test]
    fn a_load_phrase_keeps_the_legend_of_each_part() {
        let kinds: Vec<_> = phrase_parts("1h prévues · 30 min en retard · 1h d'agenda · 6h libres · reste 3h30")
            .iter()
            .map(|part| part["kind"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(kinds, ["own", "late", "busy", "cap", "rest"]);
    }
}
