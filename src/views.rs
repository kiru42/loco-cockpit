//! Rendering helpers shared by the controllers: the page (layout data, flashed message), redirects after a write.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use loco_rs::controller::views::{ViewRenderer, engines::TeraView};
use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::palettes::Theme;

const FLASH: &str = "cockpit_flash";

/// The message a page shows once after a write. `undo` is the commit « Annuler » reverts.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Toast {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub undo: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

/// What every page needs from the request: its own address and the flashed message, if any.
#[derive(Debug, Default)]
pub struct Page {
    pub path: String,
    pub toast: Option<Toast>,
    /// `en` when the owner chose English (cookie `lang`), else French.
    pub english: bool,
    pub theme: Theme,
    /// The brain's day, for the side navigation's date (« mar. 8 déc. »).
    pub today: Option<jiff::civil::Date>,
}

/// The value of cookie `name` in the request, if any.
pub fn cookie<'a>(parts: &'a Parts, name: &str) -> Option<&'a str> {
    parts
        .headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .find_map(|cookie| cookie.trim().strip_prefix(name)?.strip_prefix('='))
}

impl FromRequestParts<AppContext> for Page {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, ctx: &AppContext) -> std::result::Result<Self, Self::Rejection> {
        let path = parts.uri.path_and_query().map_or("/", |pq| pq.as_str()).to_owned();
        let toast =
            cookie(parts, FLASH).and_then(|value| serde_json::from_slice(&URL_SAFE_NO_PAD.decode(value).ok()?).ok());
        let english = cookie(parts, "lang") == Some("en");
        let theme = Theme::from_cookie(cookie(parts, "theme"));
        let today = crate::cockpit::Cockpit::of(ctx).ok().map(|cockpit| cockpit.today());
        Ok(Self { path, toast, english, theme, today })
    }
}

impl Page {
    /// Renders `template` inside the layout, `nav` naming the current page; clears a shown flash.
    ///
    /// # Errors
    /// When the template fails to render.
    pub fn render(self, v: &TeraView, template: &str, nav: &str, mut data: Value) -> Result<Response> {
        if let Value::Object(map) = &mut data {
            map.insert("nav".into(), json!(nav));
            map.insert("path".into(), json!(self.path));
            map.insert("toast".into(), json!(self.toast));
            map.insert("palette".into(), json!(self.theme.palette));
            map.insert("night".into(), json!(self.theme.night));
            map.insert("view".into(), json!(view_of(nav)));
            map.insert("nav_groups".into(), nav_groups());
            map.insert("short_today".into(), json!(self.today.map(short_day).unwrap_or_default()));
        }
        let html = v.render(template, data)?;
        let html = if self.english { crate::i18n::english(&html) } else { html };
        let mut response = format::render().html(&html)?;
        if self.toast.is_some() {
            let clear = format!("{FLASH}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax");
            if let Ok(value) = HeaderValue::from_str(&clear) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
        }
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        Ok(response)
    }
}

/// The TS cockpit's view id for a Loco page (`body[data-view]`, which its CSS reads).
fn view_of(nav: &str) -> &str {
    match nav {
        "week" => "planner",
        "todos" => "timeline",
        "folders" => "brain",
        "ask" => "brain",
        other => other,
    }
}

/// The side navigation of the TS cockpit: its three groups, Loco's pages in them; `in_bar` = also in the phone's
/// tab bar, so the « Plus » sheet leaves it out.
fn nav_groups() -> Value {
    let item = |nav: &str, href: &str, label: &str, icon: &str, in_bar: bool| json!({ "nav": nav, "view": view_of(nav), "href": href, "label": label, "icon": icon, "in_bar": in_bar });
    json!([
        { "id": "day", "label": "Jour", "items": [
            item("today", "/today", "Aujourd’hui", "today", true),
            item("week", "/week", "Semaine", "planner", true),
            item("todos", "/", "Timeline", "timeline", false),
            item("whatsapp", "/whatsapp", "WhatsApp", "whatsapp", false),
        ]},
        { "id": "long", "label": "Long terme", "items": [
            item("goals", "/goals", "Objectifs", "goals", true),
            item("routines", "/routines", "Routines", "routines", false),
            item("review", "/review", "Revue", "review", false),
        ]},
        { "id": "res", "label": "Ressources", "items": [
            item("lists", "/lists", "Listes", "lists", false),
            item("bookmarks", "/bookmarks", "Favoris", "bookmarks", false),
            item("brain", "/brain", "Brain", "brain", false),
            item("folders", "/folders", "Domaines et projets", "area", false),
            item("rewards", "/rewards", "Récompenses", "rewards", false),
        ]},
    ])
}

const SHORT_DAYS: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
const SHORT_MONTHS: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// « mar. 8 déc. ».
pub fn short_day(day: jiff::civil::Date) -> String {
    let weekday = SHORT_DAYS[usize::from(day.weekday().to_monday_zero_offset().unsigned_abs())];
    let month = SHORT_MONTHS[usize::from(day.month().unsigned_abs()) - 1];
    format!("{weekday} {} {month}", day.day())
}

/// Sends the browser back to `back` (a path of the cockpit only, else `/`) with `toast` shown there once.
pub fn back_with(back: Option<&str>, toast: &Toast) -> Response {
    let to = back.filter(|path| is_local(path)).unwrap_or("/");
    let value = URL_SAFE_NO_PAD.encode(serde_json::to_vec(toast).unwrap_or_default());
    let cookie = format!("{FLASH}={value}; Path=/; Max-Age=60; HttpOnly; SameSite=Lax");
    let mut response = StatusCode::SEE_OTHER.into_response();
    if let (Ok(location), Ok(cookie)) = (HeaderValue::from_str(to), HeaderValue::from_str(&cookie)) {
        response.headers_mut().insert(header::LOCATION, location);
        response.headers_mut().insert(header::SET_COOKIE, cookie);
    }
    response
}

fn is_local(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') && !path.chars().any(char::is_control)
}

/// A plain French 404 page.
pub fn not_found(v: &TeraView) -> Response {
    let body = v
        .render("errors/404.html", json!({ "nav": "", "view": "", "nav_groups": nav_groups(), "palette": "creme" }))
        .unwrap_or_else(|_| "Introuvable".into());
    (StatusCode::NOT_FOUND, Html(body)).into_response()
}

/// Runs blocking brain I/O (files, git) off the async workers.
///
/// # Errors
/// When the task panics.
pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|error| Error::string(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cockpit_paths_are_followed() {
        assert!(is_local("/"));
        assert!(is_local("/notes?path=a%2Fb.md"));
        for path in ["https://evil.example", "//evil.example", "/\\evil.example", "evil", "/a\nb"] {
            assert!(!is_local(path), "{path}");
        }
    }

    #[test]
    fn the_side_navigation_dates_like_the_ts_cockpit() {
        assert_eq!(short_day(jiff::civil::date(2026, 12, 8)), "mar. 8 déc.");
    }
}
