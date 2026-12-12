//! The Brain view's library: every visible note, for the tree, the search, the home (« Par où commencer », health)
//! and the map.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use super::notes::{clean_path, percent_decode};
use super::{Brain, Error, first_of, frontmatter, heading, is_private};

/// Layout of the brain the Brain view reads (`@cockpit/core/layout`).
pub const READING_LIST: &str = "resources/reference/Reading List.md";
pub const BOOKS_DIR: &str = "resources/reference/Books";
pub const SOURCES_DIR: &str = "resources/sources";
pub const SOURCES_INDEX: &str = "resources/sources/INDEX.md";

/// One visible note of the brain.
#[derive(Debug, Clone, Default)]
pub struct LibNote {
    pub path: String,
    pub title: String,
    pub scope: String,
    pub distill: String,
    pub links: Vec<String>,
    pub broken: Vec<String>,
    pub text: String,
    /// title + text, lowered and without accents, for the search.
    folded_title: String,
    folded_text: String,
}

/// Every visible Markdown note (no `.git`, no `files/`, no dot folder, private parts hidden unless shown).
#[derive(Debug, Default)]
pub struct Library {
    pub notes: Vec<LibNote>,
    by_path: HashMap<String, usize>,
}

static MD_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]\(([^)\s]+)\)").unwrap());
static WIKI_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\]|#]+)(?:[#|][^\]]*)?\]\]").unwrap());
static TABLE_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\|\s*\[([^\]]+)\]\(([^)]+)\)").unwrap());

type Cached = (String, Instant, Arc<Library>);
static CACHE: LazyLock<Mutex<HashMap<(PathBuf, bool), Cached>>> = LazyLock::new(Default::default);

impl Brain {
    /// Every visible note; kept while the brain's history does not move, for 2 minutes at most.
    pub fn library(&self) -> Result<Arc<Library>, Error> {
        let stamp = self.history_stamp();
        let key = (self.root.clone(), self.show_private);
        if let Some((seen, at, library)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key)
            && *seen == stamp
            && at.elapsed() < Duration::from_secs(120)
        {
            return Ok(library.clone());
        }
        let library = Arc::new(self.read_library()?);
        CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (stamp, Instant::now(), library.clone()));
        Ok(library)
    }

    /// Moves with every commit, pull or revert: the reflog of HEAD.
    fn history_stamp(&self) -> String {
        fs::metadata(self.root.join(".git/logs/HEAD"))
            .map(|meta| format!("{:?}/{}", meta.modified().ok(), meta.len()))
            .unwrap_or_default()
    }

    fn read_library(&self) -> Result<Library, Error> {
        let mut library = Library::default();
        self.walk_notes(&self.root, &mut library)?;
        let books = library.books();
        let by_name: HashMap<String, String> =
            library.notes.iter().map(|note| (stem(&note.path).to_lowercase(), note.path.clone())).collect();
        let known: HashSet<String> = library.by_path.keys().cloned().collect();
        for note in &mut library.notes {
            note.scope = scope_of(&note.path, &books).to_owned();
            note.folded_title = fold(&note.title);
            note.folded_text = fold(&note.text);
            let mut links = Vec::new();
            for link in std::mem::take(&mut note.links) {
                if let Some(name) = link.strip_prefix("wiki:") {
                    if let Some(to) = by_name.get(&name.to_lowercase()) {
                        links.push(to.clone());
                    }
                } else if known.contains(&link) {
                    links.push(link);
                } else if !format!("/{link}").contains("/files/")
                    && !(is_private(&link) && !self.show_private)
                    && !self.root.join(&link).exists()
                {
                    note.broken.push(link);
                }
            }
            note.links = links;
        }
        Ok(library)
    }

    fn walk_notes(&self, dir: &Path, library: &mut Library) -> Result<(), Error> {
        let mut entries: Vec<_> = match fs::read_dir(dir) {
            Ok(entries) => entries.collect::<Result<_, _>>()?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let kind = entry.file_type()?;
            let rel = self.rel(&entry.path());
            if kind.is_dir() {
                if !self.is_hidden(&rel) {
                    self.walk_notes(&entry.path(), library)?;
                }
                continue;
            }
            if !rel.ends_with(".md") || kind.is_symlink() || (!self.show_private && is_private(&rel)) {
                continue;
            }
            let Ok(source) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let (meta, body) = frontmatter(&source);
            let field = |key: &str| meta.get(key).cloned().unwrap_or_default();
            library.by_path.insert(rel.clone(), library.notes.len());
            library.notes.push(LibNote {
                title: first_of([field("title_fr"), heading(&body), stem(&rel).to_owned()]),
                distill: field("distill"),
                links: raw_links(&rel, &body),
                path: rel,
                text: body,
                ..LibNote::default()
            });
        }
        Ok(())
    }
}

fn stem(path: &str) -> &str {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.strip_suffix(".md").unwrap_or(base)
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// A note's links to other notes: relative Markdown links resolved from its folder, and `wiki:Name`.
fn raw_links(from: &str, body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for caps in MD_LINK.captures_iter(body) {
        let target = &caps[1];
        if target.contains("://") || target.starts_with('#') || target.starts_with("mailto:") {
            continue;
        }
        let target = target.split('#').next().unwrap_or_default();
        let target = percent_decode(target).unwrap_or_else(|| target.to_owned());
        if !target.ends_with(".md") {
            continue;
        }
        let path = match target.strip_prefix('/') {
            Some(absolute) => clean_path(absolute),
            None => clean_path(&format!("{}/{target}", dir_of(from))),
        };
        if !path.starts_with("../") && path != ".." {
            out.push(path);
        }
    }
    for caps in WIKI_LINK.captures_iter(body) {
        let name = caps[1].trim();
        out.push(format!("wiki:{}", name.strip_suffix(".md").unwrap_or(name)));
    }
    out
}

fn scope_of(path: &str, books: &HashSet<String>) -> &'static str {
    if books.contains(path) || path.starts_with(&format!("{BOOKS_DIR}/")) {
        "books"
    } else if path.starts_with(&format!("{SOURCES_DIR}/")) {
        "sources"
    } else if path.starts_with("projects/") {
        "projects"
    } else if path.starts_with("areas/") {
        "areas"
    } else {
        ""
    }
}

/// Lowers a text and drops its accents, for a search that finds « été » with « ete ».
pub fn fold(text: &str) -> String {
    text.to_lowercase().nfd().filter(|c| !is_combining_mark(*c)).nfc().collect()
}

// ---------- tree ----------

#[derive(Debug, Clone, Serialize)]
pub struct NoteRef {
    pub path: String,
    pub title: String,
}

/// A folder of the tree: its notes and sub-folders.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TreeFolder {
    pub name: String,
    pub path: String,
    pub label: String,
    pub hint: String,
    pub notes: Vec<NoteRef>,
    pub folders: Vec<TreeFolder>,
    pub count: usize,
}

/// The top folders as people read them.
fn top_name(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "projects" => ("Projets", "ce qui a une fin et une date"),
        "areas" => ("Domaines", "ce que tu entretiens toujours"),
        "resources" => ("Ressources", "livres, sources, idées, journal, listes"),
        "archives" => ("Archives", "projets finis ou abandonnés"),
        _ => return None,
    })
}

fn para_order(name: &str) -> Option<usize> {
    ["projects", "areas", "resources", "archives"].iter().position(|top| *top == name)
}

fn sort_tree(folder: &mut TreeFolder, top: bool) -> usize {
    folder.notes.sort_by_key(|note| note.title.to_lowercase());
    folder.folders.sort_by(|a, b| {
        if top {
            match (para_order(&a.name), para_order(&b.name)) {
                (Some(x), Some(y)) => return x.cmp(&y),
                (Some(_), None) => return std::cmp::Ordering::Less,
                (None, Some(_)) => return std::cmp::Ordering::Greater,
                _ => {}
            }
        }
        a.label.to_lowercase().cmp(&b.label.to_lowercase())
    });
    folder.count = folder.notes.len();
    for child in &mut folder.folders {
        folder.count += sort_tree(child, false);
    }
    folder.count
}

impl Library {
    /// The brain's folders and notes, top folders in PARA order, then the notes at the root.
    pub fn tree(&self) -> TreeFolder {
        let mut root = TreeFolder { label: "Brain".into(), ..TreeFolder::default() };
        for note in &self.notes {
            let parts: Vec<&str> = note.path.split('/').collect();
            let mut folder = &mut root;
            for (i, dir) in parts[..parts.len() - 1].iter().enumerate() {
                let index = match folder.folders.iter().position(|child| child.name == *dir) {
                    Some(index) => index,
                    None => {
                        let (label, hint) = (i == 0)
                            .then(|| top_name(dir))
                            .flatten()
                            .map_or((dir.to_string(), String::new()), |(l, h)| (l.to_owned(), h.to_owned()));
                        folder.folders.push(TreeFolder {
                            name: dir.to_string(),
                            path: parts[..=i].join("/"),
                            label,
                            hint,
                            ..TreeFolder::default()
                        });
                        folder.folders.len() - 1
                    }
                };
                folder = &mut folder.folders[index];
            }
            folder.notes.push(NoteRef { path: note.path.clone(), title: note.title.clone() });
        }
        sort_tree(&mut root, true);
        root
    }
}

// ---------- search ----------

/// A note found by the search, with the passage that matched.
#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub path: String,
    pub title: String,
    pub scope: String,
    pub snippet: String,
}

/// The search filters: Tout, Livres, Sources, Projets, Domaines.
pub const SCOPES: [&str; 5] = ["all", "books", "sources", "projects", "areas"];

impl Library {
    /// The notes whose title or text holds every word of `query`, titles first; `scope` narrows to one filter.
    pub fn search(&self, query: &str, scope: &str, limit: usize) -> Vec<Hit> {
        let folded = fold(query);
        let words: Vec<&str> = folded.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut all: Vec<(usize, Hit)> = Vec::new();
        for note in &self.notes {
            if !scope.is_empty() && scope != "all" && note.scope != scope {
                continue;
            }
            let mut score = 0;
            let found = words.iter().all(|word| {
                if note.folded_title.contains(word) {
                    score += 10;
                    true
                } else if note.folded_text.contains(word) {
                    score += 1;
                    true
                } else {
                    false
                }
            });
            if found {
                let hit = Hit {
                    path: note.path.clone(),
                    title: note.title.clone(),
                    scope: note.scope.clone(),
                    snippet: snippet(&note.text, words[0]),
                };
                all.push((score, hit));
            }
        }
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
        all.into_iter().take(limit).map(|(_, hit)| hit).collect()
    }

    /// How many notes each search filter holds.
    pub fn counts(&self) -> HashMap<String, usize> {
        let mut out = HashMap::from([("all".to_owned(), self.notes.len())]);
        for note in self.notes.iter().filter(|note| !note.scope.is_empty()) {
            *out.entry(note.scope.clone()).or_default() += 1;
        }
        out
    }
}

fn snippet(text: &str, word: &str) -> String {
    for line in text.split('\n') {
        if fold(line).contains(word) {
            let line = MD_LINK.replace_all(line, |caps: &regex::Captures| {
                let all = &caps[0];
                all[1..all.find("](").unwrap_or(1)].to_owned()
            });
            let line = line.trim_start_matches(['#', '-', '>', '*', ' ']).trim_matches(['|', ' ']).trim().to_owned();
            if line.chars().count() > 180 {
                return line.chars().take(177).collect::<String>() + "…";
            }
            return line;
        }
    }
    String::new()
}

// ---------- home ----------

/// « Par où commencer »: books read and the last sources filed.
#[derive(Debug, Clone, Serialize)]
pub struct Start {
    pub read: Vec<NoteRef>,
    pub sources: Vec<NoteRef>,
}

/// « Santé du brain »: links to notes that do not exist, and reference pages never distilled.
#[derive(Debug, Clone, Serialize)]
pub struct Health {
    pub broken: Vec<BrokenLink>,
    pub undistilled: Vec<NoteRef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrokenLink {
    pub from: String,
    pub title: String,
    pub to: String,
}

impl Library {
    /// Every page the Reading List links to.
    fn books(&self) -> HashSet<String> {
        self.by_path
            .get(READING_LIST)
            .map(|i| raw_links(READING_LIST, &self.notes[*i].text).into_iter().collect())
            .unwrap_or_default()
    }

    pub fn note(&self, path: &str) -> Option<&LibNote> {
        self.by_path.get(path).map(|i| &self.notes[*i])
    }

    /// The Reading List's « ## Read » rows and the last rows of the sources index.
    pub fn start(&self) -> Start {
        let mut start = Start { read: Vec::new(), sources: Vec::new() };
        if let Some(list) = self.note(READING_LIST) {
            let mut section = "";
            for line in list.text.split('\n') {
                if let Some(title) = line.strip_prefix("## ") {
                    section = title.trim();
                } else if section == "Read"
                    && let Some(row) = self.row_link(READING_LIST, line)
                {
                    start.read.push(row);
                }
            }
        }
        if let Some(index) = self.note(SOURCES_INDEX) {
            let rows: Vec<NoteRef> = index
                .text
                .split('\n')
                .filter_map(|line| {
                    let cells: Vec<&str> = line.split('|').collect();
                    (cells.len() >= 3).then(|| self.row_link(SOURCES_INDEX, &format!("|{}", cells[2]))).flatten()
                })
                .collect();
            start.sources = rows.into_iter().rev().take(5).collect();
        }
        start
    }

    fn row_link(&self, from: &str, line: &str) -> Option<NoteRef> {
        let caps = TABLE_LINK.captures(line)?;
        let link = raw_links(from, &format!("[{}]({})", &caps[1], &caps[2])).into_iter().next()?;
        self.by_path.contains_key(&link).then(|| NoteRef { path: link, title: caps[1].to_owned() })
    }

    /// The broken links (private `files/` left out) and the `resources/reference` pages at distill 0 or none.
    pub fn health(&self) -> Health {
        let mut health = Health { broken: Vec::new(), undistilled: Vec::new() };
        for note in &self.notes {
            for to in &note.broken {
                health.broken.push(BrokenLink { from: note.path.clone(), title: note.title.clone(), to: to.clone() });
            }
            if note.path.starts_with("resources/reference/") && (note.distill.is_empty() || note.distill == "0") {
                health.undistilled.push(NoteRef { path: note.path.clone(), title: note.title.clone() });
            }
        }
        health
    }
}

// ---------- map ----------

/// A note on the brain map.
#[derive(Debug, Clone, Serialize)]
pub struct MapNode {
    pub path: String,
    pub title: String,
    pub kind: String,
    pub private: bool,
    pub links: usize,
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// The notes and their links, laid out once (deterministic: same brain, same map).
#[derive(Debug, Clone, Serialize)]
pub struct BrainMap {
    pub width: f64,
    pub height: f64,
    pub nodes: Vec<MapNode>,
    pub edges: Vec<[usize; 2]>,
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

impl Library {
    /// Lays the notes out with a force layout (Fruchterman–Reingold, fixed start on a spiral, no randomness). With
    /// `hide_private` the private notes stay off the map even when shown elsewhere.
    pub fn map(&self, hide_private: bool) -> BrainMap {
        const W: f64 = 1600.0;
        const H: f64 = 1100.0;
        let mut notes: Vec<&LibNote> =
            self.notes.iter().filter(|note| !(hide_private && is_private(&note.path))).collect();
        notes.sort_by(|a, b| a.path.cmp(&b.path));
        let index: HashMap<&str, usize> = notes.iter().enumerate().map(|(i, note)| (note.path.as_str(), i)).collect();
        let n = notes.len();
        let mut seen = HashSet::new();
        let mut edges: Vec<[usize; 2]> = Vec::new();
        let mut deg = vec![0usize; n];
        for (i, note) in notes.iter().enumerate() {
            for to in &note.links {
                let Some(&j) = index.get(to.as_str()) else { continue };
                if j != i && seen.insert((i.min(j), i.max(j))) {
                    edges.push([i, j]);
                    deg[i] += 1;
                    deg[j] += 1;
                }
            }
        }
        let (mut x, mut y) = (vec![0.0; n], vec![0.0; n]);
        for i in 0..n {
            let angle = i as f64 * 2.399963; // golden angle
            let radius = 18.0 * ((i + 1) as f64).sqrt();
            x[i] = W / 2.0 + radius * angle.cos();
            y[i] = H / 2.0 + radius * angle.sin();
        }
        if n > 1 {
            let k = (W * H / n as f64).sqrt();
            let mut temp = W / 8.0;
            let (mut dx, mut dy) = (vec![0.0; n], vec![0.0; n]);
            for _ in 0..200 {
                dx.fill(0.0);
                dy.fill(0.0);
                for i in 0..n {
                    if deg[i] == 0 {
                        continue;
                    }
                    for j in i + 1..n {
                        if deg[j] == 0 {
                            continue;
                        }
                        let (ddx, ddy) = (x[i] - x[j], y[i] - y[j]);
                        let force = k * k / (ddx * ddx + ddy * ddy + 0.01);
                        dx[i] += ddx * force;
                        dy[i] += ddy * force;
                        dx[j] -= ddx * force;
                        dy[j] -= ddy * force;
                    }
                }
                for [a, b] in &edges {
                    let (a, b) = (*a, *b);
                    let (ddx, ddy) = (x[a] - x[b], y[a] - y[b]);
                    let d = (ddx * ddx + ddy * ddy).sqrt() + 0.01;
                    // hub links pull less (an index note would otherwise collapse everything onto itself)
                    let force = d / k / ((deg[a] * deg[b]) as f64).sqrt();
                    dx[a] -= ddx * force;
                    dy[a] -= ddy * force;
                    dx[b] += ddx * force;
                    dy[b] += ddy * force;
                }
                for i in 0..n {
                    if deg[i] == 0 {
                        continue;
                    }
                    // gravity keeps unlinked notes near the middle instead of on the edges
                    dx[i] += (W / 2.0 - x[i]) * 0.012;
                    dy[i] += (H / 2.0 - y[i]) * 0.012;
                    let d = (dx[i] * dx[i] + dy[i] * dy[i]).sqrt() + 0.01;
                    let step = d.min(temp);
                    x[i] += dx[i] / d * step;
                    y[i] += dy[i] / d * step;
                }
                temp = (temp * 0.97).max(1.0);
            }
            // notes with no link go in rows at the bottom; the linked ones fill the frame above them
            let isolated = deg.iter().filter(|d| **d == 0).count();
            let (mut min_x, mut max_x, mut min_y, mut max_y) =
                (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
            for i in (0..n).filter(|i| deg[*i] > 0) {
                min_x = min_x.min(x[i]);
                max_x = max_x.max(x[i]);
                min_y = min_y.min(y[i]);
                max_y = max_y.max(y[i]);
            }
            let per_row = 96;
            let band = isolated.div_ceil(per_row) as f64 * 16.0;
            let scale = ((W - 60.0) / (max_x - min_x).max(1.0)).min((H - 60.0 - band) / (max_y - min_y).max(1.0));
            let (ox, oy) = ((W - (max_x - min_x) * scale) / 2.0, (H - band - (max_y - min_y) * scale) / 2.0);
            let mut row = 0;
            for i in 0..n {
                if deg[i] == 0 {
                    x[i] = 30.0 + (row % per_row) as f64 * 16.0;
                    y[i] = H - band + (row / per_row) as f64 * 16.0;
                    row += 1;
                } else {
                    x[i] = ox + (x[i] - min_x) * scale;
                    y[i] = oy + (y[i] - min_y) * scale;
                }
            }
        }
        let nodes = notes
            .iter()
            .enumerate()
            .map(|(i, note)| MapNode {
                path: note.path.clone(),
                title: note.title.clone(),
                kind: match note.path.split_once('/') {
                    Some((top, _)) => top.to_owned(),
                    None => "root".to_owned(),
                },
                private: is_private(&note.path),
                links: deg[i],
                x: round1(x[i]),
                y: round1(y[i]),
                r: round1(2.5 + (deg[i] as f64).sqrt() * 1.6),
            })
            .collect();
        BrainMap { width: W, height: H, nodes, edges }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    fn library(show_private: bool) -> Arc<Library> {
        fixture(show_private).library().unwrap()
    }

    fn walk(folder: &TreeFolder, all: &mut String) {
        all.push_str(&format!("{};", folder.path));
        for note in &folder.notes {
            all.push_str(&format!("{};", note.path));
        }
        for child in &folder.folders {
            walk(child, all);
        }
    }

    #[test]
    fn the_tree_lists_visible_folders_and_notes_without_private_files() {
        let tree = library(false).tree();
        let labels: Vec<&str> = tree.folders.iter().map(|folder| folder.label.as_str()).collect();
        assert_eq!(labels, ["Projets", "Domaines", "Ressources", "Archives"]);
        let mut all = String::new();
        walk(&tree, &mut all);
        for hidden in ["areas/family", "areas/finance", "resources/identity", "files/"] {
            assert!(!all.contains(hidden), "tree shows {hidden}");
        }
        assert!(all.contains("resources/reference/Books/Book - Atomic Habits.md"));
    }

    #[test]
    fn the_search_finds_by_title_or_text_and_filters_by_scope() {
        let library = library(false);
        let hits = library.search("atomic", "all", 10);
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert_eq!(hits[0].scope, "books");
        assert_eq!(hits[1].snippet, "Atomic Habits — James Clear | 2026-11 | read");
        let hits = library.search("ete habits", "sources", 10);
        assert!(hits.len() == 1 && hits[0].title == "A talk about été habits", "{hits:?}");
        assert!(library.search("habits", "projects", 10).is_empty());
        assert!(library.search("passport", "all", 10).is_empty());
        let counts = library.counts();
        assert_eq!((counts["books"], counts["sources"]), (1, 2));
    }

    #[test]
    fn the_home_shows_where_to_start_and_the_brain_health() {
        let library = library(false);
        let start = library.start();
        assert!(start.read.len() == 1 && start.read[0].title == "Atomic Habits", "{start:?}");
        assert!(
            start.sources.len() == 1 && start.sources[0].path == "resources/sources/2026-12-01 A talk.md",
            "{start:?}"
        );
        let health = library.health();
        assert!(
            health.broken.len() == 1 && health.broken[0].to == "resources/reference/Missing.md",
            "{:?}",
            health.broken
        );
        assert!(health.undistilled.len() == 1 && health.undistilled[0].title == "Guide", "{:?}", health.undistilled);
    }

    #[test]
    fn the_map_draws_notes_and_links_and_can_hide_the_private() {
        let map = library(true).map(false);
        assert!(map.nodes.iter().any(|node| node.private) && map.edges.len() >= 3);
        assert_eq!(library(true).map(false).nodes[0].x, map.nodes[0].x, "layout not deterministic");
        assert!(library(true).map(true).nodes.iter().all(|node| !node.private));
    }

    #[test]
    fn fold_drops_accents() {
        assert_eq!(fold("Été Ça"), "ete ca");
    }
}
