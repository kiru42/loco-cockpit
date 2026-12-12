use axum::Form;
use loco_rs::prelude::*;
use serde::Deserialize;

use crate::controllers::writes;
use crate::views::{self, Toast};

#[derive(Debug, Deserialize)]
pub struct UndoForm {
    sha: String,
    back: Option<String>,
}

/// Reverts one cockpit commit (« Annuler »).
#[debug_handler]
async fn store(State(ctx): State<AppContext>, Form(form): Form<UndoForm>) -> Result<Response> {
    let sha: String = form.sha.chars().take(40).collect();
    let toast = match writes::run(&ctx, move |brain| brain.undo(&sha)).await? {
        Ok(_) => Toast { message: "Annulé.".into(), ..Toast::default() },
        Err(error) => writes::refused(error)?,
    };
    Ok(views::back_with(form.back.as_deref(), &toast))
}

pub fn routes() -> Routes {
    Routes::new().add("/undo", post(store))
}
