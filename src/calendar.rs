//! The agenda the planner counts as busy time. Google Calendar needs credentials this service does not have:
//! production runs with no agenda until the owner gives cockpit-loco its own access. Nothing here ever writes a calendar.

use jiff::civil::Date;
use serde::Serialize;

/// A timed event of the day (`HH:MM`).
#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub title: String,
    pub start: String,
    pub end: String,
    pub calendar: String,
}

/// Reads a day's events (read only).
pub trait Source: Send + Sync {
    fn name(&self) -> &'static str;
    fn events(&self, day: Date) -> Vec<Event>;
}

/// The same events every day: tests and demos.
pub struct Fixed(pub Vec<Event>);

impl Source for Fixed {
    fn name(&self) -> &'static str {
        "fixed"
    }

    fn events(&self, _day: Date) -> Vec<Event> {
        self.0.clone()
    }
}

/// The time the events take, overlaps merged (a nested session counts once).
pub fn busy_minutes(events: &[Event]) -> i64 {
    let mut spans: Vec<(i64, i64)> = events
        .iter()
        .filter_map(|event| Some((minutes(&event.start)?, minutes(&event.end)?)))
        .filter(|(start, end)| end > start)
        .collect();
    spans.sort();
    let (mut total, mut until) = (0, -1);
    for (start, end) in spans {
        if start > until {
            total += end - start;
            until = end;
        } else if end > until {
            total += end - until;
            until = end;
        }
    }
    total
}

fn minutes(hm: &str) -> Option<i64> {
    let (hours, minutes) = hm.split_once(':')?;
    Some(hours.trim().parse::<i64>().ok()? * 60 + minutes.trim().parse::<i64>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(start: &str, end: &str) -> Event {
        Event { title: "x".into(), start: start.into(), end: end.into(), calendar: "c".into() }
    }

    #[test]
    fn busy_minutes_merge_overlaps() {
        let events =
            [event("09:00", "10:00"), event("09:30", "10:30"), event("09:40", "09:50"), event("14:00", "14:15")];
        assert_eq!(busy_minutes(&events), 105);
        assert_eq!(busy_minutes(&[event("10:00", "09:00"), event("x", "y")]), 0);
    }
}
