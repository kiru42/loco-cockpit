//! Todo writes: tick, postpone, edit, add. Each names the line it saw (`TodoRef`) and goes through `Brain::apply`.

use jiff::ToSpan;
use jiff::civil::Date;
use serde::Serialize;

use super::line::{Line, hash_line, next_occurrence, normalize_due, normalize_est, parse_line, valid_day};
use super::{Brain, Change, Commit, Error, Tx, due_label};

/// The line a write is about, as the page saw it: `<file>#<line index>` and the line's hash.
#[derive(Debug, Clone, Default)]
pub struct TodoRef {
    pub id: String,
    pub hash: String,
}

/// A todo typed in « Nouvelle todo ».
#[derive(Debug, Clone, Default)]
pub struct NewTodo {
    pub folder: String,
    pub text: String,
    pub due: String,
    pub est: String,
}

/// The text, due and estimate « Modifier » rewrites; the other fields of the line stay as written.
#[derive(Debug, Clone, Default)]
pub struct TodoEdit {
    pub text: String,
    pub due: String,
    pub est: String,
}

pub(crate) struct Located {
    pub file: String,
    pub lines: Vec<String>,
    pub index: usize,
    pub line: Line,
    pub folder: String,
}

impl Located {
    fn write(&self, tx: &mut Tx) -> Result<(), Error> {
        tx.write(&self.file, &self.lines.join("\n"))
    }

    fn change(&self, action: &str, summary: &str) -> Change {
        Change::new(self.file.clone(), base(&self.folder), action, summary)
    }
}

pub(crate) fn base(folder: &str) -> &str {
    folder.rsplit('/').next().unwrap_or(folder)
}

/// A focus-session note under a todo (`  - 2026-12-01 · 25 min · text`).
fn is_time_log(line: &str) -> bool {
    static TIME_LOG: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^(\s+)- (\d{4}-\d{2}-\d{2}) · (\d+) min · (.+)$").unwrap());
    TIME_LOG.is_match(line)
}

pub(crate) fn block_end(lines: &[String], index: usize) -> usize {
    let mut end = index + 1;
    while end < lines.len() && lines[end].starts_with([' ', '\t']) && !lines[end].trim().is_empty() {
        end += 1;
    }
    end
}

impl Brain {
    /// Finds the line a ref names; when lines moved it falls back to the only line with that hash. `Stale` when the
    /// line changed since the page read it.
    pub(crate) fn locate(&self, tx: &Tx, todo: &TodoRef) -> Result<Located, Error> {
        let (file, index) = todo.id.split_once('#').ok_or(Error::Invalid)?;
        let index: usize = index.parse().map_err(|_| Error::Invalid)?;
        let (folder, name) = file.rsplit_once('/').ok_or(Error::Invalid)?;
        if name != "Roadmap.md" || !self.writable_folder(folder) {
            return Err(Error::Invalid);
        }
        let lines: Vec<String> = tx.read(file)?.split('\n').map(str::to_owned).collect();
        let found = if lines.get(index).is_some_and(|line| hash_line(line) == todo.hash) {
            Some(index)
        } else {
            let mut matching = lines.iter().enumerate().filter(|(_, line)| hash_line(line) == todo.hash);
            match (matching.next(), matching.next()) {
                (Some((i, _)), None) => Some(i),
                _ => None,
            }
        };
        let index = found.ok_or(Error::Stale)?;
        let line = parse_line(&lines[index]).ok_or(Error::Stale)?;
        Ok(Located { file: file.to_owned(), lines, index, line, folder: folder.to_owned() })
    }

    /// A visible area or project of the brain (an About.md under projects/ or areas/, not private).
    pub(crate) fn writable_folder(&self, folder: &str) -> bool {
        let mut found = false;
        let _ = self.walk_folders(&mut |rel| {
            found |= rel == folder;
            Ok(())
        });
        found
    }

    /// Marks a todo done today (`- [x] … [done:: today]`). A repeating todo leaves its next occurrence right after it,
    /// with its description and its checklist unticked.
    pub fn tick(&self, todo: &TodoRef, today: Date) -> Result<Commit, Error> {
        self.apply(|tx| {
            let mut at = self.locate(tx, todo)?;
            let current = at.line.clone();
            if !current.every.is_empty() || current.done {
                return Err(Error::BadInput);
            }
            let done =
                Line { done: true, doing: false, done_on: today.to_string(), kept: String::new(), ..current.clone() };
            at.lines[at.index] = done.format();
            let mut summary = current.text.clone();
            if !current.repeat.is_empty() {
                let spawned = next_occurrence(&current, today);
                let end = block_end(&at.lines, at.index);
                let mut block = vec![spawned.format()];
                for line in &at.lines[at.index + 1..end] {
                    if parse_line(line).is_some() {
                        block.push(line.replace("[x]", "[ ]").replace("[X]", "[ ]"));
                    } else if !is_time_log(line) {
                        block.push(line.clone());
                    }
                }
                at.lines.splice(end..end, block);
                summary += &format!(" (next: {})", spawned.text);
            }
            at.write(tx)?;
            Ok(at.change("done", &summary))
        })
    }

    /// Moves a todo to `day` (the owner's rule): a planned todo moves its do-date, else its due moves; a
    /// todo with neither gets a do-date, never an invented deadline; a repeating todo always moves its do-date. A todo
    /// in progress moved past today goes back to the backlog.
    pub fn postpone(&self, todo: &TodoRef, day: &str, today: Date) -> Result<Commit, Error> {
        let moved = valid_day(day).filter(|moved| *moved >= today).ok_or(Error::BadInput)?;
        self.apply(|tx| {
            let mut at = self.locate(tx, todo)?;
            let mut line = at.line.clone();
            if !line.every.is_empty() || line.done {
                return Err(Error::BadInput);
            }
            if !line.plan.is_empty() || line.due.is_empty() || !line.repeat.is_empty() {
                line.plan = day.to_owned();
            } else {
                line.due = day.to_owned();
            }
            if line.doing && moved > today {
                line.doing = false;
            }
            at.lines[at.index] = line.format();
            at.write(tx)?;
            Ok(at.change("edit", &format!("{} → {day}", line.text)))
        })
    }

    /// Rewrites a todo's text, due and estimate.
    pub fn edit_todo(&self, todo: &TodoRef, edit: &TodoEdit) -> Result<Commit, Error> {
        let text = edit.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let due = normalize_due(&edit.due)?;
        let est = normalize_est(&edit.est)?;
        if text.is_empty() {
            return Err(Error::BadInput);
        }
        self.apply(|tx| {
            let mut at = self.locate(tx, todo)?;
            let mut line = at.line.clone();
            if !line.every.is_empty() {
                return Err(Error::BadInput);
            }
            line.text = text;
            line.due = due;
            line.est = est;
            at.lines[at.index] = line.format();
            at.write(tx)?;
            Ok(at.change("edit", &line.text))
        })
    }

    /// Writes a new todo after the last top-level todo of the folder's Roadmap.md (created when missing).
    pub fn add_todo(&self, new: &NewTodo) -> Result<Commit, Error> {
        let text = new.text.replace('[', "(").replace(']', ")").split_whitespace().collect::<Vec<_>>().join(" ");
        let due = normalize_due(&new.due)?;
        let est = normalize_est(&new.est)?;
        if text.is_empty() || !self.writable_folder(&new.folder) {
            return Err(Error::BadInput);
        }
        let line = Line { text: text.clone(), due, est, ..Line::default() }.format();
        self.apply(|tx| {
            let file = format!("{}/Roadmap.md", new.folder);
            let change = Change::new(file.clone(), base(&new.folder), "add", &text);
            if !tx.exists(&file) {
                tx.write(&file, &format!("# Roadmap\n\n{line}\n"))?;
                return Ok(change);
            }
            let mut lines: Vec<String> = tx.read(&file)?.split('\n').map(str::to_owned).collect();
            let last = lines.iter().rposition(|raw| parse_line(raw).is_some_and(|parsed| parsed.indent.is_empty()));
            match last {
                Some(last) => {
                    let end = block_end(&lines, last);
                    lines.insert(end, line);
                }
                None => {
                    while lines.last().is_some_and(String::is_empty) {
                        lines.pop();
                    }
                    lines.extend([String::new(), line, String::new()]);
                }
            }
            tx.write(&file, &lines.join("\n"))?;
            Ok(change)
        })
    }

    /// The text of the todo a ref names, for the page's message ("" when it is not found).
    pub fn todo_text(&self, todo: &TodoRef) -> String {
        let tx = Tx::reader(self.root.clone());
        self.locate(&tx, todo).map(|at| at.line.text).unwrap_or_default()
    }
}

/// One quick choice of « Reporter à… ».
#[derive(Debug, Clone, Serialize)]
pub struct Move {
    pub label: String,
    pub day: String,
    pub short: String,
}

/// The quick days « Reporter à… » offers: tomorrow, next Monday, the end of the week (the coming
/// Sunday; on a Sunday the next one), a day already offered left out.
pub fn moves(today: Date) -> Vec<Move> {
    let to_sunday = i64::from(7 - today.weekday().to_sunday_zero_offset()) % 7;
    let week_end = if to_sunday == 0 { 7 } else { to_sunday };
    let day = |n: i64| today.checked_add(n.days()).unwrap_or(today).to_string();
    let mut out: Vec<Move> = Vec::new();
    for (label, day) in [("Demain", day(1)), ("Lundi prochain", day(to_sunday + 1)), ("Fin de semaine", day(week_end))]
    {
        if out.iter().all(|other| other.day != day) {
            out.push(Move { label: label.to_owned(), short: due_label(&day, today), day });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::repo::tests::Copy;
    use super::*;

    const ROADMAP: &str = "projects/alpha/Roadmap.md";

    fn monday() -> Date {
        "2026-12-07".parse().unwrap()
    }

    fn ref_of(brain: &Brain, text: &str) -> TodoRef {
        let todo = brain
            .todos()
            .unwrap()
            .into_iter()
            .find(|todo| todo.text == text)
            .unwrap_or_else(|| panic!("no todo {text:?}"));
        TodoRef { id: todo.id, hash: todo.hash }
    }

    fn line_with(copy: &Copy, file: &str, text: &str) -> String {
        copy.read(file).lines().find(|line| line.contains(text)).unwrap_or_default().to_owned()
    }

    fn write_and_commit(copy: &Copy, file: &str, text: &str) {
        std::fs::write(copy.dir.join(file), text).unwrap();
        copy.git(&["-c", "user.name=Agent", "-c", "user.email=agent@example.com", "commit", "-qam", "agent edit"]);
    }

    #[test]
    fn ticking_writes_the_todo_as_done_today() {
        let copy = Copy::new();
        let brain = copy.brain();
        let commit = brain.tick(&ref_of(&brain, "Call the bank today"), monday()).unwrap();
        assert_eq!(
            line_with(&copy, ROADMAP, "Call the bank"),
            "- [x] Call the bank today [due:: 2026-12-07] [est:: 15m] [done:: 2026-12-07]"
        );
        assert_eq!(commit.subject, r#"done: alpha: cockpit done "Call the bank today""#);
        assert!(brain.todos().unwrap().iter().all(|todo| todo.text != "Call the bank today"));
    }

    #[test]
    fn ticking_a_repeating_todo_leaves_the_next_one() {
        let copy = Copy::new();
        let brain = copy.brain();
        let new = NewTodo {
            folder: "projects/alpha".into(),
            text: "Pay rent 2026-12".into(),
            due: "2026-12-05".into(),
            ..NewTodo::default()
        };
        assert!(!brain.add_todo(&new).unwrap().sha.is_empty());
        let text = copy.read(ROADMAP).replacen("[due:: 2026-12-05]", "[due:: 2026-12-05] [repeat:: monthly]", 1);
        write_and_commit(&copy, ROADMAP, &text);

        brain.tick(&ref_of(&brain, "Pay rent 2026-12"), monday()).unwrap();
        let got = copy.read(ROADMAP);
        let want = "- [x] Pay rent 2026-12 [due:: 2026-12-05] [done:: 2026-12-07]\n- [ ] Pay rent 2027-01 [due:: 2027-01-05] [repeat:: monthly]";
        assert!(got.contains(want), "missing {want:?} in\n{got}");
    }

    #[test]
    fn postpone_follows_the_cockpit_rule() {
        let copy = Copy::new();
        let brain = copy.brain();

        brain.postpone(&ref_of(&brain, "Ship the beta"), "2026-12-22", monday()).unwrap();
        assert_eq!(line_with(&copy, ROADMAP, "Ship the beta"), "- [ ] Ship the beta [due:: 2026-12-22] [est:: 2h]");
        brain.postpone(&ref_of(&brain, "Undated idea"), "2026-12-08", monday()).unwrap();
        assert_eq!(line_with(&copy, ROADMAP, "Undated idea"), "- [ ] Undated idea [est:: 10m] [plan:: 2026-12-08]");
        brain.postpone(&ref_of(&brain, "Undated idea"), "2026-12-09", monday()).unwrap();
        assert_eq!(line_with(&copy, ROADMAP, "Undated idea"), "- [ ] Undated idea [est:: 10m] [plan:: 2026-12-09]");
        let past = brain.postpone(&ref_of(&brain, "Undated idea"), "2026-12-06", monday());
        assert!(matches!(past, Err(Error::BadInput)), "{past:?}");
    }

    #[test]
    fn adding_a_todo_writes_the_brain_format_after_the_last_todo() {
        let copy = Copy::new();
        let brain = copy.brain();
        let commit = brain
            .add_todo(&NewTodo {
                folder: "projects/beta".into(),
                text: "  Send [the] invoice ".into(),
                due: "2026-12-15".into(),
                est: "45 min".into(),
            })
            .unwrap();
        assert_eq!(
            line_with(&copy, "projects/beta/Roadmap.md", "invoice"),
            "- [ ] Send (the) invoice [due:: 2026-12-15] [est:: 45m]"
        );
        assert_eq!(commit.subject, r#"done: beta: cockpit add "Send (the) invoice""#);

        for (folder, text, due, est) in [
            ("projects/beta", "x", "soon", ""),
            ("projects/beta", "x", "", "forever"),
            ("projects/beta", "  ", "", ""),
            ("areas/finance", "private", "", ""),
            ("projects/nope", "x", "", ""),
        ] {
            let bad = NewTodo { folder: folder.into(), text: text.into(), due: due.into(), est: est.into() };
            let result = brain.add_todo(&bad);
            assert!(matches!(result, Err(Error::BadInput)), "{bad:?}: {result:?}");
        }
    }

    #[test]
    fn editing_keeps_the_other_fields() {
        let copy = Copy::new();
        let brain = copy.brain();
        let edit = TodoEdit { text: "Write the report".into(), due: "2026-12".into(), est: "1h".into() };
        brain.edit_todo(&ref_of(&brain, "Write the overdue report"), &edit).unwrap();
        assert_eq!(
            line_with(&copy, ROADMAP, "Write the report"),
            "- [ ] Write the report [goal:: W-1] [due:: 2026-12] [est:: 1h]"
        );
    }

    #[test]
    fn a_write_on_a_line_that_changed_is_refused() {
        let copy = Copy::new();
        let brain = copy.brain();
        let todo = ref_of(&brain, "Ship the beta");
        write_and_commit(&copy, ROADMAP, &copy.read(ROADMAP).replacen("Ship the beta", "Ship the beta now", 1));

        assert!(matches!(brain.tick(&todo, monday()), Err(Error::Stale)));
        let private = TodoRef { id: "areas/finance/Roadmap.md#0".into(), hash: "x".into() };
        assert!(matches!(brain.tick(&private, monday()), Err(Error::Invalid)));
    }

    #[test]
    fn moves_offer_tomorrow_next_monday_and_the_end_of_the_week() {
        let days = |today: &str| -> Vec<String> {
            moves(today.parse().unwrap()).into_iter().map(|choice| choice.day).collect()
        };
        assert_eq!(days("2026-12-07"), ["2026-12-08", "2026-12-14", "2026-12-13"]);
        assert_eq!(days("2026-12-12"), ["2026-12-13", "2026-12-14"]);
    }
}
