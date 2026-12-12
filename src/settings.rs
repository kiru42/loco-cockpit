//! The `settings:` block of `config/<env>.yaml`, read once at boot.

use serde::Deserialize;

use crate::access::AccessSettings;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub brain: BrainSettings,
    #[serde(default)]
    pub access: AccessSettings,
    #[serde(default)]
    pub ask: AskSettings,
    #[serde(default)]
    pub push: PushSettings,
    /// The agenda the planner counts: none in production; `fixed` only in tests.
    #[serde(default)]
    pub calendar: String,
    /// WhatsApp: `fake` (fictional chats, test/development only); anything else = not linked.
    #[serde(default)]
    pub whatsapp: String,
    /// The `Host` values served; anything else gets 400.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Tests only: the frozen "now" (RFC 3339). Ignored outside the test environment.
    #[serde(default)]
    pub frozen_now: Option<String>,
}

/// Where the brain copy lives (never your only copy) and whether its private parts show.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BrainSettings {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub show_private: bool,
}

impl Settings {
    /// # Errors
    /// When the block does not match [`Settings`] or the brain path is empty.
    pub fn from_config(value: Option<&serde_json::Value>) -> Result<Self, String> {
        let settings: Self = match value {
            Some(value) => serde_json::from_value(value.clone()).map_err(|error| format!("settings: {error}"))?,
            None => Self::default(),
        };
        if settings.brain.path.trim().is_empty() {
            return Err("settings: BRAIN_PATH is not set".into());
        }
        Ok(settings)
    }
}

/// « Demander au brain »: the engine (off unless a key file is given; a fake only in tests), the hourly limit and the
/// month's paid spend cap. The key itself is never in the settings, only the path of the file holding it.
#[derive(Debug, Clone, Deserialize)]
pub struct AskSettings {
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub key_file: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub fake_text: String,
    #[serde(default = "per_hour")]
    pub per_hour: u32,
    #[serde(default = "cap_cents")]
    pub cap_cents: u32,
}

fn per_hour() -> u32 {
    20
}

fn cap_cents() -> u32 {
    500
}

impl Default for AskSettings {
    fn default() -> Self {
        Self {
            engine: String::new(),
            key_file: String::new(),
            model: String::new(),
            fake_text: String::new(),
            per_hour: per_hour(),
            cap_cents: cap_cents(),
        }
    }
}

/// Notifications: cockpit-loco's own VAPID keys (made on first use, 0600) and the contact the push services see.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PushSettings {
    #[serde(default)]
    pub keys_file: String,
    #[serde(default)]
    pub subject: String,
}
