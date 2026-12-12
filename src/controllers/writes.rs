//! Turns the outcome of a brain write into what the page shows: a message with « Annuler », or the reason in plain
//! French.

use axum::response::Response;
use loco_rs::prelude::*;

use crate::brain::{self, Commit, Error as BrainError};
use crate::cockpit::Cockpit;
use crate::views::{self, Toast};

/// Runs a write on the brain off the async runtime (git and files are blocking).
///
/// # Errors
/// When the state is missing or the task panics.
pub async fn run<T: Send + 'static>(
    ctx: &AppContext,
    write: impl FnOnce(brain::Brain) -> T + Send + 'static,
) -> Result<T> {
    let brain = Cockpit::of(ctx)?.brain();
    views::blocking(move || write(brain)).await
}

/// Sends the browser back with the outcome of a write.
///
/// # Errors
/// An unexpected failure (git, disk) stays an error.
pub fn done(outcome: std::result::Result<Commit, BrainError>, message: &str, back: Option<&str>) -> Result<Response> {
    let toast = match outcome {
        Ok(commit) if commit.sha.is_empty() => Toast { message: "Rien n’a changé.".into(), ..Toast::default() },
        Ok(commit) => Toast { message: message.into(), undo: commit.sha, ..Toast::default() },
        Err(error) => refused(error)?,
    };
    Ok(views::back_with(back, &toast))
}

/// The message of a refused write; an unexpected failure stays an error.
///
/// # Errors
/// When the failure is not one the owner can act on.
pub fn refused(error: BrainError) -> Result<Toast> {
    match reason(&error) {
        Some(reason) => Ok(Toast { error: reason.into(), ..Toast::default() }),
        None => {
            tracing::error!(error = %error, "brain write failed");
            Err(Error::string("brain write failed"))
        }
    }
}

/// The plain French reason of a refused write (None: an unexpected failure).
pub fn reason(error: &BrainError) -> Option<&'static str> {
    Some(match error {
        BrainError::EditedOutside => "Ce fichier est en cours de modification ailleurs : réessaie dans un instant.",
        BrainError::Stale => "La page n’était plus à jour : recharge et réessaie.",
        BrainError::NotCockpit => "Ce changement ne vient pas du cockpit : rien n’a été annulé.",
        BrainError::NotEnoughPoints => "Pas assez de points pour cet échange.",
        BrainError::CannotUndo => "Impossible d’annuler : le fichier a changé depuis.",
        BrainError::Invalid | BrainError::BadInput | BrainError::NotFound => "Cette demande n’est pas valide.",
        _ => return None,
    })
}
