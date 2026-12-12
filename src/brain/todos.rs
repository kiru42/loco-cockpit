use std::collections::HashMap;
use std::fs;
use std::sync::LazyLock;

use jiff::ToSpan;
use jiff::civil::Date;
use regex::Regex;
use serde::Serialize;

use super::line::{hash_line, parse_line};
use super::{Brain, Error};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Todo {
    pub text: String,
    pub due: String,
    pub due_label: String,
    pub est: String,
    pub est_label: String,
    pub goal: String,
    pub folder: String,
    pub folder_title: String,
    pub file: String,
    /// `<file>#<line index>` and the line's hash name the line a write is about.
    pub id: String,
    pub hash: String,
    pub plan: String,
    pub doing: bool,
    pub repeat: String,
    pub planned: String,
    pub prio: String,
    pub goals: Vec<String>,
    pub meta: bool,
}

static TODO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^- \[ \] (.*)$").unwrap());
static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([a-z]+)::\s*([^\]]*)\]").unwrap());
static DUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})(?:-(\d{2})(?:-(\d{2}))?|-Q([1-4]))?$").unwrap());
static ESTIMATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:(\d+)h)?(?:(\d+)m?)?$").unwrap());

const MONTHS: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// Reads one Roadmap line as an open todo. Ticked lines, routines (`every::`) and indented subtasks are not todos.
pub fn parse_todo(line: &str) -> Option<Todo> {
    let caps = TODO.captures(line.trim_end_matches([' ', '\r']))?;
    let rest = &caps[1];
    let fields: HashMap<&str, &str> = FIELD
        .captures_iter(rest)
        .map(|field| (field.get(1).unwrap().as_str(), field.get(2).unwrap().as_str().trim()))
        .collect();
    if fields.contains_key("every") {
        return None;
    }
    let field = |key: &str| fields.get(key).map(|value| value.to_string()).unwrap_or_default();

    Some(Todo {
        text: FIELD.replace_all(rest, "").split_whitespace().collect::<Vec<_>>().join(" "),
        due: field("due"),
        est: field("est"),
        goal: field("goal"),
        ..Todo::default()
    })
}

impl Brain {
    /// The open todos of every visible area and project's Roadmap.md.
    pub fn todos(&self) -> Result<Vec<Todo>, Error> {
        let mut todos = Vec::new();
        self.walk_folders(&mut |rel| {
            let text = match fs::read_to_string(self.root.join(rel).join("Roadmap.md")) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            let folder = self.folder(rel)?;
            for (index, raw) in text.lines().enumerate() {
                let Some(mut todo) = parse_todo(raw) else { continue };
                todo.folder = rel.to_owned();
                todo.folder_title = folder.title.clone();
                todo.file = format!("{rel}/Roadmap.md");
                todo.est_label = estimate_label(&todo.est);
                todo.id = format!("{}#{index}", todo.file);
                todo.hash = hash_line(raw);
                if let Some(line) = parse_line(raw) {
                    todo.plan = line.plan;
                    todo.doing = line.doing;
                    todo.repeat = line.repeat;
                    todo.planned = line.planned;
                    todo.prio = line.prio;
                    todo.goals = line.goals;
                    todo.meta = line.meta;
                }
                todos.push(todo);
            }
            Ok(())
        })?;
        Ok(todos)
    }
}

#[derive(Debug, Default)]
pub struct Agenda {
    pub overdue: Vec<Todo>,
    pub today: Vec<Todo>,
    pub upcoming: Vec<Todo>,
    pub undated: usize,
}

/// Puts dated todos in three groups, each sorted by the start of its due period then text: overdue once the period
/// has ended, today when due that very day, upcoming otherwise (a month still running is upcoming).
pub fn plan(todos: Vec<Todo>, today: Date) -> Agenda {
    let mut agenda = Agenda::default();
    let mut dated = Vec::new();
    for mut todo in todos {
        let Some((start, end)) = period(&todo.due) else {
            agenda.undated += 1;
            continue;
        };
        todo.due_label = due_label(&todo.due, today);
        dated.push((start, end, todo));
    }
    dated.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.text.cmp(&b.2.text)));

    for (_, end, todo) in dated {
        if end < today {
            agenda.overdue.push(todo);
        } else if todo.due == today.to_string() {
            agenda.today.push(todo);
        } else {
            agenda.upcoming.push(todo);
        }
    }
    agenda
}

/// The first and last day of a due: a day, a month (2026-12), a quarter (2027-Q1) or a year.
pub fn period(due: &str) -> Option<(Date, Date)> {
    let caps = DUE.captures(due)?;
    let year: i16 = caps[1].parse().ok()?;
    let number = |i: usize| caps.get(i).and_then(|m| m.as_str().parse::<i8>().ok());

    if caps.get(3).is_some() {
        let day: Date = due.parse().ok()?;
        return Some((day, day));
    }
    if let Some(month) = number(2) {
        let start = Date::new(year, month, 1).ok()?;
        return Some((start, start.last_of_month()));
    }
    if let Some(quarter) = number(4) {
        let start = Date::new(year, (quarter - 1) * 3 + 1, 1).ok()?;
        let end = start.checked_add(3.months()).ok()?.checked_sub(1.day()).ok()?;
        return Some((start, end));
    }
    Some((Date::new(year, 1, 1).ok()?, Date::new(year, 12, 31).ok()?))
}

/// A due in plain French: « 7 déc. », « 15 janv. 2027 », « nov. 2026 », « T1 2027 ».
pub fn due_label(due: &str, today: Date) -> String {
    let (Some(caps), Some((start, _))) = (DUE.captures(due), period(due)) else {
        return due.to_owned();
    };
    let month = MONTHS[(start.month() - 1) as usize];

    if caps.get(3).is_some() {
        let mut label = format!("{} {month}", start.day());
        if start.year() != today.year() {
            label += &format!(" {}", start.year());
        }
        label
    } else if caps.get(2).is_some() {
        format!("{month} {}", start.year())
    } else if let Some(quarter) = caps.get(4) {
        format!("T{} {}", quarter.as_str(), start.year())
    } else {
        caps[1].to_owned()
    }
}

/// An estimate for people: 30m → « 30 min », 2h → « 2 h », 1h30m → « 1 h 30 ».
pub fn estimate_label(est: &str) -> String {
    let Some(caps) = ESTIMATE.captures(est.trim()).filter(|_| !est.is_empty()) else {
        return est.to_owned();
    };
    match (caps.get(1), caps.get(2)) {
        (Some(hours), Some(minutes)) => format!("{} h {}", hours.as_str(), minutes.as_str()),
        (Some(hours), None) => format!("{} h", hours.as_str()),
        (None, Some(minutes)) => format!("{} min", minutes.as_str()),
        (None, None) => est.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn texts(todos: &[Todo]) -> String {
        todos.iter().map(|todo| todo.text.as_str()).collect::<Vec<_>>().join(" | ")
    }

    #[test]
    fn parse_todo_reads_text_and_fields() {
        let todo = parse_todo("- [ ] Write the overdue report [goal:: W-1] [due:: 2026-12-01] [est:: 30m]").unwrap();
        assert_eq!(todo.text, "Write the overdue report");
        assert_eq!(todo.due, "2026-12-01");
        assert_eq!(todo.est, "30m");
        assert_eq!(todo.goal, "W-1");
    }

    #[test]
    fn parse_todo_skips_done_routines_subtasks_and_prose() {
        for line in [
            "- [x] Already done [due:: 2026-11-01]",
            "- [ ] Daily standup [every:: day]",
            "  - [ ] Subtask stays out [due:: 2026-12-02]",
            "Some prose - [ ] not a todo",
            "## Heading",
        ] {
            assert!(parse_todo(line).is_none(), "{line:?} should not be an open todo");
        }
    }

    #[test]
    fn due_periods() {
        for (due, start, end) in [
            ("2026-12-07", "2026-12-07", "2026-12-07"),
            ("2026-11", "2026-11-01", "2026-11-30"),
            ("2027-Q1", "2027-01-01", "2027-03-31"),
            ("2027", "2027-01-01", "2027-12-31"),
        ] {
            assert_eq!(period(due), Some((day(start), day(end))), "period({due:?})");
        }
        assert_eq!(period("soon"), None);
        assert_eq!(period("2026-13"), None);
    }

    #[test]
    fn due_labels_speak_french() {
        let today = day("2026-12-07");
        for (due, want) in [
            ("2026-12-07", "7 déc."),
            ("2027-01-15", "15 janv. 2027"),
            ("2026-11", "nov. 2026"),
            ("2027-Q1", "T1 2027"),
            ("2027", "2027"),
        ] {
            assert_eq!(due_label(due, today), want, "due_label({due:?})");
        }
    }

    #[test]
    fn estimate_labels() {
        for (est, want) in [("30m", "30 min"), ("2h", "2 h"), ("1h30m", "1 h 30"), ("", ""), ("1h30", "1 h 30")] {
            assert_eq!(estimate_label(est), want, "estimate_label({est:?})");
        }
    }

    #[test]
    fn the_agenda_sorts_and_buckets_open_todos() {
        let agenda = plan(fixture(false).todos().unwrap(), day("2026-12-07"));

        assert_eq!(texts(&agenda.overdue), "Month deadline | Write the overdue report");
        assert_eq!(texts(&agenda.today), "Book the doctor | Call the bank today");
        assert_eq!(texts(&agenda.upcoming), "Ship the beta | Plan the quarter");
        assert_eq!(agenda.undated, 1);
        assert_eq!(agenda.today[1].folder, "projects/alpha");
        assert_eq!(agenda.today[1].folder_title, "Projet Alpha");
    }

    #[test]
    fn todos_leave_private_and_archived_out() {
        for todo in fixture(false).todos().unwrap() {
            assert!(
                !todo.text.contains("secret") && !todo.text.contains("Archived"),
                "{:?} should be hidden",
                todo.text
            );
        }
    }
}
