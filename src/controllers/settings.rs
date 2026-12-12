//! « Réglages »: notifications on this device.

use axum::Form;
use axum::http::header;
use loco_rs::prelude::*;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde::Deserialize;
use serde_json::json;

use crate::cockpit::Cockpit;
use crate::palettes::{DEFAULT_NIGHT, PALETTES, Theme};
use crate::recap;
use crate::views::{self, Toast};

#[debug_handler]
async fn index(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let keys = recap::keys(&ctx).await?;
    let (palette, english, night) = (page.theme.palette.clone(), page.english, page.theme.night.clone());
    page.render(
        &v,
        "settings/index.html",
        "settings",
        json!({
            "chosen": palette,
            "subscriptions": recap::subscriptions(&ctx).await?,
            "vapid": keys.public,
            "calendar": cockpit.calendar_name(),
            "english": english,
            "follow": night.is_some(),
            "chosen_night": night.clone().unwrap_or_else(|| DEFAULT_NIGHT.to_owned()),
            "palettes": PALETTES.iter().map(|p| json!({ "id": p.id, "name": p.name, "line": p.line, "dark": p.dark })).collect::<Vec<_>>(),
        }),
    )
}

#[derive(Debug, Deserialize)]
pub struct SubscriptionForm {
    endpoint: String,
    p256dh: Option<String>,
    auth: Option<String>,
    back: Option<String>,
}

fn says(message: &str, error: bool, back: Option<&str>) -> Response {
    let toast = if error {
        Toast { error: message.into(), ..Toast::default() }
    } else {
        Toast { message: message.into(), ..Toast::default() }
    };
    views::back_with(back, &toast)
}

/// Turns notifications on for this browser (its subscription replaces an older one of the same endpoint).
#[debug_handler]
async fn subscribe(State(ctx): State<AppContext>, Form(form): Form<SubscriptionForm>) -> Result<Response> {
    let (p256dh, auth) = (form.p256dh.unwrap_or_default(), form.auth.unwrap_or_default());
    let valid = form.endpoint.starts_with("https://")
        && form.endpoint.len() <= 2048
        && (1..=200).contains(&p256dh.len())
        && (1..=100).contains(&auth.len());
    if !valid {
        return Ok(says("Cette demande n’est pas valide.", true, form.back.as_deref()));
    }
    let now = Cockpit::of(&ctx)?.now().as_second();
    ctx.db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO push_subscriptions (endpoint, p256dh, auth, created_at) VALUES (?, ?, ?, ?)
             ON CONFLICT (endpoint) DO UPDATE SET p256dh = excluded.p256dh, auth = excluded.auth",
            [form.endpoint.into(), p256dh.into(), auth.into(), now.into()],
        ))
        .await?;
    Ok(says("Notifications activées sur cet appareil.", false, form.back.as_deref()))
}

/// Turns them off for this browser.
#[debug_handler]
async fn unsubscribe(State(ctx): State<AppContext>, Form(form): Form<SubscriptionForm>) -> Result<Response> {
    ctx.db
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "DELETE FROM push_subscriptions WHERE endpoint = ?",
            [form.endpoint.into()],
        ))
        .await?;
    Ok(says("Notifications désactivées sur cet appareil.", false, form.back.as_deref()))
}

#[derive(Debug, Deserialize)]
pub struct LanguageForm {
    lang: String,
    back: Option<String>,
}

fn with_cookie(mut response: Response, cookie: &str) -> Response {
    if let Ok(value) = header::HeaderValue::from_str(cookie) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

/// French (default) or English, kept a year in the `lang` cookie; anything else drops it.
#[debug_handler]
async fn language(Form(form): Form<LanguageForm>) -> Result<Response> {
    let back = views::back_with(form.back.as_deref(), &Toast::default());
    let mut response = axum::http::Response::builder().status(axum::http::StatusCode::SEE_OTHER);
    if let Some(location) = back.headers().get(header::LOCATION) {
        response = response.header(header::LOCATION, location);
    }
    let response = response.body(axum::body::Body::empty()).map_err(|e| Error::string(&e.to_string()))?;
    Ok(match form.lang.as_str() {
        "en" | "fr" => {
            with_cookie(response, &format!("lang={}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax", form.lang))
        }
        _ => with_cookie(response, "lang=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax"),
    })
}

#[derive(Debug, Deserialize)]
pub struct ThemeForm {
    palette: String,
    night: Option<String>,
    follow: Option<String>,
    back: Option<String>,
}

/// The palette, and « Suivre le système » with its night palette, kept a year in the `theme` cookie.
#[debug_handler]
async fn theme(Form(form): Form<ThemeForm>) -> Result<Response> {
    let follow = matches!(form.follow.as_deref(), Some("1" | "on" | "true"));
    let night = if follow { form.night.as_deref().unwrap_or(DEFAULT_NIGHT) } else { "-" };
    let theme = Theme::from_cookie(Some(&format!("{}.{night}", form.palette)));
    let response = views::back_with(form.back.as_deref(), &Toast::default());
    let mut response = response;
    response.headers_mut().remove(header::SET_COOKIE);
    Ok(with_cookie(response, &format!("theme={}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax", theme.cookie())))
}

/// The web app manifest.
async fn manifest() -> Response {
    (
        [(header::CONTENT_TYPE, "application/manifest+json; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")],
        include_str!("../../assets/static/manifest.webmanifest"),
    )
        .into_response()
}

/// The service worker, at the root so it can control every page.
async fn service_worker() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")],
        include_str!("../../assets/static/sw.js"),
    )
        .into_response()
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/settings", get(index))
        .add("/push/subscriptions", post(subscribe))
        .add("/push/subscriptions/delete", post(unsubscribe))
        .add("/sw.js", get(service_worker))
        .add("/manifest.webmanifest", get(manifest))
        .add("/settings/language", post(language))
        .add("/settings/theme", post(theme))
}
