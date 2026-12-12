//! Routines: recurring habits (`- [ ] Text [every:: …]`) with how they stand today (`@cockpit/core/routines`), and
//! their check-ins in each folder's `Routine Log.md`.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::sync::LazyLock;

use jiff::ToSpan;
use jiff::civil::Date;
use regex::Regex;
use serde::Serialize;

use super::line::{hash_line, parse_line};
use super::todo_write::{TodoRef, base};
use super::{Brain, Change, Commit, Error, estimate_label, first_of};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub id: String,
    pub hash: String,
    pub text: String,
    pub name: String,
    #[serde(skip)]
    pub every: String,
    pub cadence: String,
    pub part: String,
    pub est_label: String,
    pub folder: String,
    pub folder_title: String,
    pub due_today: bool,
    pub done_today: bool,
    pub skipped: bool,
    pub streak: u32,
    pub unit: String,
    pub grace: bool,
    pub progress: Option<Progress>,
    #[serde(skip)]
    pub dates: Vec<String>,
    #[serde(skip)]
    pub skips: Vec<String>,
    #[serde(skip)]
    pub est: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Progress {
    pub count: usize,
    pub target: usize,
}

/// Parts of the day a routine's `[when::]` names, in page order.
pub const PARTS: [&str; 4] = ["morning", "afternoon", "evening", "anytime"];

pub(crate) static TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,2})(?:[:h](\d{2})?)?$").unwrap());
static PER_WEEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d)/week$").unwrap());
static INTERVAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,2})d$").unwrap());
static LOG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^- (\d{4}-\d{2}-\d{2}) · (.+)$").unwrap());

/// Reads `[when::]` as the cockpit does: English or French names, or a time (20:00 = evening); nothing or unreadable
/// = anytime.
pub fn part_of(when: &str) -> &'static str {
    let value = when.trim().to_lowercase();
    match value.as_str() {
        "morning" | "matin" => return "morning",
        "afternoon" | "après-midi" | "apres-midi" | "midi" => return "afternoon",
        "evening" | "soir" => return "evening",
        "anytime" | "n'importe quand" => return "anytime",
        _ => {}
    }
    if let Some(caps) = TIME.captures(&value) {
        let hour: u32 = caps[1].parse().unwrap_or(99);
        let minute: u32 = caps.get(2).map_or(0, |m| m.as_str().parse().unwrap_or(99));
        if hour < 24 && minute < 60 {
            return match hour {
                0..12 => "morning",
                12..18 => "afternoon",
                _ => "evening",
            };
        }
    }
    "anytime"
}

const DOWS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

fn dow_fr(day: &str) -> Option<(&'static str, &'static str)> {
    Some(match day {
        "mon" => ("lun", "lundi"),
        "tue" => ("mar", "mardi"),
        "wed" => ("mer", "mercredi"),
        "thu" => ("jeu", "jeudi"),
        "fri" => ("ven", "vendredi"),
        "sat" => ("sam", "samedi"),
        "sun" => ("dim", "dimanche"),
        _ => return None,
    })
}

pub(crate) enum Kind {
    Sched,
    PerWeek,
    Interval,
}

pub(crate) struct Cadence {
    pub kind: Kind,
    pub days: HashSet<&'static str>,
    pub n: usize,
    pub label: String,
}

pub(crate) fn parse_every(every: &str) -> Cadence {
    let every = every.trim().to_lowercase();
    let all: HashSet<&'static str> = DOWS.into_iter().collect();
    let sched = |days, label: &str| Cadence { kind: Kind::Sched, days, n: 0, label: label.to_owned() };
    match every.as_str() {
        "day" => return sched(all, "tous les jours"),
        "weekdays" => return sched(["mon", "tue", "wed", "thu", "fri"].into_iter().collect(), "en semaine"),
        _ => {}
    }
    if let Some(caps) = PER_WEEK.captures(&every) {
        return Cadence {
            kind: Kind::PerWeek,
            days: HashSet::new(),
            n: caps[1].parse().unwrap_or(1),
            label: format!("{}×/semaine", &caps[1]),
        };
    }
    if let Some(caps) = INTERVAL.captures(&every) {
        let n: usize = caps[1].parse().unwrap_or(1);
        let label = if n == 2 { "un jour sur deux".to_owned() } else { format!("tous les {n} jours") };
        return Cadence { kind: Kind::Interval, days: HashSet::new(), n, label };
    }
    let mut days = HashSet::new();
    let mut names = Vec::new();
    let mut single = "";
    for day in every.split(',') {
        if let Some((key, (short, long))) = DOWS.iter().find(|d| **d == day).map(|d| (*d, dow_fr(d).unwrap())) {
            days.insert(key);
            names.push(short);
            single = long;
        }
    }
    match days.len() {
        0 => sched(all, &every),
        1 => sched(days, &format!("le {single}")),
        _ => sched(days, &names.join(", ")),
    }
}

pub(crate) fn dow(day: Date) -> &'static str {
    DOWS[day.weekday().to_sunday_zero_offset() as usize]
}

fn add_days(day: Date, n: i64) -> Date {
    day.checked_add(n.days()).unwrap_or(day)
}

fn days_between(from: Date, to: Date) -> i64 {
    i64::from((to - from).get_days())
}

/// How a routine stands on `today` from its check-in days and excused days (both sorted, YYYY-MM-DD): due, done,
/// streak (« never miss twice »), progress of a « N per week » since Monday.
pub fn status(every: &str, dates: &[String], skips: &[String], today: Date) -> Routine {
    let cadence = parse_every(every);
    let done: HashSet<&str> = dates.iter().map(String::as_str).collect();
    let skip: HashSet<&str> = skips.iter().map(String::as_str).collect();
    let t = today.to_string();
    let mut routine =
        Routine { cadence: cadence.label.clone(), done_today: done.contains(t.as_str()), ..Routine::default() };
    routine.skipped = skip.contains(t.as_str()) && !routine.done_today;
    let last = dates.iter().rfind(|day| **day <= t).cloned().unwrap_or_default();

    match cadence.kind {
        Kind::Sched => {
            routine.due_today = cadence.days.contains(dow(today));
            let first = dates.first().cloned().unwrap_or_else(|| t.clone());
            let (mut misses, mut latest_missed) = (0, 0); // 0 unknown, 1 missed, 2 kept
            let mut day = today;
            for _ in 0..800 {
                let key = day.to_string();
                let current = day;
                day = add_days(day, -1);
                if !cadence.days.contains(dow(current)) {
                    continue;
                }
                if done.contains(key.as_str()) {
                    routine.streak += 1;
                    misses = 0;
                    if key != t && latest_missed == 0 {
                        latest_missed = 2;
                    }
                } else if key == t || skip.contains(key.as_str()) {
                    continue;
                } else if key < first {
                    break;
                } else {
                    misses += 1;
                    if misses > 1 {
                        break;
                    } else if latest_missed == 0 {
                        latest_missed = 1;
                    }
                }
            }
            routine.grace = latest_missed == 1 && routine.streak > 0 && !routine.done_today && !routine.skipped;
            routine.unit = if cadence.days.len() == 7 { "j" } else { "fois" }.to_owned();
            if routine.skipped {
                routine.due_today = false;
            }
        }
        Kind::PerWeek => {
            let week_start = add_days(today, -i64::from((today.weekday().to_sunday_zero_offset() + 6) % 7));
            let in_week = |days: &[String], start: Date| {
                let (from, to) = (start.to_string(), add_days(start, 7).to_string());
                days.iter().filter(|day| **day >= from && **day < to).count()
            };
            let ws = week_start.to_string();
            let count = dates.iter().filter(|day| **day >= ws && **day <= t).count();
            let target = cadence.n.saturating_sub(in_week(skips, week_start));
            routine.progress = Some(Progress { count, target });
            routine.due_today = count < target && !routine.skipped;
            routine.unit = "sem".to_owned();
            if count >= target {
                routine.streak += 1;
            }
            let (mut misses, mut last_week_missed) = (0, false);
            let mut week = add_days(week_start, -7);
            for i in 0..120 {
                let (kept, excused) = (in_week(dates, week), in_week(skips, week));
                if kept >= cadence.n.saturating_sub(excused) && (kept > 0 || excused > 0) {
                    routine.streak += 1;
                    misses = 0;
                } else {
                    misses += 1;
                    if misses > 1 {
                        break;
                    } else if i == 0 {
                        last_week_missed = true;
                    }
                }
                week = add_days(week, -7);
            }
            routine.grace = last_week_missed && routine.streak > 0 && count < target;
        }
        Kind::Interval => {
            let both: Vec<&String> =
                dates.iter().chain(skips).filter(|day| **day <= t).collect::<BTreeSet<_>>().into_iter().collect();
            let parse = |day: &str| day.parse::<Date>().unwrap_or(today);
            let since = both.last().map_or(1 << 30, |day| days_between(parse(day), today));
            let n = cadence.n as i64;
            routine.due_today = since >= n;
            routine.unit = "fois".to_owned();
            if since <= 2 * n && !last.is_empty() {
                routine.streak = 1;
                for i in (1..both.len()).rev() {
                    if *both[i] > last {
                        continue;
                    }
                    if days_between(parse(both[i - 1]), parse(both[i])) <= 2 * n {
                        if done.contains(both[i - 1].as_str()) {
                            routine.streak += 1;
                        }
                    } else {
                        break;
                    }
                }
                routine.grace = since > n;
            }
        }
    }
    routine
}

pub(crate) struct LogEntry {
    pub date: String,
    pub key: String,
    pub skip: bool,
}

const ROUTINE_LOG_HEADER: &str = "# Routine Log\n\nOne line per check-in of a recurring routine (`[every:: …]` in `Roadmap.md`), newest first. Written by the cockpit and by agents: `- YYYY-MM-DD · <routine text>`; a day excused without breaking the streak ends with ` · skip`.\n\n";

pub(crate) fn parse_log(text: &str) -> Vec<LogEntry> {
    text.split('\n')
        .filter_map(|line| {
            let caps = LOG.captures(line.trim_end_matches('\r'))?;
            let raw = caps[2].trim();
            let key = raw.strip_suffix(" · skip");
            Some(LogEntry { date: caps[1].to_owned(), key: key.unwrap_or(raw).to_owned(), skip: key.is_some() })
        })
        .collect()
}

fn format_log(mut entries: Vec<LogEntry>) -> String {
    entries.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.key.cmp(&b.key)));
    let mut out = ROUTINE_LOG_HEADER.to_owned();
    for entry in entries {
        out += &format!("- {} · {}{}\n", entry.date, entry.key, if entry.skip { " · skip" } else { "" });
    }
    out
}

impl Brain {
    /// The routines of every visible area and project, with their status on `today`.
    pub fn routines(&self, today: Date) -> Result<Vec<Routine>, Error> {
        let mut out = Vec::new();
        self.walk_folders(&mut |rel| {
            let text = match fs::read_to_string(self.root.join(rel).join("Roadmap.md")) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(error.into()),
            };
            let folder = self.folder(rel)?;
            let log = fs::read_to_string(self.root.join(rel).join("Routine Log.md")).unwrap_or_default();
            let entries = parse_log(&log);

            for (index, raw) in text.lines().enumerate() {
                let Some(line) = parse_line(raw) else { continue };
                if line.every.is_empty() || !line.indent.is_empty() {
                    continue;
                }
                let (mut dates, mut skips) = (Vec::new(), Vec::new());
                for entry in entries.iter().filter(|entry| entry.key == line.text) {
                    if entry.skip { &mut skips } else { &mut dates }.push(entry.date.clone());
                }
                dates.sort();
                skips.sort();
                let mut routine = status(&line.every, &dates, &skips, today);
                routine.id = format!("{rel}/Roadmap.md#{index}");
                routine.hash = hash_line(raw);
                routine.name = first_of([line.short.clone(), line.text.clone()]);
                routine.text = line.text;
                routine.every = line.every;
                routine.part = part_of(&line.when).to_owned();
                routine.est_label = estimate_label(&line.est);
                routine.est = line.est;
                routine.folder = rel.to_owned();
                routine.folder_title = folder.title.clone();
                routine.dates = dates;
                routine.skips = skips;
                out.push(routine);
            }
            Ok(())
        })?;
        Ok(out)
    }

    /// Writes (done) or removes (not done) `day`'s line of a routine in its folder's `Routine Log.md`
    /// (`- YYYY-MM-DD · <routine text>`, newest first; created with the cockpit's header when missing).
    pub fn check_in(&self, routine: &TodoRef, day: Date, done: bool) -> Result<Commit, Error> {
        self.apply(|tx| {
            let at = self.locate(tx, routine)?;
            if at.line.every.is_empty() || !at.line.indent.is_empty() {
                return Err(Error::BadInput);
            }
            let file = format!("{}/Routine Log.md", at.folder);
            let day = day.to_string();
            let mut kept: Vec<LogEntry> = parse_log(&tx.read(&file)?)
                .into_iter()
                .filter(|entry| !(entry.key == at.line.text && entry.date == day))
                .collect();
            if done {
                kept.push(LogEntry { date: day.clone(), key: at.line.text.clone(), skip: false });
            }
            tx.write(&file, &format_log(kept))?;
            let mark = if done { "✓" } else { "✗" };
            Ok(Change::new(file.clone(), base(&at.folder), "check-in", &format!("{} {mark} {day}", at.line.text)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::repo::tests::Copy;
    use super::*;

    fn day(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn days(list: &[&str]) -> Vec<String> {
        list.iter().map(|day| day.to_string()).collect()
    }

    #[test]
    fn an_n_per_week_routine_is_due_only_until_n_check_ins_since_monday() {
        let wed = day("2026-12-09");
        let routine = status("3/week", &days(&["2026-12-03", "2026-12-04", "2026-12-07", "2026-12-08"]), &[], wed);
        let progress = routine.progress.unwrap();
        assert!(routine.due_today && progress.count == 2 && progress.target == 3, "{routine:?}");
        let routine = status("3/week", &days(&["2026-12-07", "2026-12-08", "2026-12-09"]), &[], wed);
        assert!(!routine.due_today && routine.done_today, "{routine:?}");
        let routine = status("3/week", &days(&["2026-12-07", "2026-12-08"]), &days(&["2026-12-09"]), wed);
        assert!(!routine.due_today && routine.progress.unwrap().target == 2, "{routine:?}");
    }

    #[test]
    fn scheduled_and_interval_routines() {
        let monday = day("2026-12-07");
        let routine = status("tue", &[], &[], monday);
        assert!(!routine.due_today && routine.cadence == "le mardi", "{routine:?}");
        let routine = status("mon,thu", &[], &[], monday);
        assert!(routine.due_today && routine.cadence == "lun, jeu", "{routine:?}");
        assert!(!status("2d", &days(&["2026-12-06"]), &[], monday).due_today);
        let routine = status("2d", &days(&["2026-12-05"]), &[], monday);
        assert!(routine.due_today && routine.cadence == "un jour sur deux", "{routine:?}");
        let routine = status("day", &days(&["2026-12-04", "2026-12-05"]), &[], monday);
        assert!(routine.streak == 2 && routine.grace, "one miss: {routine:?}");
        assert_eq!(status("day", &days(&["2026-12-04"]), &[], monday).streak, 0);
    }

    #[test]
    fn parts_of_the_day() {
        for (when, want) in [
            ("", "anytime"),
            ("matin", "morning"),
            ("soir", "evening"),
            ("20:00", "evening"),
            ("14h", "afternoon"),
            ("après-midi", "afternoon"),
            ("weird", "anytime"),
        ] {
            assert_eq!(part_of(when), want, "{when:?}");
        }
    }

    #[test]
    fn a_check_in_adds_a_line_to_the_routine_log_and_can_be_undone() {
        let copy = Copy::new();
        let brain = copy.brain();
        let monday = day("2026-12-07");
        let find = |brain: &Brain| {
            brain.routines(monday).unwrap().into_iter().find(|routine| routine.text == "Daily standup").unwrap()
        };
        let routine = find(&brain);
        assert!(routine.due_today && !routine.done_today && routine.part == "anytime", "{routine:?}");

        let todo = TodoRef { id: routine.id, hash: routine.hash };
        let commit = brain.check_in(&todo, monday, true).unwrap();
        let log = copy.read("projects/alpha/Routine Log.md");
        assert!(log.starts_with("# Routine Log\n") && log.contains("\n- 2026-12-07 · Daily standup\n"), "{log}");
        assert_eq!(commit.subject, r#"done: alpha: cockpit check-in "Daily standup ✓ 2026-12-07""#);
        assert!(find(&brain).done_today);
        brain.undo(&commit.sha).unwrap();

        let todo = brain.todos().unwrap().into_iter().find(|todo| todo.text == "Ship the beta").unwrap();
        let not_a_routine = TodoRef { id: todo.id, hash: todo.hash };
        assert!(brain.check_in(&not_a_routine, monday, true).is_err());
    }
}
