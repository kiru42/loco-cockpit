//! Never-ending lists (`resources/lists`), points and rewards, goals
//! (`areas/life-goals/Annual Goals.md`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use jiff::ToSpan;
use jiff::civil::Date;
use regex::Regex;
use serde::Serialize;

use super::line::parse_line;
use super::load::est_min;
use super::routines::parse_log;
use super::todo_write::block_end;
use super::{Brain, Change, Commit, Error, Tx, first_of, frontmatter, heading, is_private};

pub const LISTS_DIR: &str = "resources/lists";
pub const POINTS_LOG: &str = "resources/lists/Points Log.md";
pub const POINTS_PER_EURO: f64 = 4.0;
const DAILY_CAP: i64 = 150;

/// One line of a never-ending list.
#[derive(Debug, Clone, Serialize)]
pub struct ListItem {
    pub n: usize,
    pub text: String,
    pub done: bool,
    pub cost: Option<i64>,
    pub karma: Option<i64>,
    pub horizon: String,
    pub price: Option<i64>,
}

/// A file of resources/lists; Rewards when its frontmatter says `rewards: true`.
#[derive(Debug, Clone, Serialize)]
pub struct List {
    pub name: String,
    pub file: String,
    pub rewards: bool,
    pub items: Vec<ListItem>,
}

static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-*] \[( |x|X)\] (.*?)(?:\s*\[done:: (\d{4}-\d{2}-\d{2})\])?$").unwrap());
static LIST_BOX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-*] \[( |x|X)\] ").unwrap());
static LIST_DONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[-*] \[(x|X)\]").unwrap());
static DONE_FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\[done:: [^\]]*\]$").unwrap());
static REWARD_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\[(cost|karma|horizon):: *([\d-]+) *\]").unwrap());
static HORIZON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-(0[1-9]|1[0-2])$").unwrap());
static REWARDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^rewards:\s*(true|yes)\s*$").unwrap());
static EURO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\d[\d\s\x{00a0}\x{202f}.,]*?)\s*(?:€|\bEUR\b)|€\s*(\d[\d\s\x{00a0}\x{202f}.,]*\d|\d)").unwrap()
});
static THOUSANDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,3}([.,]\d{3})+$").unwrap());
static LIST_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[\w-]+:: [^\]]*\]").unwrap());

/// The item text without its reward fields, and the fields: (text, cost, karma, horizon).
pub(crate) fn reward_fields(raw: &str) -> (String, Option<i64>, Option<i64>, String) {
    let (mut cost, mut karma, mut horizon) = (None, None, String::new());
    let text = REWARD_FIELD.replace_all(raw, |caps: &regex::Captures| {
        match &caps[1] {
            "horizon" if HORIZON.is_match(&caps[2]) => horizon = caps[2].to_owned(),
            "horizon" => return caps[0].to_owned(),
            kind => match caps[2].parse::<i64>() {
                Ok(n) if kind == "cost" => cost = Some(n),
                Ok(n) => karma = Some(n),
                Err(_) => return caps[0].to_owned(),
            },
        }
        String::new()
    });
    (text.trim().to_owned(), cost, karma, horizon)
}

/// The first amount in euros of a text (« (492€) » → 492).
pub fn euros(text: &str) -> Option<f64> {
    let caps = EURO.captures(text)?;
    let raw = caps.get(1).or_else(|| caps.get(2))?.as_str();
    let mut amount: String = raw.chars().filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}')).collect();
    if THOUSANDS.is_match(&amount) {
        amount.retain(|c| c != '.' && c != ',');
    } else {
        amount = amount.replacen(',', ".", 1);
    }
    amount.parse().ok()
}

/// The price of a reward item in points: 0 for a Karma tier, its [cost::], else 4 points per euro of its text.
fn price(item: &ListItem) -> Option<i64> {
    if item.karma.is_some() {
        return Some(0);
    }
    item.cost.or_else(|| euros(&item.text).map(|amount| (amount * POINTS_PER_EURO).round() as i64))
}

pub(crate) fn parse_list(file: &str, source: &str) -> List {
    let (meta, body) = frontmatter(source);
    let base = file.rsplit('/').next().unwrap_or(file);
    let mut list = List {
        name: first_of([heading(&body), base.trim_end_matches(".md").to_owned()]),
        file: file.to_owned(),
        rewards: REWARDS.is_match(&format!("rewards: {}", meta.get("rewards").cloned().unwrap_or_default())),
        items: Vec::new(),
    };
    for line in source.split('\n') {
        let Some(caps) = LIST_ITEM.captures(line) else { continue };
        let (text, cost, karma, horizon) = reward_fields(&caps[2]);
        let mut item = ListItem { n: list.items.len(), text, done: &caps[1] != " ", cost, karma, horizon, price: None };
        item.price = price(&item);
        list.items.push(item);
    }
    list
}

/// One change to a list: add an item, tick or untick one, move one to another place.
#[derive(Debug, Clone, Default)]
pub struct ListOp {
    /// add, toggle, move
    pub action: String,
    pub text: String,
    pub n: usize,
    pub to: usize,
    /// The item's text as the page saw it (refused when it changed).
    pub item: String,
}

fn check_list_file(file: &str) -> Result<(), Error> {
    let in_lists = file.rsplit_once('/').is_some_and(|(dir, _)| dir == LISTS_DIR);
    if !in_lists || !file.ends_with(".md") || file == POINTS_LOG {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl Brain {
    /// Every list (the Points Log aside), sorted by name.
    pub fn lists(&self) -> Result<Vec<List>, Error> {
        let entries = match fs::read_dir(self.root.join(LISTS_DIR)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let file = format!("{LISTS_DIR}/{name}");
            if entry.file_type()?.is_dir() || !name.ends_with(".md") || file == POINTS_LOG {
                continue;
            }
            if let Ok(source) = fs::read_to_string(entry.path()) {
                out.push(parse_list(&file, &source));
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Applies one list operation (`modules/lists` listOp) and commits it: `done: lists: cockpit list "…"`.
    pub fn change_list(&self, file: &str, op: &ListOp, today: Date) -> Result<Commit, Error> {
        check_list_file(file)?;
        self.apply(|tx| change_list(tx, file, op, today))
    }
}

/// One list operation inside a write (also used by « Échanger »).
pub(crate) fn change_list(tx: &mut Tx, file: &str, op: &ListOp, today: Date) -> Result<Change, Error> {
    check_list_file(file)?;
    if !tx.exists(file) {
        return Err(Error::NotFound);
    }
    let mut lines: Vec<String> = tx.read(file)?.split('\n').map(str::to_owned).collect();
    let boxes = |lines: &[String]| -> Vec<usize> {
        lines.iter().enumerate().filter(|(_, line)| LIST_BOX.is_match(line)).map(|(i, _)| i).collect()
    };
    let index = boxes(&lines);
    let at = |lines: &[String], n: usize| -> Result<usize, Error> {
        let &line = index.get(n).ok_or(Error::Stale)?;
        let caps = LIST_ITEM.captures(&lines[line]).ok_or(Error::BadInput)?;
        if reward_fields(&caps[2]).0 != op.item {
            return Err(Error::Stale);
        }
        Ok(line)
    };
    let label = match op.action.as_str() {
        "add" => {
            let text = LIST_TEXT
                .replace_all(&op.text, " ")
                .replace(['[', ']'], "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if text.is_empty() || text.chars().count() > 200 {
                return Err(Error::BadInput);
            }
            let position = match index.last() {
                Some(&last) => block_end(&lines, last),
                None if lines.last().is_some_and(String::is_empty) => lines.len() - 1,
                None => lines.len(),
            };
            lines.insert(position, format!("- [ ] {text}"));
            format!("add {text}")
        }
        "toggle" => {
            let j = at(&lines, op.n)?;
            let done = !LIST_DONE.is_match(&lines[j]);
            let bullet = lines[j][..1].to_owned();
            let text = DONE_FIELD.replace(&LIST_BOX.replace(&lines[j], ""), "").trim_end_matches(' ').to_owned();
            if done {
                lines[j] = format!("{bullet} [x] {text} [done:: {today}]");
                format!("tick {}", op.item)
            } else {
                lines[j] = format!("{bullet} [ ] {text}");
                format!("untick {}", op.item)
            }
        }
        "move" => {
            at(&lines, op.n)?;
            if op.to >= index.len() || op.to == op.n {
                return Err(Error::BadInput);
            }
            let start = index[op.n];
            let end = block_end(&lines, start);
            let block: Vec<String> = lines.drain(start..end).collect();
            let rest = boxes(&lines);
            let position = if op.n < op.to { block_end(&lines, rest[op.to - 1]) } else { rest[op.to] };
            lines.splice(position..position, block);
            format!("move {} to {}", op.item, op.to + 1)
        }
        _ => return Err(Error::BadInput),
    };
    tx.write(file, &lines.join("\n"))?;
    Ok(Change::new(file, "lists", "list", &label))
}

const POINTS_LOG_HEADER: &str = "# Points Log\n\nPoints spent on the items of reward lists (`rewards: true`) from the cockpit's « Récompenses » view, one line per redemption, newest last: `- YYYY-MM-DD · -N · <list> · <item>`. Points are earned from the brain itself (done todos, routine check-ins, focus blocks) and never written here; a hand-written `+N` line is a bonus.\n\n";

/// What « Échanger » did.
#[derive(Debug, Clone, Default)]
pub struct Redemption {
    pub commit: Commit,
    pub text: String,
    pub price: i64,
}

impl Brain {
    /// Buys item `n` of a reward list with points: the item ticked and a `-N` Points Log line, one commit
    /// (one « Annuler » gives both back). Refused when the balance is lower than its price, for a Karma tier, an item
    /// already ticked or without a price.
    pub fn redeem(&self, file: &str, n: usize, item: &str, today: Date) -> Result<Redemption, Error> {
        check_list_file(file)?;
        let mut redemption = Redemption::default();
        redemption.commit = self.apply(|tx| {
            let list = parse_list(file, &tx.read(file)?);
            if !list.rewards {
                return Err(Error::BadInput);
            }
            let reward = list.items.get(n).filter(|reward| reward.text == item).ok_or(Error::Stale)?;
            let price = match (reward.karma, reward.done, reward.price) {
                (None, false, Some(price)) if price > 0 => price,
                _ => return Err(Error::BadInput),
            };
            if self.wallet(today)?.balance < price {
                return Err(Error::NotEnoughPoints);
            }
            let op = ListOp { action: "toggle".into(), n, item: item.to_owned(), ..ListOp::default() };
            let mut change = change_list(tx, file, &op, today)?;
            let mut log = if tx.exists(POINTS_LOG) { tx.read(POINTS_LOG)? } else { POINTS_LOG_HEADER.to_owned() };
            if !log.is_empty() && !log.ends_with('\n') {
                log.push('\n');
            }
            log += &format!("- {today} · -{price} · {} · {}\n", list.name, reward.text);
            tx.write(POINTS_LOG, &log)?;
            redemption.text = reward.text.clone();
            redemption.price = price;
            change.files.push(POINTS_LOG.to_owned());
            change.action = "redeem".into();
            change.summary = format!("{} (-{price} pts)", reward.text);
            Ok(change)
        })?;
        Ok(redemption)
    }
}

// ---------- points and rewards ----------

/// 10, +5 per full 30 min of estimate (max +20), +5 with a goal and not meta.
pub fn todo_points(est: &str, goals: &[String], meta: bool) -> i64 {
    let mut points = 10 + 20.min(est_min(est) / 30 * 5);
    if !goals.is_empty() && !meta {
        points += 5;
    }
    points
}

/// Points earned one day by one thing done.
#[derive(Debug, Clone, Serialize)]
pub struct Earning {
    pub date: String,
    pub kind: String,
    pub text: String,
    pub pts: i64,
    #[serde(skip)]
    pub private: bool,
}

/// A line of the Points Log: a redemption (-N) or a bonus (+N).
#[derive(Debug, Clone, Serialize)]
pub struct PointsEntry {
    pub date: String,
    pub pts: i64,
    pub list: String,
    pub item: String,
}

static POINTS_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^- (\d{4}-\d{2}-\d{2}) · ([+-]?\d+) · (.+?) · (.+)$").unwrap());
static FOCUS_ROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\|\s*(\d{4}-\d{2}-\d{2})\s*\|[^|]*\|[^|]*\|([^|]*)\|").unwrap());

impl Brain {
    /// Every point the brain earned: done todos (Roadmaps, Done.md, archives), routine check-ins (skips earn nothing),
    /// focus sessions. Read over the whole brain, private parts included (points are a total; the private texts never
    /// leave unless shown).
    pub fn earnings(&self) -> Result<(Vec<Earning>, Vec<PointsEntry>), Error> {
        let mut out = Vec::new();
        let add_todos = |out: &mut Vec<Earning>, file: &str| {
            let Ok(source) = fs::read_to_string(self.root.join(file)) else {
                return;
            };
            for raw in source.split('\n') {
                let Some(line) = parse_line(raw) else { continue };
                if !line.indent.is_empty() || !line.every.is_empty() || !line.done || line.done_on.is_empty() {
                    continue;
                }
                out.push(Earning {
                    date: line.done_on.clone(),
                    kind: "todo".into(),
                    pts: todo_points(&line.est, &line.goals, line.meta),
                    text: line.text,
                    private: is_private(file),
                });
            }
        };
        let mut seen = HashSet::new();
        let mut folders = Vec::new();
        for root in ["projects", "areas"] {
            collect_folders(&self.root, &self.root.join(root), &mut folders);
        }
        for rel in folders {
            add_todos(&mut out, &format!("{rel}/Roadmap.md"));
            add_todos(&mut out, &format!("{rel}/Done.md"));
            if let Ok(log) = fs::read_to_string(self.root.join(&rel).join("Routine Log.md")) {
                for entry in parse_log(&log) {
                    if entry.skip || !seen.insert(format!("{}\0{}", entry.date, entry.key)) {
                        continue;
                    }
                    out.push(Earning {
                        date: entry.date,
                        kind: "checkin".into(),
                        text: entry.key,
                        pts: 5,
                        private: is_private(&rel),
                    });
                }
            }
        }
        let mut archived = Vec::new();
        collect_archived(&self.root, &self.root.join("archives"), &mut archived);
        for file in archived {
            add_todos(&mut out, &file);
        }
        if let Ok(focus) = fs::read_to_string(self.root.join("areas/work-life-balance/Focus Log.md")) {
            for line in focus.split('\n') {
                if let Some(caps) = FOCUS_ROW.captures(line) {
                    out.push(Earning {
                        date: caps[1].to_owned(),
                        kind: "focus".into(),
                        text: caps[2].trim().to_owned(),
                        pts: 2,
                        private: false,
                    });
                }
            }
        }
        out.sort_by(|a, b| b.date.cmp(&a.date));

        let mut log = Vec::new();
        if let Ok(source) = fs::read_to_string(self.root.join(POINTS_LOG)) {
            for line in source.split('\n') {
                if let Some(caps) = POINTS_LINE.captures(line.trim()) {
                    log.push(PointsEntry {
                        date: caps[1].to_owned(),
                        pts: caps[2].parse().unwrap_or(0),
                        list: caps[3].trim().to_owned(),
                        item: caps[4].trim().to_owned(),
                    });
                }
            }
        }
        Ok((out, log))
    }

    /// The balance and Karma on `today`.
    pub fn wallet(&self, today: Date) -> Result<Wallet, Error> {
        let (list, log) = self.earnings()?;
        let day = |n: i64| today.checked_sub(n.days()).unwrap_or(today);
        let karma = earned(&list, today);
        let from = day(6).to_string();
        let t = today.to_string();
        Ok(Wallet {
            balance: karma + log.iter().map(|entry| entry.pts).sum::<i64>(),
            karma,
            today: karma - earned(&list, day(1)),
            last30: earned(&list, day(1)) - earned(&list, day(31)),
            recent: list
                .into_iter()
                .filter(|e| e.date >= from && e.date <= t && (self.show_private || !e.private))
                .collect(),
        })
    }
}

/// Areas and projects (a folder with an About.md), private ones included, dot folders and `files/` left out.
fn collect_folders(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut dirs: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    if dir.join("About.md").is_file() {
        out.push(dir.strip_prefix(root).unwrap_or(dir).to_string_lossy().into_owned());
    }
    for sub in dirs {
        let name = sub.file_name().unwrap_or_default().to_string_lossy();
        if !name.starts_with('.') && name != "files" {
            collect_folders(root, &sub, out);
        }
    }
}

fn collect_archived(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            collect_archived(root, &path, out);
        } else if matches!(entry.file_name().to_str(), Some("Roadmap.md" | "Done.md" | "Backlog.md")) {
            out.push(path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned());
        }
    }
}

/// Everything earned up to the end of `day` (each day capped at 150): Karma, which never decreases.
pub fn earned(list: &[Earning], day: Date) -> i64 {
    let day = day.to_string();
    let mut per: HashMap<&str, i64> = HashMap::new();
    for earning in list.iter().filter(|e| e.date <= day) {
        *per.entry(earning.date.as_str()).or_default() += earning.pts;
    }
    per.values().map(|points| DAILY_CAP.min(*points)).sum()
}

/// The « Récompenses » header: the balance (earned minus spent), Karma, the last 30 days' pace.
#[derive(Debug, Clone, Serialize)]
pub struct Wallet {
    pub balance: i64,
    pub karma: i64,
    pub today: i64,
    pub last30: i64,
    pub recent: Vec<Earning>,
}

// ---------- goals ----------

pub const GOALS_FILE: &str = "areas/life-goals/Annual Goals.md";

/// A row of Annual Goals.md, with what the brain says of it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Goal {
    pub id: String,
    pub pillar: String,
    pub title: String,
    pub measure: String,
    pub deadline: String,
    pub proposed: bool,
    pub paused: bool,
    pub done: usize,
    pub open: usize,
    /// Progress of a count measure (« 2/5 → »), and where it stands on its plan.
    pub current: i64,
    pub target: i64,
    pub pct: i64,
    pub state: String,
    pub label: String,
}

static GOAL_HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^## (.+)$").unwrap());
static GOAL_ROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\|\s*([A-Z]{1,4}-\d+)\s*\|([^|]*)\|([^|]*)\|([^|]*)\|").unwrap());
static COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\s*/\s*(\d+)\s*→").unwrap());
static DEADLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}(?:-\d{2})?)").unwrap());
static PAUSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)paused|⏸").unwrap());
static PROPOSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*\(proposed.*?\)\s*").unwrap());
static PILLAR_CUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" — | - ").unwrap());

impl Brain {
    /// The goals by pillar, with their tagged todos and, for a count measure, their pace (`goalDrift`).
    pub fn goals(&self, today: Date) -> Result<Vec<Goal>, Error> {
        let source = match fs::read_to_string(self.root.join(GOALS_FILE)) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let (mut done, mut open): (HashMap<String, usize>, HashMap<String, usize>) = Default::default();
        let _ = self.walk_folders(&mut |rel| {
            let Ok(text) = fs::read_to_string(self.root.join(rel).join("Roadmap.md")) else {
                return Ok(());
            };
            for line in text.split('\n').filter_map(parse_line) {
                if !line.indent.is_empty() || !line.every.is_empty() {
                    continue;
                }
                for goal in line.goals {
                    *if line.done { &mut done } else { &mut open }.entry(goal).or_default() += 1;
                }
            }
            Ok(())
        });
        let clean = |text: &str| text.replace("**", "").replace('`', "").trim().to_owned();
        let mut out = Vec::new();
        let (mut pillar, mut proposed) = (String::new(), false);
        for raw in source.split('\n') {
            if let Some(caps) = GOAL_HEAD.captures(raw) {
                let without = PROPOSED.replace_all(&caps[1], "");
                pillar = PILLAR_CUT.split(&without).next().unwrap_or_default().trim().to_owned();
                proposed = caps[1].to_lowercase().contains("proposed");
                continue;
            }
            let Some(caps) = GOAL_ROW.captures(raw) else { continue };
            let mut goal = Goal {
                id: caps[1].to_owned(),
                pillar: pillar.clone(),
                title: clean(&caps[2]),
                measure: clean(&caps[3]),
                deadline: clean(&caps[4]),
                proposed,
                ..Goal::default()
            };
            goal.paused = PAUSED.is_match(&format!("{} {}", goal.title, goal.deadline));
            goal.done = done.get(&goal.id).copied().unwrap_or(0);
            goal.open = open.get(&goal.id).copied().unwrap_or(0);
            if let Some(count) = COUNT.captures(&goal.measure) {
                goal.current = count[1].parse().unwrap_or(0);
                goal.target = count[2].parse().unwrap_or(0);
                if goal.target > 0 {
                    goal.pct = 100.min(goal.current * 100 / goal.target);
                }
                (goal.state, goal.label) = count_drift(&goal, today);
            }
            out.push(goal);
        }
        Ok(out)
    }
}

/// Where a count goal stands against a straight line from the window start (2026-11-08) to its deadline (±10 %).
fn count_drift(goal: &Goal, today: Date) -> (String, String) {
    let none = (String::new(), String::new());
    if goal.paused || goal.target == 0 {
        return none;
    }
    let Some(caps) = DEADLINE.captures(&goal.deadline) else {
        return none;
    };
    let mut deadline = caps[1].to_owned();
    if deadline.len() == 7 {
        deadline += "-28";
    }
    let start: Date = "2026-11-08".parse().expect("a valid date");
    let Ok(end) = deadline.parse::<Date>() else { return none };
    if end <= start {
        return none;
    }
    let span = f64::from((end - start).get_days());
    let expected_share = (f64::from((today - start).get_days()) / span).clamp(0.0, 1.0);
    let actual = goal.current as f64 / goal.target as f64;
    let expected = (expected_share * goal.target as f64).round() as i64;
    if actual < expected_share - 0.1 {
        ("behind".into(), format!("En retard sur le plan ({expected} attendus)"))
    } else if actual > expected_share + 0.1 {
        ("ahead".into(), "En avance sur le plan".into())
    } else {
        ("ok".into(), "Dans le plan".into())
    }
}

#[cfg(test)]
mod tests {
    use super::super::repo::tests::Copy;
    use super::super::tests::fixture;
    use super::*;

    fn monday() -> Date {
        "2026-12-07".parse().unwrap()
    }

    #[test]
    fn the_wallet_counts_earnings_capped_per_day_minus_spending() {
        let wallet = fixture(false).wallet(monday()).unwrap();
        // 10 (done todo) + 5 (check-in) + 10 (private done todo, counted but never shown) - 40 spent
        assert_eq!((wallet.karma, wallet.balance), (25, -15), "{wallet:?}");
        assert!(wallet.recent.iter().all(|e| !e.text.contains("Private")));
        assert_eq!(todo_points("1h30", &["F-1".into()], false), 30);
        assert_eq!(todo_points("3h", &[], false), 30);
    }

    #[test]
    fn reward_lists_price_their_items() {
        let lists = fixture(false).lists().unwrap();
        assert_eq!(lists.len(), 2);
        let jeux = &lists[0];
        assert!(jeux.name == "Loisirs" && jeux.rewards, "{jeux:?}");
        assert_eq!((jeux.items[0].karma, jeux.items[0].text.as_str()), (Some(100), "Switch 2 (492€)"));
        assert_eq!((jeux.items[1].price, jeux.items[2].price), (Some(232), Some(40)));
        assert!(jeux.items[2].done);
        assert_eq!(euros("Billet (1 234,50 €)"), Some(1234.5));
    }

    #[test]
    fn list_items_are_added_ticked_and_moved_in_the_brain() {
        let copy = Copy::new();
        let brain = copy.brain();
        let file = "resources/lists/Shopping.md";
        let op = |action: &str, text: &str, n: usize, to: usize, item: &str| ListOp {
            action: action.into(),
            text: text.into(),
            n,
            to,
            item: item.into(),
        };

        brain.change_list(file, &op("add", "Tea [x]", 0, 0, ""), monday()).unwrap();
        brain.change_list(file, &op("toggle", "", 0, 0, "Milk"), monday()).unwrap();
        let commit = brain.change_list(file, &op("move", "", 3, 0, "Tea x"), monday()).unwrap();
        assert_eq!(
            copy.read(file),
            "# Shopping\n\n- [ ] Tea x\n- [x] Milk [done:: 2026-12-07]\n- [ ] Bread\n- [ ] Eggs\n"
        );
        assert_eq!(commit.subject, r#"done: lists: cockpit list "move Tea x to 1""#);
        let stale = brain.change_list(file, &op("toggle", "", 1, 0, "Bread"), monday());
        assert!(matches!(stale, Err(Error::Stale)), "{stale:?}");
        let log = brain.change_list(POINTS_LOG, &op("add", "x", 0, 0, ""), monday());
        assert!(matches!(log, Err(Error::Invalid)), "{log:?}");
    }

    #[test]
    fn goals_show_their_progress_and_drift() {
        let goals = fixture(false).goals(monday()).unwrap();
        assert_eq!(goals.len(), 3);
        let w1 = &goals[0];
        assert_eq!(
            (w1.pillar.as_str(), w1.title.as_str(), w1.current, w1.target, w1.open, w1.state.as_str()),
            ("Work", "Ship the releases", 1, 4, 1, "ahead")
        );
        assert!(goals[1].paused && goals[1].state.is_empty());
        assert!(goals[2].pillar == "Health" && goals[2].proposed);
    }
}
