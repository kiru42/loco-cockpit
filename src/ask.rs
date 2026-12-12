//! Answers a question from the brain's passages through an LLM engine. The engine is configured or not: the Claude API
//! when a key file is given, a fake in tests, none otherwise (« Demander au brain » then says it is not set up).

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::brain::{self, Library, Passage};

/// An engine's answer and what it cost.
#[derive(Debug, Clone)]
pub struct Reply {
    pub text: String,
    pub model: String,
    pub cost_usd: f64,
}

/// What « Demander au brain » shows: the text and the notes it cites.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub text: String,
    pub sources: Vec<Passage>,
    pub model: String,
    pub cost_usd: f64,
    pub found: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("ask: no engine configured")]
    NotConfigured,
    #[error("ask: {0}")]
    Engine(String),
}

/// The engines « Demander au brain » can use.
#[derive(Debug)]
pub enum Engine {
    Claude(Claude),
    Fake(Fake),
}

impl Engine {
    pub fn name(&self) -> &'static str {
        match self {
            Engine::Claude(_) => "claude-api",
            Engine::Fake(_) => "fake",
        }
    }

    pub async fn complete(&self, system: &str, user: &str) -> Result<Reply, Error> {
        match self {
            Engine::Claude(claude) => claude.complete(system, user).await,
            Engine::Fake(fake) => Ok(fake.complete(user)),
        }
    }
}

/// Finds the passages, asks the engine, keeps only the citations of real passages. Never writes the brain.
pub async fn ask(engine: Option<&Engine>, library: &Library, question: &str) -> Result<Answer, Error> {
    let engine = engine.ok_or(Error::NotConfigured)?;
    let passages = library.passages(&brain::question_words(question));
    if passages.is_empty() {
        return Ok(Answer {
            text: brain::NOT_FOUND.to_owned(),
            sources: Vec::new(),
            model: String::new(),
            cost_usd: 0.0,
            found: false,
        });
    }
    let (system, user) = brain::ask_prompt(question, &passages);
    let reply = engine.complete(&system, &user).await?;
    let sources = brain::cited_sources(&reply.text, &passages);
    Ok(Answer { found: !sources.is_empty(), text: reply.text, sources, model: reply.model, cost_usd: reply.cost_usd })
}

/// The Anthropic Messages API with a key read from a file (never from the repository, never logged).
#[derive(Debug, Clone)]
pub struct Claude {
    pub key_file: String,
    pub model: String,
    pub base_url: String,
}

#[derive(Deserialize)]
struct Messages {
    content: Vec<Content>,
    usage: Usage,
}

#[derive(Deserialize)]
struct Content {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
}

impl Claude {
    pub async fn complete(&self, system: &str, user: &str) -> Result<Reply, Error> {
        let key = std::fs::read_to_string(&self.key_file).unwrap_or_default();
        let key = key.trim();
        if key.is_empty() {
            return Err(Error::NotConfigured);
        }
        let model = if self.model.is_empty() { "claude-haiku-4-5" } else { &self.model };
        let base = if self.base_url.is_empty() { "https://api.anthropic.com" } else { &self.base_url };
        let response = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|_| Error::Engine("no HTTP client".into()))?
            .post(format!("{base}/v1/messages"))
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .json(&json!({
                "model": model,
                "max_tokens": 700,
                "system": system,
                "messages": [{ "role": "user", "content": user }],
            }))
            .send()
            .await
            .map_err(|_| Error::Engine("engine unreachable".into()))?;
        if !response.status().is_success() {
            return Err(Error::Engine(format!("engine answered {}", response.status())));
        }
        let messages: Messages = response.json().await.map_err(|_| Error::Engine("unreadable answer".into()))?;
        let text: String = messages
            .content
            .iter()
            .filter(|content| content.kind == "text")
            .map(|content| content.text.as_str())
            .collect();
        if text.trim().is_empty() {
            return Err(Error::Engine("empty answer".into()));
        }
        Ok(Reply {
            text,
            model: model.to_owned(),
            cost_usd: brain::cost_usd(model, messages.usage.input_tokens, messages.usage.output_tokens),
        })
    }
}

/// Answers with a fixed text: tests and demos, never a network call. Remembers the prompts it got.
#[derive(Debug, Default)]
pub struct Fake {
    pub text: String,
    pub prompts: Mutex<Vec<String>>,
}

impl Fake {
    pub fn new(text: &str) -> Self {
        Self { text: text.to_owned(), prompts: Mutex::default() }
    }

    fn complete(&self, user: &str) -> Reply {
        self.prompts.lock().unwrap_or_else(|e| e.into_inner()).push(user.to_owned());
        Reply { text: self.text.clone(), model: "fake".to_owned(), cost_usd: 0.001 }
    }

    pub fn calls(&self) -> usize {
        self.prompts.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> std::sync::Arc<Library> {
        crate::brain::Brain::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/brain"), false).library().unwrap()
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
    }

    #[test]
    fn an_answer_cites_the_notes_it_used() {
        let engine = Engine::Fake(Fake::new("Les petites habitudes se cumulent [1]. Inventé [9]."));
        let answer = block_on(ask(Some(&engine), &library(), "Que disent mes notes sur les habits ?")).unwrap();
        assert!(answer.found && answer.sources.len() == 1 && answer.sources[0].title == "Atomic Habits");
        let Engine::Fake(fake) = &engine else { unreachable!() };
        let prompt = fake.prompts.lock().unwrap()[0].clone();
        assert!(prompt.contains("[1] Atomic Habits") && !prompt.contains("Passport"), "{prompt}");
    }

    #[test]
    fn nothing_found_asks_no_engine() {
        let engine = Engine::Fake(Fake::new("x"));
        let answer = block_on(ask(Some(&engine), &library(), "zzzqqq ?")).unwrap();
        assert_eq!(answer.text, brain::NOT_FOUND);
        let Engine::Fake(fake) = &engine else { unreachable!() };
        assert_eq!(fake.calls(), 0);
        assert!(matches!(block_on(ask(None, &library(), "habits")), Err(Error::NotConfigured)));
    }
}
