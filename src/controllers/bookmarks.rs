//! « Favoris »: the links of Bookmarks.md, pinned first, then by folder; add, move, pin, archive, delete, one commit
//! each, with « Annuler ».

use axum::Form;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::brain::{self, Bookmark, BookmarkOp};
use crate::cockpit::Cockpit;
use crate::controllers::todos::clip;
use crate::controllers::writes;
use crate::views;

/// Only web links are clickable.
fn safe_href(url: &str) -> String {
    if url.starts_with("https://") || url.starts_with("http://") { url.to_owned() } else { String::new() }
}

fn shown(item: &Bookmark) -> Value {
    json!({
        "n": item.n, "title": item.title, "url": item.url, "href": safe_href(&item.url), "site": item.site,
        "pin": item.pin, "folder": item.folder.join("\n"),
    })
}

/// The pinned links, then every folder with its own links (folders with none included, to move into).
#[debug_handler]
async fn index(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let reader = Cockpit::of(&ctx)?.brain();
    let bookmarks = views::blocking(move || reader.bookmarks()).await?.map_err(|e| Error::string(&e.to_string()))?;
    let mut groups: Vec<(Vec<String>, Vec<Value>)> = Vec::new();
    let group =
        |groups: &mut Vec<(Vec<String>, Vec<Value>)>, path: &[String]| match groups.iter().position(|g| g.0 == path) {
            Some(i) => i,
            None => {
                groups.push((path.to_vec(), Vec::new()));
                groups.len() - 1
            }
        };
    if bookmarks.items.iter().any(|item| item.folder.is_empty()) {
        group(&mut groups, &[]);
    }
    for folder in &bookmarks.folders {
        group(&mut groups, &folder.path);
    }
    let mut pinned = Vec::new();
    for item in &bookmarks.items {
        if item.pin {
            pinned.push(shown(item));
        }
        let i = group(&mut groups, &item.folder);
        groups[i].1.push(shown(item));
    }
    let folders: Vec<_> =
        groups.iter().map(|(path, _)| json!({ "value": path.join("\n"), "label": path.join(" › ") })).collect();
    let groups: Vec<_> = groups
        .into_iter()
        .map(|(path, items)| json!({ "label": if path.is_empty() { "Sans dossier".to_owned() } else { path.join(" › ") }, "items": items }))
        .collect();
    page.render(
        &v,
        "bookmarks/index.html",
        "bookmarks",
        json!({ "pinned": pinned, "groups": groups, "folders": folders }),
    )
}

#[derive(Debug, Deserialize)]
pub struct BookmarkForm {
    action: String,
    url: Option<String>,
    title: Option<String>,
    /// The folder's names joined by a line break.
    folder: Option<String>,
    n: Option<usize>,
    item: Option<String>,
    back: Option<String>,
}

/// Applies one change to Bookmarks.md.
#[debug_handler]
async fn store(State(ctx): State<AppContext>, Form(form): Form<BookmarkForm>) -> Result<Response> {
    if !matches!(form.action.as_str(), "add" | "move" | "pin" | "archive" | "delete") {
        return writes::done(Err(brain::Error::BadInput), "", form.back.as_deref());
    }
    let folder = clip(form.folder.as_deref().unwrap_or_default(), 600);
    let op = BookmarkOp {
        action: form.action,
        url: clip(form.url.as_deref().unwrap_or_default(), 2048),
        title: clip(form.title.as_deref().unwrap_or_default(), 300),
        folder: if folder.is_empty() {
            Vec::new()
        } else {
            folder.split('\n').map(|name| name.trim_end_matches('\r').to_owned()).collect()
        },
        n: form.n.unwrap_or(0),
        item: clip(form.item.as_deref().unwrap_or_default(), 2048),
    };
    let what = match (op.title.is_empty(), op.action.as_str()) {
        (false, _) => op.title.clone(),
        (true, "add") => brain::site(&brain::link_href(&op.url)),
        (true, _) => brain::site(&op.item),
    };
    let outcome = writes::run(&ctx, move |brain| brain.change_bookmark(&op)).await?;
    writes::done(outcome, &format!("Favoris mis à jour : {what}"), form.back.as_deref())
}

pub fn routes() -> Routes {
    Routes::new().add("/bookmarks", get(index)).add("/bookmarks", post(store))
}
