//! « WhatsApp »: the inbox, drafts (suggested by the « Demander » engine, under its limits) and sending on click only.

use axum::Form;
use axum::extract::Query;
use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::json;

use crate::brain::query_escape;
use crate::cockpit::Cockpit;
use crate::controllers::asks;
use crate::controllers::todos::clip;
use crate::views::{self, Toast};

const NOT_LINKED: &str = "Non lié — bibliothèque à choisir par le propriétaire";

const DRAFT_SYSTEM: &str = "Tu rédiges un brouillon de réponse WhatsApp pour le propriétaire : en français, court, naturel, au \
                            ton de la conversation. Réponds seulement par le texte du message, sans guillemets.";

#[derive(Debug, Deserialize)]
pub struct ChatQuery {
    chat: Option<String>,
}

#[debug_handler]
async fn index(
    ViewEngine(v): ViewEngine<TeraView>,
    State(ctx): State<AppContext>,
    page: views::Page,
    Query(query): Query<ChatQuery>,
) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let Some(inbox) = cockpit.whatsapp() else {
        return page.render(&v, "whatsapp/index.html", "whatsapp", json!({ "linked": false, "status": NOT_LINKED }));
    };
    let chats: Vec<_> = inbox
        .chats()
        .into_iter()
        .map(|chat| {
            let initial = chat.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            json!({
                "jid": chat.jid,
                "name": chat.name,
                "initial": initial,
                "last": chat.last,
                "href": format!("/whatsapp?chat={}", query_escape(&chat.jid)),
                "current": query.chat.as_deref() == Some(chat.jid.as_str()),
                "messages": inbox.messages(&chat.jid),
                "draft": inbox.draft(&chat.jid),
            })
        })
        .collect();
    let chat = query.chat.unwrap_or_default();
    page.render(
        &v,
        "whatsapp/index.html",
        "whatsapp",
        json!({ "linked": true, "status": "Connecté (client factice)", "chats": chats, "chat": chat }),
    )
}

#[derive(Debug, Deserialize)]
pub struct ChatForm {
    chat: String,
    text: Option<String>,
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

/// Keeps a draft (never sent).
#[debug_handler]
async fn store_draft(State(ctx): State<AppContext>, Form(form): Form<ChatForm>) -> Result<Response> {
    let Some(inbox) = Cockpit::of(&ctx)?.whatsapp() else {
        return Ok(says("WhatsApp n’est pas lié sur cette instance.", true, form.back.as_deref()));
    };
    inbox.save_draft(&clip(&form.chat, 128), &clip(form.text.as_deref().unwrap_or_default(), 4000));
    Ok(says("Brouillon gardé.", false, form.back.as_deref()))
}

/// Proposes a draft through the « Demander » engine, under the same hourly limit and monthly cap; only kept.
#[debug_handler]
async fn store_suggestion(State(ctx): State<AppContext>, Form(form): Form<ChatForm>) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let back = form.back.as_deref();
    let Some(inbox) = cockpit.whatsapp() else {
        return Ok(says("WhatsApp n’est pas lié sur cette instance.", true, back));
    };
    let Some(engine) = asks::engine(&ctx, &cockpit) else {
        return Ok(says("Demander au brain n’est pas branché sur cette instance.", true, back));
    };
    let chat = clip(&form.chat, 128);
    let mut messages = inbox.messages(&chat);
    if messages.is_empty() {
        return Ok(says("Cette conversation est vide.", true, back));
    }
    if let Some(reason) = asks::budget(&ctx).await? {
        return Ok(says(&reason, true, back));
    }
    let skip = messages.len().saturating_sub(20);
    messages.drain(..skip);
    let conversation: String = messages
        .iter()
        .map(|message| format!("{} : {}\n", if message.from_me { "Moi" } else { "Eux" }, message.text))
        .collect();
    let Ok(reply) = engine.complete(DRAFT_SYSTEM, &conversation).await else {
        return Ok(says("Aucun moteur n’a pu répondre. Réessaie dans un moment.", true, back));
    };
    asks::spend(&ctx, reply.cost_usd).await?;
    inbox.save_draft(&chat, reply.text.trim());
    Ok(says("Brouillon proposé : relis-le avant d’envoyer.", false, back))
}

/// Sends a message: only from the owner's click on « Envoyer ».
#[debug_handler]
async fn store_message(State(ctx): State<AppContext>, Form(form): Form<ChatForm>) -> Result<Response> {
    let cockpit = Cockpit::of(&ctx)?;
    let back = form.back.as_deref();
    let Some(inbox) = cockpit.whatsapp() else {
        return Ok(says("WhatsApp n’est pas lié sur cette instance : rien n’est parti.", true, back));
    };
    let text = clip(form.text.as_deref().unwrap_or_default(), 4000);
    if text.is_empty() {
        return Ok(says("Cette demande n’est pas valide.", true, back));
    }
    if inbox.send(&clip(&form.chat, 128), &text, cockpit.now().as_second()).is_err() {
        return Ok(says("Le message n’est pas parti : WhatsApp n’est pas connecté.", true, back));
    }
    Ok(says("Message envoyé.", false, back))
}

pub fn routes() -> Routes {
    Routes::new()
        .add("/whatsapp", get(index))
        .add("/whatsapp/drafts", post(store_draft))
        .add("/whatsapp/drafts/suggestions", post(store_suggestion))
        .add("/whatsapp/messages", post(store_message))
}
