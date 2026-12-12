//! WhatsApp: the inbox and drafts behind a client trait. No real client exists: the library is the owner's choice,
//! and his phone already has its 4 linked devices, so nothing here links a device or shows a QR. Only the fake client
//! (fictional chats) runs, in tests and local development. The inbox lives in memory: no message text is written to
//! disk, the brain or git. A message leaves only on the owner's click; there is no auto-reply.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::Serialize;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("whatsapp: not connected")]
    NotConnected,
}

/// One message of a conversation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub chat: String,
    pub chat_name: String,
    pub from_me: bool,
    pub text: String,
    /// Seconds since the epoch.
    pub at: i64,
}

/// What a WhatsApp library must offer the cockpit: the conversations it received, and sending one message.
pub trait WhatsAppClient: Send + Sync {
    fn received(&self) -> Vec<Message>;
    fn send(&self, chat: &str, text: &str) -> Result<String, Error>;
}

/// Fictional chats and an outbox kept in memory: tests and local development only.
#[derive(Debug, Default)]
pub struct Fake {
    pub sent: Mutex<Vec<(String, String)>>,
}

impl WhatsAppClient for Fake {
    fn received(&self) -> Vec<Message> {
        let at = 1_765_094_400; // 2026-12-07 08:00 UTC
        [
            ("demo-1", "10000000002@s.whatsapp.net", "Bob Fictif", "Tu as reçu le document ?", 0),
            ("demo-2", "10000000001@s.whatsapp.net", "Alice Exemple", "Salut ! On se voit demain ?", 3600),
        ]
        .into_iter()
        .map(|(id, chat, name, text, after)| Message {
            id: id.into(),
            chat: chat.into(),
            chat_name: name.into(),
            from_me: false,
            text: text.into(),
            at: at + after,
        })
        .collect()
    }

    fn send(&self, chat: &str, text: &str) -> Result<String, Error> {
        let mut sent = self.sent.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        sent.push((chat.to_owned(), text.to_owned()));
        Ok(format!("fake-{}", sent.len()))
    }
}

/// A conversation, newest first.
#[derive(Debug, Clone, Serialize)]
pub struct Chat {
    pub jid: String,
    pub name: String,
    pub last: String,
    pub at: i64,
}

/// The conversations, messages and drafts, in memory.
pub struct Inbox {
    client: Arc<dyn WhatsAppClient>,
    state: Mutex<State>,
}

impl std::fmt::Debug for Inbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inbox").finish_non_exhaustive()
    }
}

#[derive(Default)]
struct State {
    messages: Vec<Message>,
    drafts: HashMap<String, String>,
}

impl Inbox {
    pub fn new(client: Arc<dyn WhatsAppClient>) -> Self {
        let messages = client.received();
        tracing::info!(count = messages.len(), "whatsapp inbox loaded");
        Self { client, state: Mutex::new(State { messages, drafts: HashMap::new() }) }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn chats(&self) -> Vec<Chat> {
        let state = self.state();
        let mut chats: Vec<Chat> = Vec::new();
        for message in &state.messages {
            match chats.iter_mut().find(|chat| chat.jid == message.chat) {
                Some(chat) if chat.at <= message.at => {
                    chat.last.clone_from(&message.text);
                    chat.at = message.at;
                }
                Some(_) => {}
                None => chats.push(Chat {
                    jid: message.chat.clone(),
                    name: message.chat_name.clone(),
                    last: message.text.clone(),
                    at: message.at,
                }),
            }
        }
        chats.sort_by_key(|chat| -chat.at);
        chats
    }

    pub fn messages(&self, chat: &str) -> Vec<Message> {
        let mut messages: Vec<_> = self.state().messages.iter().filter(|m| m.chat == chat).cloned().collect();
        messages.sort_by_key(|message| message.at);
        messages
    }

    pub fn draft(&self, chat: &str) -> String {
        self.state().drafts.get(chat).cloned().unwrap_or_default()
    }

    pub fn save_draft(&self, chat: &str, text: &str) {
        self.state().drafts.insert(chat.to_owned(), text.to_owned());
    }

    /// Sends one message (the owner clicked « Envoyer ») and clears the chat's draft.
    pub fn send(&self, chat: &str, text: &str, now: i64) -> Result<String, Error> {
        let id = self.client.send(chat, text)?;
        let mut state = self.state();
        let name = state.messages.iter().find(|m| m.chat == chat).map(|m| m.chat_name.clone()).unwrap_or_default();
        state.messages.push(Message {
            id: id.clone(),
            chat: chat.to_owned(),
            chat_name: name,
            from_me: true,
            text: text.to_owned(),
            at: now,
        });
        state.drafts.remove(chat);
        tracing::info!(id = %id, "whatsapp message sent on click");
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incoming_messages_are_listed_and_never_answered() {
        let fake = Arc::new(Fake::default());
        let inbox = Inbox::new(fake.clone());
        assert_eq!(inbox.chats()[0].name, "Alice Exemple");
        assert_eq!(inbox.messages("10000000001@s.whatsapp.net").len(), 1);
        assert!(fake.sent.lock().unwrap().is_empty(), "no auto-reply");
    }

    #[test]
    fn a_draft_is_kept_until_sent_on_click() {
        let fake = Arc::new(Fake::default());
        let inbox = Inbox::new(fake.clone());
        let alice = "10000000001@s.whatsapp.net";
        inbox.save_draft(alice, "À demain");
        assert_eq!(inbox.draft(alice), "À demain");
        assert!(fake.sent.lock().unwrap().is_empty());
        inbox.send(alice, "À demain", 1_765_200_000).unwrap();
        assert_eq!(inbox.draft(alice), "");
        assert_eq!(fake.sent.lock().unwrap().len(), 1);
        assert!(inbox.messages(alice)[1].from_me);
    }
}
