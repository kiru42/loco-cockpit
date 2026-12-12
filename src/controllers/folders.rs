use loco_rs::prelude::*;
use serde_json::json;

use crate::brain::note_href;
use crate::cockpit::Cockpit;
use crate::views;

fn status_label(status: &str) -> &str {
    match status {
        "paused" => "en pause",
        "done" => "terminé",
        "someday" => "un jour",
        "active" | "" => "",
        other => other,
    }
}

#[debug_handler]
async fn index(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
) -> Result<Response> {
    let reader = Cockpit::of(&ctx)?.brain();
    let folders = views::blocking(move || reader.folders()).await?.map_err(|e| Error::string(&e.to_string()))?;
    let rows = |kind: &str| -> Vec<serde_json::Value> {
        folders
            .iter()
            .filter(|folder| (folder.kind == "area") == (kind == "area"))
            .map(|folder| {
                json!({
                    "title": folder.title,
                    "summary": folder.summary,
                    "status": status_label(&folder.status),
                    "open": folder.open,
                    "href": note_href(&format!("{}/About.md", folder.path)),
                })
            })
            .collect()
    };

    page.render(&v, "folders/index.html", "folders", json!({ "projects": rows("project"), "areas": rows("area") }))
}

pub fn routes() -> Routes {
    Routes::new().add("/folders", get(index))
}
