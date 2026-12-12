use axum::Form;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::brain::{self, NewTodo, TodoEdit, TodoRef, note_href};
use crate::cockpit::Cockpit;
use crate::controllers::writes;
use crate::views;

const DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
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

/// « lundi 7 décembre ».
pub fn day_title(day: jiff::civil::Date) -> String {
    let weekday = DAYS[usize::from(day.weekday().to_monday_zero_offset().unsigned_abs())];
    let month = MONTHS[usize::from(day.month().unsigned_abs()) - 1];
    format!("{weekday} {} {month}", day.day())
}

/// What a todo card shows and the fields its forms send back.
pub fn cards(todos: &[brain::Todo]) -> Vec<serde_json::Value> {
    todos
        .iter()
        .map(|todo| {
            json!({
                "text": todo.text,
                "due": todo.due,
                "due_label": todo.due_label,
                "est": todo.est,
                "est_label": todo.est_label,
                "folder_title": todo.folder_title,
                "href": note_href(&todo.file),
                "id": todo.id,
                "hash": todo.hash,
                "doing": todo.doing,
            })
        })
        .collect()
}

#[debug_handler]
async fn index(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let reader = cockpit.brain();
    let (todos, folders) = views::blocking(move || Ok::<_, brain::Error>((reader.todos()?, reader.folders()?)))
        .await?
        .map_err(|e| Error::string(&e.to_string()))?;
    let today = cockpit.today();
    let agenda = brain::plan(todos, today);

    page.render(
        &v,
        "todos/index.html",
        "todos",
        json!({
            "day": day_title(today),
            "overdue": cards(&agenda.overdue),
            "today": cards(&agenda.today),
            "upcoming": cards(&agenda.upcoming),
            "undated": agenda.undated,
            "folders": folders,
            "moves": brain::moves(today),
        }),
    )
}

#[derive(Debug, Deserialize)]
pub struct NewTodoForm {
    folder: String,
    text: String,
    due: Option<String>,
    est: Option<String>,
    back: Option<String>,
}

/// Adds a todo to an area or project (« Nouvelle todo »).
#[debug_handler]
async fn store(State(ctx): State<AppContext>, Form(form): Form<NewTodoForm>) -> Result<Response> {
    let message = format!("Ajoutée : {}", form.text);
    let new = NewTodo {
        folder: clip(&form.folder, 512),
        text: clip(&form.text, 500),
        due: clip(form.due.as_deref().unwrap_or_default(), 10),
        est: clip(form.est.as_deref().unwrap_or_default(), 10),
    };
    let outcome = writes::run(&ctx, move |brain| brain.add_todo(&new)).await?;
    writes::done(outcome, &message, form.back.as_deref())
}

#[derive(Debug, Deserialize)]
pub struct EditForm {
    id: String,
    hash: String,
    text: String,
    due: Option<String>,
    est: Option<String>,
    back: Option<String>,
}

/// Rewrites a todo's text, due and estimate (« Modifier »).
#[debug_handler]
async fn update(State(ctx): State<AppContext>, Form(form): Form<EditForm>) -> Result<Response> {
    let message = format!("Modifiée : {}", form.text);
    let todo = TodoRef { id: clip(&form.id, 1024), hash: clip(&form.hash, 40) };
    let edit = TodoEdit {
        text: clip(&form.text, 500),
        due: clip(form.due.as_deref().unwrap_or_default(), 10),
        est: clip(form.est.as_deref().unwrap_or_default(), 10),
    };
    let outcome = writes::run(&ctx, move |brain| brain.edit_todo(&todo, &edit)).await?;
    writes::done(outcome, &message, form.back.as_deref())
}

#[derive(Debug, Deserialize)]
pub struct TodoForm {
    id: String,
    hash: String,
    day: Option<String>,
    back: Option<String>,
}

/// Ticks a todo: done today.
#[debug_handler]
async fn complete(State(ctx): State<AppContext>, Form(form): Form<TodoForm>) -> Result<Response> {
    let today = Cockpit::of(&ctx)?.today();
    let todo = TodoRef { id: clip(&form.id, 1024), hash: clip(&form.hash, 40) };
    let (text, outcome) = writes::run(&ctx, move |brain| (brain.todo_text(&todo), brain.tick(&todo, today))).await?;
    writes::done(outcome, &format!("Fait : {text}"), form.back.as_deref())
}

/// Moves a todo to a later day (« Reporter à… »).
#[debug_handler]
async fn postpone(State(ctx): State<AppContext>, Form(form): Form<TodoForm>) -> Result<Response> {
    let today = Cockpit::of(&ctx)?.today();
    let todo = TodoRef { id: clip(&form.id, 1024), hash: clip(&form.hash, 40) };
    let day = clip(form.day.as_deref().unwrap_or_default(), 10);
    let label = brain::due_label(&day, today);
    let (text, outcome) =
        writes::run(&ctx, move |brain| (brain.todo_text(&todo), brain.postpone(&todo, &day, today))).await?;
    writes::done(outcome, &format!("Reportée au {label} : {text}"), form.back.as_deref())
}

/// At most `max` characters of a form field.
pub fn clip(value: &str, max: usize) -> String {
    value.trim().chars().take(max).collect()
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/", get(index))
        .add("/todos", post(store))
        .add("/todos/edit", post(update))
        .add("/completions", post(complete))
        .add("/postponements", post(postpone))
}
