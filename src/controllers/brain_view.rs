//! The Brain view: home, tree, search and map, read only.

use std::sync::Arc;

use axum::extract::Query;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::brain::{Library, NoteRef, SCOPES, TreeFolder, note_href, query_escape};
use crate::cockpit::Cockpit;
use crate::views;

const SCOPE_LABELS: [(&str, &str); 5] =
    [("all", "Tout"), ("books", "Livres"), ("sources", "Sources"), ("projects", "Projets"), ("areas", "Domaines")];

async fn library(ctx: &AppContext) -> Result<Arc<Library>> {
    let reader = Cockpit::of(ctx)?.brain();
    views::blocking(move || reader.library()).await?.map_err(|e| Error::string(&e.to_string()))
}

fn refs(notes: &[NoteRef]) -> Vec<Value> {
    notes.iter().map(|note| json!({ "title": note.title, "href": note_href(&note.path) })).collect()
}

/// « Par où commencer », the top folders and the brain's health.
#[debug_handler]
async fn home(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let library = library(&ctx).await?;
    let start = library.start();
    let health = library.health();
    let tops: Vec<_> = library
        .tree()
        .folders
        .into_iter()
        .filter(|folder| !folder.hint.is_empty())
        .map(|folder| json!({ "label": folder.label, "hint": folder.hint, "count": folder.count }))
        .collect();
    let broken: Vec<_> = health
        .broken
        .iter()
        .map(|link| json!({ "title": link.title, "href": note_href(&link.from), "to": link.to.rsplit('/').next().unwrap_or_default().trim_end_matches(".md") }))
        .collect();
    page.render(
        &v,
        "brain/home.html",
        "brain",
        json!({
            "read": refs(&start.read),
            "sources": refs(&start.sources),
            "tops": tops,
            "broken": broken,
            "undistilled": refs(&health.undistilled),
            "counts": library.counts(),
        }),
    )
}

/// The tree flattened into rows with their depth (the template indents by class).
fn rows(folder: &TreeFolder, depth: usize, out: &mut Vec<Value>) {
    for child in &folder.folders {
        out.push(json!({ "folder": true, "depth": depth.min(6), "label": child.label, "count": child.count }));
        rows(child, depth + 1, out);
    }
    for note in &folder.notes {
        out.push(json!({ "folder": false, "depth": depth.min(6), "label": note.title, "href": note_href(&note.path) }));
    }
}

/// The tree nested as the TS cockpit's side tree draws it (`br-side`): each folder with its kind, sub-folders, notes.
fn nested(folder: &TreeFolder, kind: &str) -> Value {
    json!({
        "label": folder.label,
        "hint": folder.hint,
        "count": folder.count,
        "kind": kind,
        "folders": folder.folders.iter().map(|child| nested(child, kind)).collect::<Vec<_>>(),
        "notes": folder.notes.iter().map(|note| json!({ "title": note.title, "href": note_href(&note.path) })).collect::<Vec<_>>(),
    })
}

/// Every visible folder and note.
#[debug_handler]
async fn tree(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let library = library(&ctx).await?;
    let mut out = Vec::new();
    let root = library.tree();
    rows(&root, 0, &mut out);
    let tops: Vec<_> = root.folders.iter().map(|top| nested(top, &top.name)).collect();
    page.render(&v, "brain/tree.html", "brain", json!({ "rows": out, "tree": tops }))
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    q: Option<String>,
    scope: Option<String>,
}

/// Finds notes by title or text, filtered by Livres, Sources, Projets, Domaines.
#[debug_handler]
async fn search(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
    Query(query): Query<SearchQuery>,
) -> Result<Response> {
    let scope = query.scope.filter(|scope| SCOPES.contains(&scope.as_str())).unwrap_or_else(|| "all".to_owned());
    let q: String = query.q.unwrap_or_default().chars().take(200).collect();
    let library = library(&ctx).await?;
    let counts = library.counts();
    let hits: Vec<_> = library
        .search(&q, &scope, 60)
        .into_iter()
        .map(|hit| json!({ "title": hit.title, "snippet": hit.snippet, "href": note_href(&hit.path) }))
        .collect();
    let scopes: Vec<_> = SCOPE_LABELS
        .iter()
        .map(|(key, label)| {
            json!({ "label": label, "current": *key == scope, "count": counts.get(*key).copied().unwrap_or(0),
                    "href": format!("/brain/search?scope={key}&q={}", query_escape(&q)) })
        })
        .collect();
    page.render(&v, "brain/search.html", "brain", json!({ "q": q, "scope": scope, "scopes": scopes, "hits": hits }))
}

#[derive(Debug, Deserialize)]
pub struct MapQuery {
    private: Option<String>,
}

/// Draws the notes and their links (SVG made here); `?private=hide` leaves the private parts off.
#[debug_handler]
async fn map(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
    Query(query): Query<MapQuery>,
) -> Result<Response> {
    let hide = query.private.as_deref() == Some("hide");
    let can_show = Cockpit::of(&ctx)?.settings.brain.show_private;
    let library = library(&ctx).await?;
    let map = library.map(hide);
    let lines: Vec<_> = map
        .edges
        .iter()
        .filter_map(|[a, b]| {
            let (a, b) = (map.nodes.get(*a)?, map.nodes.get(*b)?);
            Some(json!({ "x1": a.x, "y1": a.y, "x2": b.x, "y2": b.y }))
        })
        .collect();
    let nodes: Vec<_> = map
        .nodes
        .iter()
        .map(|node| {
            json!({ "x": node.x, "y": node.y, "r": node.r, "kind": node.kind, "private": node.private,
                    "title": node.title, "href": note_href(&node.path) })
        })
        .collect();
    page.render(
        &v,
        "brain/map.html",
        "brain",
        json!({ "width": map.width, "height": map.height, "lines": lines, "nodes": nodes, "hide": hide, "can_show": can_show }),
    )
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/brain", get(home))
        .add("/brain/tree", get(tree))
        .add("/brain/search", get(search))
        .add("/brain/map", get(map))
}
