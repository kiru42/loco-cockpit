//! The application's shared state, kept in Loco's shared store.

use std::sync::Arc;

use jiff::Timestamp;
use loco_rs::app::AppContext;

use crate::brain::{self, Brain};
use crate::calendar::{Event, Fixed, Source, busy_minutes};
use crate::settings::Settings;
use crate::whatsapp::{Fake, Inbox};

#[derive(Debug)]
pub struct Cockpit {
    pub settings: Settings,
    frozen_now: Option<Timestamp>,
    calendar: Option<Arc<dyn Source>>,
    whatsapp: Option<Arc<Inbox>>,
}

impl std::fmt::Debug for dyn Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl Cockpit {
    pub fn new(settings: Settings, testing: bool) -> Result<Self, String> {
        let frozen_now = match (&settings.frozen_now, testing) {
            (Some(at), true) if !at.is_empty() => Some(at.parse().map_err(|error| format!("frozen_now: {error}"))?),
            _ => None,
        };
        // The agenda: none in production (no Google credentials for this service); a fixed one only in tests.
        let calendar = (testing && settings.calendar == "fixed").then(|| {
            Arc::new(Fixed(vec![Event {
                title: "Réunion".into(),
                start: "19:00".into(),
                end: "20:00".into(),
                calendar: "Travail".into(),
            }])) as Arc<dyn Source>
        });
        Ok(Self { settings, frozen_now, calendar, whatsapp: None })
    }

    pub fn brain(&self) -> Brain {
        Brain::new(&self.settings.brain.path, self.settings.brain.show_private)
    }

    /// The WhatsApp inbox: the fake client only, outside production (`WHATSAPP_CLIENT=fake`); `None` = not linked.
    pub fn whatsapp(&self) -> Option<Arc<Inbox>> {
        self.whatsapp.clone()
    }

    /// Turns the fake WhatsApp client on (test and development environments only; the caller checks).
    pub fn with_fake_whatsapp(mut self) -> Self {
        self.whatsapp = Some(Arc::new(Inbox::new(Arc::new(Fake::default()))));
        self
    }

    /// The busy time the planner counts, when an agenda is plugged in.
    pub fn busy(&self) -> Option<brain::Busy> {
        let source = self.calendar.clone()?;
        Some(Arc::new(move |day| busy_minutes(&source.events(day))))
    }

    /// Whether an agenda is plugged in (its name).
    pub fn calendar_name(&self) -> &'static str {
        self.calendar.as_ref().map_or("", |source| source.name())
    }

    pub fn now(&self) -> Timestamp {
        self.frozen_now.unwrap_or_else(Timestamp::now)
    }

    /// The brain's day (Europe/Paris).
    pub fn today(&self) -> jiff::civil::Date {
        brain::today(self.now())
    }

    /// # Errors
    /// When the app booted without its state (a wiring bug).
    pub fn of(ctx: &AppContext) -> loco_rs::Result<Arc<Self>> {
        ctx.shared_store.get::<Arc<Self>>().ok_or_else(|| loco_rs::Error::string("cockpit state missing"))
    }
}
