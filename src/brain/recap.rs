//! « Récap du soir »: what a push says at 21:00 in Paris.

use std::fs;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;
use serde::Serialize;

use super::line::parse_line;
use super::{Brain, Error};

/// One notification: title, body, the page it opens, a tag that replaces an older one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Push {
    pub title: String,
    pub body: String,
    pub url: String,
    pub tag: String,
}

static SHORT_CUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[:(]| — ").unwrap());
static LAST_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+\S*$").unwrap());

/// A todo or routine as a push names it: its `short`, else its text up to a colon, 30 characters at most.
pub fn short_name(short: &str, text: &str) -> String {
    if !short.is_empty() {
        return short.to_owned();
    }
    let text = text.replace('`', "");
    let name = SHORT_CUT.split(&text).next().unwrap_or_default().trim().to_owned();
    if name.chars().count() > 30 {
        let cut: String = name.chars().take(30).collect();
        return LAST_WORD.replace(&cut, "").into_owned() + "…";
    }
    name
}

/// What was done today, the routines still due, « Humeur ? »; None when there is nothing to say.
pub fn evening_recap(done: &[String], routines_left: &[String], mood_logged: bool) -> Option<Push> {
    let mut lines = Vec::new();
    if !done.is_empty() {
        let mut names = done[..done.len().min(3)].join(", ");
        if done.len() > 3 {
            names += &format!(" +{}", done.len() - 3);
        }
        let word = if done.len() == 1 { "faite" } else { "faites" };
        lines.push(format!("✅ {} {word} : {names}", done.len()));
    }
    if !routines_left.is_empty() {
        lines.push(format!("🔁 Encore : {}", routines_left.join(", ")));
    }
    if !mood_logged {
        lines.push("🙂 Humeur ?".to_owned());
    }
    (!lines.is_empty()).then(|| Push {
        title: "🌙 Récap du soir".into(),
        body: lines.join("\n"),
        url: "/today".into(),
        tag: "recap".into(),
    })
}

impl Brain {
    /// Today's evening recap from the brain (visible parts only).
    pub fn recap(&self, today: Date) -> Result<Option<Push>, Error> {
        let day = today.to_string();
        let mut done = Vec::new();
        self.walk_folders(&mut |rel| {
            let Ok(text) = fs::read_to_string(self.root.join(rel).join("Roadmap.md")) else {
                return Ok(());
            };
            for line in text.split('\n').filter_map(parse_line) {
                if line.indent.is_empty() && line.every.is_empty() && line.done && line.done_on == day {
                    done.push(short_name(&line.short, &line.text));
                }
            }
            Ok(())
        })?;
        let left: Vec<String> = self
            .routines(today)?
            .into_iter()
            .filter(|routine| routine.due_today && !routine.done_today)
            .map(|routine| {
                let short = if routine.name != routine.text { routine.name.as_str() } else { "" };
                short_name(short, &routine.text)
            })
            .collect();
        let mood = fs::read_to_string(self.root.join("areas/health/Mood Log.md")).unwrap_or_default();
        let logged = Regex::new(&format!(r"(?m)^\|\s*{day}\s*\|")).is_ok_and(|row| row.is_match(&mood));
        Ok(evening_recap(&done, &left, logged))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn the_evening_recap_says_what_was_done_what_is_left_and_asks_the_mood() {
        let push = evening_recap(&names(&["A", "B", "C", "D"]), &names(&["Stretch"]), false).unwrap();
        assert_eq!(push.title, "🌙 Récap du soir");
        assert_eq!(push.body, "✅ 4 faites : A, B, C +1\n🔁 Encore : Stretch\n🙂 Humeur ?");
        assert_eq!(evening_recap(&names(&["A"]), &[], true).unwrap().body, "✅ 1 faite : A");
        assert!(evening_recap(&[], &[], true).is_none());
        assert_eq!(
            short_name("", "Read the long book about the history of everything: chapter 2"),
            "Read the long book about the…"
        );
    }

    #[test]
    fn the_recap_reads_the_brain() {
        let push = fixture(false).recap("2026-12-07".parse().unwrap()).unwrap().unwrap();
        assert_eq!(push.body, "🔁 Encore : Daily standup, Walk 10,000 steps, Stretch\n🙂 Humeur ?");
    }
}
