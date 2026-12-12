//! The load of a day against its free time and « Prochaine tâche ».

use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, LazyLock};

use jiff::ToSpan;
use jiff::civil::Date;
use regex::Regex;
use serde::Serialize;

use super::line::valid_day;
use super::routines::{Kind, dow, parse_every};
use super::{Brain, Error, Routine, Todo, period};

/// Holds the free time per weekday and dated overrides.
pub const CAPACITY_FILE: &str = "areas/work-life-balance/Capacity.md";

/// The free time (minutes) per weekday (`mon`…) and per dated override.
#[derive(Debug, Clone)]
pub struct Capacity {
    pub days: HashMap<String, i64>,
    pub dates: HashMap<String, i64>,
}

static CAP_DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^- (mon|tue|wed|thu|fri|sat|sun):\s*([\dhm]+)").unwrap());
static CAP_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^- (\d{4}-\d{2}-\d{2}):\s*([\dhm]+)").unwrap());
static EST_MIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:(\d+)h)?(?:(\d+)m?)?$").unwrap());
static BOOKED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$").unwrap());

impl Capacity {
    /// The free time of a day.
    pub fn on(&self, day: Date) -> i64 {
        self.dates.get(&day.to_string()).or_else(|| self.days.get(dow(day))).copied().unwrap_or(0)
    }
}

impl Brain {
    /// Reads Capacity.md as the cockpit does (its defaults when the file or a line is missing). Read even when private
    /// parts are hidden: it holds hours, not private text.
    pub fn capacity(&self) -> Capacity {
        let days = [("mon", 120), ("tue", 120), ("wed", 120), ("thu", 120), ("fri", 120), ("sat", 90), ("sun", 180)];
        let mut capacity = Capacity {
            days: days.into_iter().map(|(day, minutes)| (day.to_owned(), minutes)).collect(),
            dates: HashMap::new(),
        };
        let Ok(text) = fs::read_to_string(self.root.join(CAPACITY_FILE)) else {
            return capacity;
        };
        for line in text.split('\n') {
            if let Some(caps) = CAP_DAY.captures(line) {
                capacity.days.insert(caps[1].to_lowercase(), est_min(&caps[2]));
            } else if let Some(caps) = CAP_DATE.captures(line) {
                capacity.dates.insert(caps[1].to_owned(), est_min(&caps[2]));
            }
        }
        capacity
    }

    /// Reads everything a day's load needs, private parts hidden as everywhere; paused projects stay out.
    pub fn planner(&self, today: Date) -> Result<Planner, Error> {
        let todos = self.todos()?;
        let routines = self.routines(today)?;
        let paused: HashMap<String, bool> =
            self.folders()?.into_iter().map(|folder| (folder.path, folder.status == "paused")).collect();
        let is_paused = |folder: &str| paused.get(folder).copied().unwrap_or(false);
        Ok(Planner {
            today,
            todos: todos.into_iter().filter(|todo| !is_paused(&todo.folder)).collect(),
            routines: routines.into_iter().filter(|routine| !is_paused(&routine.folder)).collect(),
            capacity: self.capacity(),
            busy: None,
        })
    }
}

/// An estimate in minutes (« 1h30 » → 90); 0 when unreadable.
pub fn est_min(est: &str) -> i64 {
    let est = est.trim().to_lowercase();
    let Some(caps) = EST_MIN.captures(&est).filter(|_| !est.is_empty()) else {
        return 0;
    };
    let number = |i: usize| caps.get(i).map_or(0, |m| m.as_str().parse::<i64>().unwrap_or(0));
    number(1) * 60 + number(2)
}

/// Minutes for people: « 45 min », « 1h », « 1h05 ».
pub fn fmt_min(n: i64) -> String {
    if n < 60 {
        return format!("{n} min");
    }
    match n % 60 {
        0 => format!("{}h", n / 60),
        m => format!("{}h{m:02}", n / 60),
    }
}

fn add_days(day: Date, n: i64) -> Date {
    day.checked_add(n.days()).unwrap_or(day)
}

fn days_between(from: Date, to: Date) -> i64 {
    i64::from((to - from).get_days())
}

fn monday(day: Date) -> Date {
    add_days(day, -i64::from((day.weekday().to_sunday_zero_offset() + 6) % 7))
}

/// Where an open todo's estimate counts: its calendar booking, else its do-date, else its day due; an
/// undated todo in progress counts today. A past one counts once, on today, as late. (day, late, counted)
pub fn load_day(todo: &Todo, today: Date) -> (Date, bool, bool) {
    let at = if BOOKED.is_match(&todo.planned) {
        &todo.planned[..10]
    } else if !todo.plan.is_empty() {
        &todo.plan
    } else if valid_day(&todo.due).is_some() {
        &todo.due
    } else {
        ""
    };
    match valid_day(at) {
        None => (today, false, todo.doing),
        Some(day) if day < today => (today, true, true),
        Some(day) => (day, false, true),
    }
}

/// The minutes a routine weighs on `day`: fixed days exactly, `N/week` spread over the days left this week (a later
/// week: N/7 a day), `Nd` projected from the last check-in.
fn routine_load(routine: &Routine, est: i64, today: Date, day: Date) -> f64 {
    if est == 0 {
        return 0.0;
    }
    let cadence = parse_every(&routine.every);
    match cadence.kind {
        Kind::Sched => {
            if cadence.days.contains(dow(day)) {
                est as f64
            } else {
                0.0
            }
        }
        Kind::Interval => {
            let n = cadence.n as i64;
            if day == today {
                return if routine.due_today || routine.done_today { est as f64 } else { 0.0 };
            }
            let mut next =
                routine.dates.last().and_then(|last| last.parse::<Date>().ok()).map_or(today, |last| add_days(last, n));
            if next <= today {
                next = add_days(today, n);
            }
            while next <= day {
                if next == day {
                    return est as f64;
                }
                next = add_days(next, n);
            }
            0.0
        }
        Kind::PerWeek => {
            let n = cadence.n as i64;
            let week_start = monday(day);
            if week_start != monday(today) {
                return (est * n) as f64 / 7.0;
            }
            let (from, to) = (week_start.to_string(), today.to_string());
            let done = routine.dates.iter().filter(|d| **d >= from && **d < to).count() as i64;
            let left = (n - done).max(0);
            let days_left = 7 - i64::from((today.weekday().to_sunday_zero_offset() + 6) % 7);
            if day < today {
                return 0.0;
            }
            (est * left) as f64 / days_left as f64
        }
    }
}

/// One day's load against its free time.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Load {
    pub day: String,
    pub own: i64,
    pub todos: i64,
    pub routines: i64,
    pub late: i64,
    pub late_count: i64,
    pub busy: i64,
    pub total: i64,
    pub cap: i64,
    pub left: i64,
    pub level: String,
    pub no_est: i64,
    pub phrase: String,
    pub figure: String,
    pub items: Option<Vec<Todo>>,
    /// Routines of the day (fixed days and due `Nd`); flexible ones are only in the figure.
    pub routine_items: Option<Vec<Routine>>,
}

/// Level of a load: red past the free time, amber past 90 %.
pub fn level(total: i64, cap: i64) -> &'static str {
    if cap >= 0 && total > cap {
        "over"
    } else if cap > 0 && total as f64 > cap as f64 * 0.9 {
        "high"
    } else {
        "ok"
    }
}

/// The agenda's busy minutes on a day.
pub type Busy = Arc<dyn Fn(Date) -> i64 + Send + Sync>;

/// What the load of a day needs: the open todos, the routines with their check-ins, the capacity.
#[derive(Clone)]
pub struct Planner {
    pub today: Date,
    pub todos: Vec<Todo>,
    pub routines: Vec<Routine>,
    pub capacity: Capacity,
    /// The agenda's busy time (none until an agenda is plugged in).
    pub busy: Option<Busy>,
}

impl Planner {
    /// The load of one day: todos counted there, routines, late todos (today only), the agenda.
    pub fn day(&self, day: Date) -> Load {
        let mut load = Load { day: day.to_string(), ..Load::default() };
        let (mut items, mut routine_items) = (Vec::new(), Vec::new());
        let mut late_min = 0;
        for todo in &self.todos {
            let (at, late, counted) = load_day(todo, self.today);
            if !counted || at != day {
                continue;
            }
            items.push(todo.clone());
            if late {
                load.late_count += 1;
            }
            let minutes = est_min(&todo.est);
            if minutes == 0 {
                load.no_est += 1;
                continue;
            }
            load.todos += minutes;
            if late {
                late_min += minutes;
            }
        }
        let mut routine_min = 0.0;
        for routine in &self.routines {
            let minutes = routine_load(routine, est_min(&routine.est), self.today, day);
            routine_min += minutes;
            let cadence = parse_every(&routine.every);
            let shown = match cadence.kind {
                Kind::Sched => cadence.days.contains(dow(day)),
                Kind::Interval => minutes > 0.0,
                Kind::PerWeek => false,
            };
            if shown {
                routine_items.push(routine.clone());
            }
        }
        load.routines = (routine_min + 0.5) as i64;
        load.busy = self.busy.as_ref().map_or(0, |busy| busy(day));
        load.late = late_min;
        load.own = load.todos - late_min + load.routines;
        load.total = load.own + load.late + load.busy;
        load.cap = self.capacity.on(day);
        load.left = load.cap - load.total;
        load.level = level(load.todos + load.routines + load.busy, load.cap).to_owned();
        load.phrase = phrase(&load);
        load.figure = format!("{} / {}", fig(load.own + load.late), fig(load.cap));
        load.items = Some(items);
        load.routine_items = Some(routine_items);
        load
    }

    /// The best-scored open todo (« Prochaine tâche »), with why.
    pub fn next(&self) -> Option<(Todo, Vec<String>)> {
        let mut best: Option<(i64, &Todo, Vec<String>)> = None;
        for todo in &self.todos {
            let (points, why) = score(todo, self.today);
            if best.as_ref().is_none_or(|(top, _, _)| points > *top) {
                best = Some((points, todo, why));
            }
        }
        best.map(|(_, todo, why)| (todo.clone(), why))
    }
}

fn fig(minutes: i64) -> String {
    match minutes {
        0 => "0".to_owned(),
        1..60 => format!("{minutes}m"),
        _ => fmt_min(minutes),
    }
}

/// A load as the Jour header says it: « 1h55 prévues · 1h en retard · 1h27 d'agenda · 8h libres · reste 3h38 ».
fn phrase(load: &Load) -> String {
    let mut parts = Vec::new();
    if load.own > 0 {
        parts.push(format!("{} prévues", fmt_min(load.own)));
    } else if load.late == 0 && load.late_count == 0 && load.busy == 0 {
        parts.push("rien de prévu".to_owned());
    }
    if load.late > 0 {
        parts.push(format!("{} en retard", fmt_min(load.late)));
    } else if load.late_count > 0 {
        parts.push(format!("{} en retard", load.late_count));
    }
    if load.busy > 0 {
        parts.push(format!("{} d'agenda", fmt_min(load.busy)));
    }
    parts.push(format!("{} libres", fmt_min(load.cap)));
    if load.left >= 0 {
        parts.push(format!("reste {}", fmt_min(load.left)));
    } else {
        parts.push(format!("dépasse de {}", fmt_min(-load.left)));
    }
    let mut text = parts.join(" · ");
    match load.level.as_str() {
        "over" => text += " — au-delà du temps libre",
        "high" => text += " — presque plein",
        _ => {}
    }
    text
}

/// Ranks an open todo for « Prochaine tâche » (`@cockpit/core/tasks` score): focus, do-date, booking, due, priority,
/// goal.
pub fn score(todo: &Todo, today: Date) -> (i64, Vec<String>) {
    let mut points = 0;
    let mut why = Vec::new();
    let t = today.to_string();
    if todo.doing {
        points += 30;
        why.push("en focus".to_owned());
    }
    if todo.plan == t {
        points += 35;
        why.push("prévue aujourd'hui".to_owned());
    } else if !todo.plan.is_empty() && todo.plan < t {
        points += 25;
        why.push("prévue et pas faite".to_owned());
    }
    if todo.planned.len() >= 10 && todo.planned[..10] == t {
        points += 35;
        why.push("bloquée à l'agenda".to_owned());
    }
    if let Some((_, end)) = period(&todo.due) {
        let days = days_between(today, end);
        match days {
            ..0 => {
                points += 50 + 20.min(-days * 2);
                why.push("en retard".to_owned());
            }
            0 => {
                points += 40;
                why.push("échéance aujourd'hui".to_owned());
            }
            1..=7 => {
                points += 22 - 2 * days;
                why.push(format!("échéance dans {days} j"));
            }
            8..=31 => points += 5,
            _ => {}
        }
    }
    match todo.prio.as_str() {
        "high" => {
            points += 25;
            why.push("priorité haute".to_owned());
        }
        "low" => points -= 15,
        _ => {}
    }
    if !todo.goals.is_empty() {
        points += 10;
    } else if todo.meta {
        points += 5;
    }
    (points, why)
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    fn monday() -> Date {
        "2026-12-07".parse().unwrap()
    }

    #[test]
    fn the_load_of_a_day_counts_todos_late_routines_against_the_free_time() {
        let planner = fixture(false).planner(monday()).unwrap();
        let load = planner.day(monday());
        // todos 15m + 5m, late 30m (overdue report), routines: stretch 10m + walk 30m (2d, due today)
        assert_eq!(
            (load.todos, load.late, load.late_count, load.routines, load.cap, load.total),
            (50, 30, 1, 40, 360, 90),
            "{load:?}"
        );
        assert_eq!(load.phrase, "1h prévues · 30 min en retard · 6h libres · reste 4h30");
        assert_eq!((load.level.as_str(), load.figure.as_str()), ("ok", "1h30 / 6h"));

        let tuesday = planner.day(add_days(monday(), 1));
        assert_eq!((tuesday.cap, tuesday.routines, tuesday.level.as_str()), (30, 10, "ok"));
        let wednesday = planner.day(add_days(monday(), 2));
        assert_eq!((wednesday.routines, wednesday.cap), (40, 120));
    }

    #[test]
    fn load_levels() {
        for (total, cap, want) in
            [(90, 100, "ok"), (100, 100, "high"), (101, 100, "over"), (10, 0, "over"), (0, 0, "ok")]
        {
            assert_eq!(level(total, cap), want, "{total}/{cap}");
        }
    }

    #[test]
    fn the_next_task_is_the_best_scored_open_todo_of_active_projects() {
        let (next, why) = fixture(false).planner(monday()).unwrap().next().unwrap();
        assert_eq!(next.text, "Write the overdue report");
        assert_eq!(why, ["en retard"]);
    }
}
