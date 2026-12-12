//! One checkbox line of a Roadmap as the TS cockpit reads and writes it (`apps/server/src/modules/tasks/line.ts`).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::LazyLock;

use jiff::ToSpan;
use jiff::civil::Date;
use regex::Regex;
use sha1::{Digest, Sha1};

use super::{Error, period};

/// A checkbox line. Fields the cockpit does not know stay in `text`, as written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub indent: String,
    pub text: String,
    pub done: bool,
    pub doing: bool,
    pub goals: Vec<String>,
    pub due: String,
    pub done_on: String,
    pub every: String,
    pub meta: bool,
    pub est: String,
    pub short: String,
    pub repeat: String,
    pub spent: String,
    pub planned: String,
    pub plan: String,
    pub slot: String,
    pub when: String,
    pub prio: String,
    pub countdown: bool,
    pub kept: String,
    pub link: String,
}

static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)[-*] \[( |x|X)\] (.*)$").unwrap());
static KNOWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\s*\[(goal|due|status|done|every|meta|est|short|repeat|spent|planned|plan|slot|when|prio|countdown|kept|link):: ([^\]]*)\]",
    )
    .unwrap()
});
static TRUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(true|yes|1)$").unwrap());
static DAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap());
static EST_IN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,2}h(\d{1,2})?|\d{1,3}m|\d{1,2}h\d{1,2}m)$").unwrap());
static DATE_IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{4}-\d{2}(?:-\d{2})?\b").unwrap());
static MONTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})-(\d{2})$").unwrap());
static QUARTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{4})-Q([1-4])$").unwrap());

/// Reads a checkbox line (None: not one).
pub fn parse_line(raw: &str) -> Option<Line> {
    let caps = LINE.captures(raw.trim_end_matches('\r'))?;
    let mut fields: HashMap<String, String> = HashMap::new();
    for field in KNOWN.captures_iter(&caps[3]) {
        fields.insert(field[1].to_owned(), field[2].trim().to_owned());
    }
    let text = KNOWN.replace_all(&caps[3], "").trim().to_owned();
    let field = |key: &str| fields.get(key).cloned().unwrap_or_default();
    let mut line = Line {
        indent: caps[1].to_owned(),
        text,
        done: &caps[2] != " ",
        due: field("due"),
        done_on: field("done"),
        every: field("every"),
        meta: TRUE.is_match(&field("meta")),
        est: field("est"),
        short: field("short"),
        repeat: field("repeat"),
        spent: field("spent"),
        planned: field("planned"),
        plan: field("plan"),
        slot: field("slot"),
        when: field("when"),
        prio: field("prio"),
        countdown: TRUE.is_match(&field("countdown")),
        kept: field("kept"),
        link: field("link"),
        ..Line::default()
    };
    line.doing = !line.done && field("status") == "doing";
    line.goals = field("goal").split([',', ' ', '\t']).filter(|goal| !goal.is_empty()).map(str::to_uppercase).collect();
    if !line.every.is_empty() {
        line.done = false;
        line.doing = false;
        line.done_on.clear();
        line.repeat.clear();
        line.plan.clear();
        line.slot.clear();
        line.kept.clear();
    }
    Some(line)
}

impl Line {
    /// Writes the line back in the cockpit's field order (goal, due, prio, repeat, countdown, est, spent, planned,
    /// plan, slot, short, status, meta, link, kept, done); a done todo drops what only an open one needs.
    pub fn format(&self) -> String {
        let text = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut out = String::new();
        let add = |out: &mut String, key: &str, value: &str| {
            if !value.is_empty() {
                let _ = write!(out, " [{key}:: {value}]");
            }
        };
        let goals = self.goals.join(", ");
        if !self.every.is_empty() {
            let _ = write!(out, "{}- [ ] {text}", self.indent);
            add(&mut out, "goal", &goals);
            add(&mut out, "every", &self.every);
            add(&mut out, "when", &self.when);
            add(&mut out, "est", &self.est);
            add(&mut out, "short", &self.short);
            if self.meta {
                add(&mut out, "meta", "true");
            }
            add(&mut out, "link", &self.link);
            return out;
        }
        let open = |value: &str| if self.done { String::new() } else { value.to_owned() };
        let _ = write!(out, "{}- [{}] {text}", self.indent, if self.done { "x" } else { " " });
        add(&mut out, "goal", &goals);
        add(&mut out, "due", &self.due);
        add(&mut out, "prio", &self.prio);
        add(&mut out, "repeat", &open(&self.repeat));
        if self.countdown {
            add(&mut out, "countdown", &open("true"));
        }
        add(&mut out, "est", &self.est);
        add(&mut out, "spent", &self.spent);
        add(&mut out, "planned", &open(&self.planned));
        add(&mut out, "plan", &open(&self.plan));
        if !self.plan.is_empty() {
            add(&mut out, "slot", &open(&self.slot));
        }
        add(&mut out, "short", &self.short);
        if self.doing && !self.done {
            add(&mut out, "status", "doing");
        }
        if self.meta {
            add(&mut out, "meta", "true");
        }
        add(&mut out, "link", &self.link);
        add(&mut out, "kept", &open(&self.kept));
        if self.done {
            add(&mut out, "done", &self.done_on);
        }
        out
    }
}

/// Identifies a line's exact text: a write names the line it saw, and is refused when it changed.
pub fn hash_line(raw: &str) -> String {
    hex::encode(Sha1::digest(raw.as_bytes()))[..12].to_owned()
}

/// Reads a real YYYY-MM-DD.
pub fn valid_day(text: &str) -> Option<Date> {
    DAY.is_match(text).then(|| text.parse().ok()).flatten()
}

/// Checks a due (YYYY-MM-DD, YYYY-MM, YYYY-Qn, YYYY); "" stays "".
pub fn normalize_due(text: &str) -> Result<String, Error> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    period(text).map(|_| text.to_owned()).ok_or(Error::BadInput)
}

/// Checks an estimate (45m, 1h, 1h30, « 45 min »); "" stays "".
pub fn normalize_est(text: &str) -> Result<String, Error> {
    let mut est = text.split_whitespace().collect::<String>().to_lowercase();
    if est.ends_with("min") {
        est.truncate(est.len() - 2);
    }
    if est.is_empty() {
        return Ok(est);
    }
    if EST_IN.is_match(&est) { Ok(est) } else { Err(Error::BadInput) }
}

/// Moves a due or a date in a repeating todo's text by one period (`line.ts` shiftDate).
fn shift_date(text: &str, repeat: &str) -> String {
    let days: i32 = match repeat {
        "daily" => 1,
        "weekly" => 7,
        _ => repeat.strip_suffix('d').and_then(|n| n.parse().ok()).unwrap_or(0),
    };
    let months: i32 = match repeat {
        "monthly" => 1,
        "quarterly" => 3,
        "yearly" => 12,
        _ => 0,
    };
    if let Some(day) = valid_day(text) {
        if days > 0 {
            return day.checked_add(days.days()).map_or(text.to_owned(), |d| d.to_string());
        }
        let (year, month, dom) = add_months(day.year().into(), day.month().into(), day.day().into(), months);
        return format!("{year}-{month:02}-{dom:02}");
    }
    if let Some(caps) = MONTH.captures(text) {
        let n = if months == 0 { 1.max((days + 15) / 30) } else { months };
        let (year, month, _) = add_months(caps[1].parse().unwrap(), caps[2].parse().unwrap(), 0, n);
        return format!("{year}-{month:02}");
    }
    if let Some(caps) = QUARTER.captures(text) {
        let n = if months == 0 { 3 } else { months };
        let year: i32 = caps[1].parse().unwrap();
        let quarter: i32 = caps[2].parse().unwrap();
        let t = year * 4 + quarter - 1 + 1.max((n + 1) / 3);
        return format!("{}-Q{}", t / 4, t % 4 + 1);
    }
    if text.len() == 4
        && let Ok(year) = text.parse::<i32>()
    {
        return (year + 1).to_string();
    }
    text.to_owned()
}

fn add_months(year: i32, month: i32, day: i32, n: i32) -> (i32, i32, i32) {
    let t = year * 12 + month - 1 + n;
    let (new_year, new_month) = (t / 12, t % 12 + 1);
    if day == 0 {
        return (new_year, new_month, 0);
    }
    let last = last_day(new_year, new_month);
    if day == last_day(year, month) {
        return (new_year, new_month, last);
    }
    (new_year, new_month, day.min(last))
}

fn last_day(year: i32, month: i32) -> i32 {
    Date::new(year as i16, month as i8, 1).map(|date| date.last_of_month().day().into()).unwrap_or(28)
}

/// The todo a repeating one leaves behind when ticked: due and every date in its text shifted.
pub fn next_occurrence(line: &Line, today: Date) -> Line {
    let due = if line.due.is_empty() { today.to_string() } else { line.due.clone() };
    Line {
        due: shift_date(&due, &line.repeat),
        text: DATE_IN.replace_all(&line.text, |caps: &regex::Captures| shift_date(&caps[0], &line.repeat)).into_owned(),
        done: false,
        doing: false,
        done_on: String::new(),
        spent: String::new(),
        planned: String::new(),
        plan: String::new(),
        slot: String::new(),
        kept: String::new(),
        ..line.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_keeps_its_fields_through_parse_and_format() {
        for raw in [
            "- [ ] Text [goal:: AI-11, F-2] [due:: 2026-11-30] [est:: 1h] [plan:: 2026-12-01] [slot:: soir] [status:: doing]",
            "- [x] Text [goal:: AI-11] [done:: 2026-11-10]",
            "- [ ] Walk [goal:: H-1] [every:: 2d] [when:: morning] [est:: 30m] [short:: Marche]",
            "  - [ ] Subtask [link:: https://example.com]",
            "- [ ] Unknown [foo:: bar] stays [due:: 2026]",
        ] {
            assert_eq!(parse_line(raw).unwrap().format(), raw);
        }
    }

    #[test]
    fn repeats_shift_dates() {
        for (text, repeat, want) in [
            ("2026-12-05", "monthly", "2027-01-05"),
            ("2026-01-31", "monthly", "2026-02-28"),
            ("2026-12-07", "weekly", "2026-12-14"),
            ("2026-12", "monthly", "2027-01"),
            ("2026-Q4", "quarterly", "2027-Q1"),
            ("2026", "yearly", "2027"),
        ] {
            assert_eq!(shift_date(text, repeat), want, "shift_date({text:?}, {repeat:?})");
        }
    }

    #[test]
    fn estimates_and_dues_are_checked() {
        assert_eq!(normalize_est("45 min").unwrap(), "45m");
        assert_eq!(normalize_est("1h30").unwrap(), "1h30");
        assert!(normalize_est("forever").is_err());
        assert_eq!(normalize_due(" 2027-Q1 ").unwrap(), "2027-Q1");
        assert!(normalize_due("soon").is_err());
    }
}
