use axum::extract::Query;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::json;

use std::sync::LazyLock;

use regex::Regex;

use crate::brain::Error as BrainError;
use crate::cockpit::Cockpit;
use crate::views;

#[derive(Debug, Deserialize)]
pub struct NoteQuery {
    path: String,
}

#[debug_handler]
async fn show(
    ViewEngine(v): ViewEngine<TeraView>,
    page: views::Page,
    State(ctx): State<AppContext>,
    Query(query): Query<NoteQuery>,
) -> Result<Response> {
    if query.path.len() > 1024 {
        return Ok(views::not_found(&v));
    }
    let reader = Cockpit::of(&ctx)?.brain();
    let note = match views::blocking(move || reader.note(&query.path)).await? {
        Ok(note) => note,
        Err(BrainError::NotFound | BrainError::Invalid) => return Ok(views::not_found(&v)),
        Err(error) => return Err(Error::string(&error.to_string())),
    };
    let segments: Vec<&str> = note.path.split('/').collect();
    let crumbs = segments[..segments.len() - 1].join(" › ");
    let kind = match segments.first().copied().unwrap_or_default() {
        "projects" => "Projet",
        "areas" => "Domaine",
        "resources" => "Ressource",
        "archives" => "Archive",
        _ => "Note",
    };
    let toc: Vec<_> = TOC.captures_iter(&note.html).map(|heading| strip_tags(&heading[1])).collect();

    page.render(
        &v,
        "notes/show.html",
        "brain",
        json!({
            "title": note.title,
            "crumbs": crumbs,
            "folders": &segments[..segments.len() - 1],
            "kind": kind,
            "toc": toc,
            "html": note.html,
        }),
    )
}

/// The note's `##`/`###` headings, its « Sommaire » (the TS cockpit's side panel).
static TOC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<h[23][^>]*>(.*?)</h[23]>").expect("valid regex"));
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("valid regex"));

/// The plain text of rendered HTML (the template escapes it again).
fn strip_tags(html: &str) -> String {
    let text = TAG.replace_all(html, "");
    text.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
}

pub fn routes() -> Routes {
    Routes::new().add("/notes", get(show))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sommaire_lists_the_sections_as_text() {
        let html = "<h1>T</h1><h2>Key <em>info</em></h2><p>x</p><h3>Tom &amp; Jerry</h3>";
        let toc: Vec<_> = TOC.captures_iter(html).map(|h| strip_tags(&h[1])).collect();
        assert_eq!(toc, ["Key info", "Tom & Jerry"]);
    }
}
