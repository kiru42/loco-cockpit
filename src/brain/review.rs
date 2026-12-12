//! « Revue »: the backlog to sort out (« À trier ») and the brain lines to fix.

use std::collections::HashSet;
use std::fs;

use jiff::Timestamp;
use jiff::civil::Date;
use serde::Serialize;

use super::line::{hash_line, parse_line, valid_day};
use super::routines::TIME;
use super::{Brain, Error, Todo, parse_todo, today};

/// A todo whose line has not changed for this many days (and not kept since) goes to « À trier »; the oldest only.
pub const TRIAGE_DAYS: i64 = 30;
pub const TRIAGE_MAX: usize = 10;

/// An open todo of « À trier ».
#[derive(Debug, Clone, Serialize)]
pub struct Stale {
    #[serde(flatten)]
    pub todo: Todo,
    pub since: String,
    pub days: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Triage {
    pub items: Vec<Stale>,
    pub total: usize,
}

/// A hand-written value the cockpit cannot read, in plain French.
#[derive(Debug, Clone, Serialize)]
pub struct LineIssue {
    pub text: String,
    pub folder: String,
    pub id: String,
    pub problem: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Review {
    pub triage: Triage,
    pub issues: Vec<LineIssue>,
}

fn readable_part(value: &str, anytime: bool) -> bool {
    let value = value.trim().to_lowercase();
    match value.as_str() {
        "morning" | "matin" | "afternoon" | "après-midi" | "apres-midi" | "midi" | "evening" | "soir" => true,
        "anytime" | "n'importe quand" => anytime,
        _ => TIME.captures(&value).is_some_and(|caps| {
            let hour: u32 = caps[1].parse().unwrap_or(99);
            let minute: u32 = caps.get(2).map_or(0, |m| m.as_str().parse().unwrap_or(99));
            hour < 24 && minute < 60
        }),
    }
}

impl Brain {
    /// The commit day (Paris) of every line of a brain file (git blame).
    fn line_dates(&self, rel: &str) -> Vec<String> {
        let Ok(out) = self.git(&["blame", "--line-porcelain", "--", rel]) else {
            return Vec::new();
        };
        out.lines()
            .filter_map(|line| line.strip_prefix("committer-time "))
            .map(|seconds| {
                Timestamp::from_second(seconds.parse().unwrap_or(0)).map(|at| today(at).to_string()).unwrap_or_default()
            })
            .collect()
    }

    /// « À trier » (open todos whose line is 30+ days old, by its commit day or its `[kept::]` day) and the brain lines
    /// to fix (an unreadable `slot`/`when`, an unknown goal), private parts excluded unless shown.
    pub fn review(&self, today: Date) -> Result<Review, Error> {
        let known: HashSet<String> = self.goals(today)?.into_iter().map(|goal| goal.id.to_uppercase()).collect();
        let mut issues = Vec::new();
        let mut stale = Vec::new();
        self.walk_folders(&mut |rel| {
            let file = format!("{rel}/Roadmap.md");
            let Ok(source) = fs::read_to_string(self.root.join(&file)) else {
                return Ok(());
            };
            let folder = self.folder(rel)?;
            let mut dates: Option<Vec<String>> = None;
            for (i, raw) in source.split('\n').enumerate() {
                let Some(line) = parse_line(raw) else { continue };
                if !line.indent.is_empty() || line.done {
                    continue;
                }
                let id = format!("{file}#{i}");
                let mut issue = |problem: String| {
                    issues.push(LineIssue {
                        text: line.text.clone(),
                        folder: folder.title.clone(),
                        id: id.clone(),
                        problem,
                    })
                };
                if line.every.is_empty() && !line.slot.is_empty() && !readable_part(&line.slot, false) {
                    issue(format!("moment de la journée illisible : {}", line.slot));
                }
                if !line.every.is_empty() && !line.when.is_empty() && !readable_part(&line.when, true) {
                    issue(format!("moment de la journée illisible : {}", line.when));
                }
                let unknown: Vec<&str> =
                    line.goals.iter().filter(|goal| !known.contains(*goal)).map(String::as_str).collect();
                if !unknown.is_empty() && !known.is_empty() {
                    issue(format!("objectif inconnu : {}", unknown.join(", ")));
                }
                let Some(mut todo) = parse_todo(raw) else { continue };
                let dates = dates.get_or_insert_with(|| self.line_dates(&file));
                let mut last = line.kept.clone();
                if let Some(day) = dates.get(i).filter(|day| **day > last) {
                    last = day.clone();
                }
                let Some(day) = valid_day(&last) else { continue };
                let days = i64::from((today - day).get_days());
                if days >= TRIAGE_DAYS {
                    todo.folder = rel.to_owned();
                    todo.folder_title = folder.title.clone();
                    todo.file = file.clone();
                    todo.id = id;
                    todo.hash = hash_line(raw);
                    stale.push(Stale { todo, since: last, days });
                }
            }
            Ok(())
        })?;
        stale.sort_by(|a, b| a.since.cmp(&b.since).then_with(|| a.todo.text.cmp(&b.todo.text)));
        let total = stale.len();
        stale.truncate(TRIAGE_MAX);
        Ok(Review { triage: Triage { items: stale, total }, issues })
    }
}
