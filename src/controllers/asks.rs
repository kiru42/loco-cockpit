//! « Demander au brain »: a question, an answer from the brain's notes, each source cited. Read only: it never writes the
//! brain, and keeps no question text (only when and how much, for the limits).

use axum::Form;
use jiff::Timestamp;
use loco_rs::environment::Environment;
use loco_rs::prelude::*;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ask::{self, Claude, Engine, Fake};
use crate::brain::note_href;
use crate::cockpit::Cockpit;
use crate::views::{self, Toast};

const NOT_SET_UP: &str = "Demander au brain n’est pas branché sur cette instance.";

/// The engine the settings give: Claude with a key file, the fake only in tests, else none.
pub fn engine(ctx: &AppContext, cockpit: &Cockpit) -> Option<Engine> {
    let settings = &cockpit.settings.ask;
    if settings.engine == "fake" && ctx.environment == Environment::Test {
        return Some(Engine::Fake(Fake::new(&settings.fake_text)));
    }
    (!settings.key_file.is_empty()).then(|| {
        Engine::Claude(Claude {
            key_file: settings.key_file.clone(),
            model: settings.model.clone(),
            base_url: String::new(),
        })
    })
}

fn month_start(now: Timestamp) -> i64 {
    let date = now.in_tz("UTC").map_or(jiff::civil::date(1970, 1, 1), |zoned| zoned.date()).first_of_month();
    date.in_tz("UTC").map_or(0, |zoned| zoned.timestamp().as_second())
}

async fn scalar(ctx: &AppContext, sql: &str, value: i64) -> Result<i64> {
    let row = ctx.db.query_one_raw(Statement::from_sql_and_values(DbBackend::Sqlite, sql, [value.into()])).await?;
    Ok(row.and_then(|row| row.try_get_by_index::<Option<i64>>(0).ok().flatten()).unwrap_or(0))
}

async fn spent_usd(ctx: &AppContext, now: Timestamp) -> Result<f64> {
    let micro = scalar(ctx, "SELECT SUM(cost_micro) FROM ask_events WHERE at >= ?", month_start(now)).await?;
    #[allow(clippy::cast_precision_loss)]
    Ok(micro as f64 / 1e6)
}

fn usd(value: f64) -> String {
    format!("{value:.2} $").replace('.', ",")
}

async fn render(
    v: &TeraView,
    ctx: &AppContext,
    page: views::Page,
    question: &str,
    answer: Option<Value>,
) -> Result<Response> {
    let cockpit = Cockpit::of(ctx)?;
    let spent = spent_usd(ctx, cockpit.now()).await?;
    page.render(
        v,
        "ask/index.html",
        "brain",
        json!({
            "configured": engine(ctx, &cockpit).is_some(),
            "not_set_up": NOT_SET_UP,
            "spent": usd(spent),
            "cap": usd(f64::from(cockpit.settings.ask.cap_cents) / 100.0),
            "per_hour": cockpit.settings.ask.per_hour,
            "question": question,
            "answer": answer,
        }),
    )
}

/// Takes one call from the hourly limit and checks the month's cap: the plain reason of a refusal (None when the call
/// may go). Shared by every use of the engine (« Demander », WhatsApp drafts).
///
/// # Errors
/// A database failure.
pub async fn budget(ctx: &AppContext) -> Result<Option<String>> {
    let cockpit = Cockpit::of(ctx)?;
    let (now, settings) = (cockpit.now(), &cockpit.settings.ask);
    let last_hour = scalar(ctx, "SELECT COUNT(*) FROM ask_events WHERE at > ?", now.as_second() - 3600).await?;
    if last_hour >= i64::from(settings.per_hour) {
        return Ok(Some(format!(
            "Tu as déjà posé {} questions dans l’heure : réessaie un peu plus tard.",
            settings.per_hour
        )));
    }
    if spent_usd(ctx, now).await? >= f64::from(settings.cap_cents) / 100.0 {
        return Ok(Some("Plafond du mois atteint : plus de question payante avant le mois prochain.".to_owned()));
    }
    Ok(None)
}

/// Counts one engine call and its cost (no text kept).
///
/// # Errors
/// A database failure.
pub async fn spend(ctx: &AppContext, cost_usd: f64) -> Result<()> {
    let now = Cockpit::of(ctx)?.now();
    #[allow(clippy::cast_possible_truncation)]
    let micro = (cost_usd * 1e6).round() as i64;
    ctx.db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO ask_events (at, cost_micro) VALUES (?, ?)",
            [now.as_second().into(), micro.into()],
        ))
        .await?;
    Ok(())
}

/// The question box, whether an engine is set up, and the month's spend against the cap.
#[debug_handler]
async fn index(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    render(&v, &ctx, page, "", None).await
}

#[derive(Debug, Deserialize)]
pub struct QuestionForm {
    question: String,
}

/// Asks the brain. Past the hourly limit or the month's cap it refuses with a plain reason; it never writes.
#[debug_handler]
async fn store(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    mut page: views::Page,
    Form(form): Form<QuestionForm>,
) -> Result<Response> {
    let question: String = form.question.trim().chars().take(500).collect();
    let cockpit = Cockpit::of(&ctx)?;
    let refuse =
        |page: &mut views::Page, reason: &str| page.toast = Some(Toast { error: reason.into(), ..Toast::default() });

    let Some(engine) = engine(&ctx, &cockpit) else {
        refuse(&mut page, NOT_SET_UP);
        return render(&v, &ctx, page, &question, None).await;
    };
    if question.chars().count() < 3 {
        refuse(&mut page, "Pose une question d’au moins trois lettres.");
        return render(&v, &ctx, page, &question, None).await;
    }
    if let Some(reason) = budget(&ctx).await? {
        refuse(&mut page, &reason);
        return render(&v, &ctx, page, &question, None).await;
    }

    let reader = cockpit.brain();
    let library = views::blocking(move || reader.library()).await?.map_err(|e| Error::string(&e.to_string()))?;
    let answer = match ask::ask(Some(&engine), &library, &question).await {
        Ok(answer) => answer,
        Err(ask::Error::NotConfigured) => {
            refuse(&mut page, NOT_SET_UP);
            return render(&v, &ctx, page, &question, None).await;
        }
        Err(error) => {
            tracing::warn!(engine = engine.name(), %error, "ask failed");
            refuse(&mut page, "Aucun moteur n’a pu répondre. Réessaie dans un moment.");
            return render(&v, &ctx, page, &question, None).await;
        }
    };
    spend(&ctx, answer.cost_usd).await?;
    let sources: Vec<_> = answer
        .sources
        .iter()
        .map(|source| json!({ "n": source.n, "title": source.title, "heading": source.heading, "href": note_href(&source.path) }))
        .collect();
    let shown = json!({ "text": answer.text, "found": answer.found, "sources": sources, "model": answer.model });
    render(&v, &ctx, page, &question, Some(shown)).await
}

pub fn routes() -> Routes {
    Routes::new().add("/ask", get(index)).add("/ask", post(store))
}
