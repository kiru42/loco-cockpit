//! Reads and writes the owner's second brain: areas and projects, their todos, and notes. No HTTP, no framework. Writes
//! go through `Brain::apply`: one git commit each, never pushed (policy until the go/no-go).

mod ask;
mod bookmarks;
mod library;
mod line;
mod load;
mod notes;
mod recap;
mod repo;
mod review;
mod rewards;
mod routines;
mod todo_write;
mod todos;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jiff::Timestamp;
use jiff::civil::Date;
use regex::Regex;
use serde::Serialize;

pub use ask::{NOT_FOUND, Passage, ask_prompt, cited_sources, cost_usd, question_words};
pub use bookmarks::{
    BOOKMARKS_FILE, Bookmark, BookmarkFolder, BookmarkOp, Bookmarks, format_bookmark_line, link_href, parse_bookmarks,
    site,
};
pub use library::{BrainMap, Health, Hit, LibNote, Library, NoteRef, SCOPES, Start, TreeFolder, fold};
pub use line::{Line, hash_line, normalize_due, normalize_est, parse_line, valid_day};
pub use load::{Busy, CAPACITY_FILE, Capacity, Load, Planner, est_min, fmt_min, level, load_day, score};
pub use notes::{Note, note_href, query_escape};
pub use recap::{Push, evening_recap, short_name};
pub use repo::{Change, Commit, Tx, subject};
pub use review::{LineIssue, Review, Stale, TRIAGE_DAYS, TRIAGE_MAX, Triage};
pub use rewards::{
    Earning, GOALS_FILE, Goal, LISTS_DIR, List, ListItem, ListOp, POINTS_LOG, POINTS_PER_EURO, PointsEntry, Redemption,
    Wallet, earned, euros, todo_points,
};
pub use routines::{PARTS, Progress, Routine, part_of, status};
pub use todo_write::{Move, NewTodo, TodoEdit, TodoRef, moves};
pub use todos::{Agenda, Todo, due_label, estimate_label, parse_todo, period, plan};

/// The private parts of the brain: family, kids, finances, legal matters, identity.
pub const PRIVATE_DIRS: &[&str] =
    &["areas/family", "areas/kids", "areas/finance", "projects/legal", "resources/identity"];

/// The folders walked for areas and projects; archives stay out.
const WORK_ROOTS: &[&str] = &["projects", "areas"];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("brain: invalid note path")]
    Invalid,
    #[error("brain: note not found")]
    NotFound,
    #[error("brain: file being edited outside the cockpit; try again in a moment")]
    EditedOutside,
    #[error("brain: changed on disk since it was loaded; reload")]
    Stale,
    #[error("brain: not a cockpit change")]
    NotCockpit,
    #[error("brain: cannot undo, the file changed since")]
    CannotUndo,
    #[error("brain: not enough points")]
    NotEnoughPoints,
    #[error("brain: invalid input")]
    BadInput,
    #[error("brain: {0}")]
    Git(String),
    #[error("brain: {0}")]
    Io(#[from] std::io::Error),
}

pub fn is_private(rel: &str) -> bool {
    PRIVATE_DIRS.iter().any(|dir| rel == *dir || rel.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/')))
}

/// The brain's day: the calendar day in Paris at instant `now`.
pub fn today(now: Timestamp) -> Date {
    now.in_tz("Europe/Paris").expect("the time zone database is bundled").date()
}

#[derive(Debug, Clone)]
pub struct Brain {
    root: PathBuf,
    show_private: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Folder {
    pub path: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub status: String,
    pub open: usize,
}

impl Brain {
    pub fn new(root: impl Into<PathBuf>, show_private: bool) -> Self {
        Self { root: root.into(), show_private }
    }

    /// Every area and project (a folder with an About.md under a work root), sorted by title.
    pub fn folders(&self) -> Result<Vec<Folder>, Error> {
        let mut open: HashMap<String, usize> = HashMap::new();
        for todo in self.todos()? {
            *open.entry(todo.folder).or_default() += 1;
        }

        let mut folders = Vec::new();
        self.walk_folders(&mut |rel| {
            let mut folder = self.folder(rel)?;
            folder.open = open.get(rel).copied().unwrap_or(0);
            folders.push(folder);
            Ok(())
        })?;

        folders.sort_by_key(|folder| folder.title.to_lowercase());
        Ok(folders)
    }

    fn walk_folders(&self, visit: &mut dyn FnMut(&str) -> Result<(), Error>) -> Result<(), Error> {
        for root in WORK_ROOTS {
            self.walk_dir(&self.root.join(root), visit)?;
        }
        Ok(())
    }

    fn walk_dir(&self, dir: &Path, visit: &mut dyn FnMut(&str) -> Result<(), Error>) -> Result<(), Error> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let rel = self.rel(dir);
        if self.is_hidden(&rel) {
            return Ok(());
        }
        if dir.join("About.md").is_file() {
            visit(&rel)?;
        }

        let mut subdirs = Vec::new();
        for entry in entries {
            let entry = entry?;
            // symlinked folders are not followed, as in the cockpit...
            if entry.file_type()?.is_dir() {
                subdirs.push(entry.path());
            }
        }
        subdirs.sort();
        for subdir in subdirs {
            self.walk_dir(&subdir, visit)?;
        }
        Ok(())
    }

    fn folder(&self, rel: &str) -> Result<Folder, Error> {
        let text = fs::read_to_string(self.root.join(rel).join("About.md"))?;
        let (meta, body) = frontmatter(&text);
        let field = |key: &str| meta.get(key).cloned().unwrap_or_default();

        let kind = match field("type").as_str() {
            kind @ ("area" | "project") => kind.to_owned(),
            _ => {
                let root = rel.split('/').next().unwrap_or_default();
                root.strip_suffix('s').unwrap_or(root).to_owned()
            }
        };
        let base = rel.rsplit('/').next().unwrap_or(rel);

        Ok(Folder {
            path: rel.to_owned(),
            kind,
            title: first_of([field("title_fr"), heading(&body), base.to_owned()]),
            summary: first_of([field("summary_fr"), field("summary"), first_sentence(&body)]),
            status: field("status"),
            open: 0,
        })
    }

    fn rel(&self, abs: &Path) -> String {
        abs.strip_prefix(&self.root)
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| abs.to_string_lossy().into_owned())
    }

    /// Whether a folder stays out of every list: dot folders, private `files/`, and private parts unless shown.
    fn is_hidden(&self, rel: &str) -> bool {
        let base = rel.rsplit('/').next().unwrap_or(rel);
        if base.starts_with('.') || base == "files" {
            return true;
        }
        !self.show_private && is_private(rel)
    }
}

fn frontmatter(text: &str) -> (HashMap<String, String>, String) {
    let mut meta = HashMap::new();
    let text = text.replace("\r\n", "\n");
    let Some(after) = text.strip_prefix("---\n") else {
        return (meta, text);
    };
    let Some(end) = after.find("\n---") else {
        return (meta, text);
    };
    let (block, rest) = (&after[..end], &after[end + 4..]);
    let rest = rest.strip_prefix('\n').unwrap_or(rest).to_owned();

    for line in block.lines() {
        if line.is_empty() || line.starts_with([' ', '\t', '-']) {
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            meta.insert(key.trim().to_owned(), value.trim().trim_matches(['"', '\'']).to_owned());
        }
    }
    (meta, rest)
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#[ \t]+(.+?)[ \t]*$").unwrap());
static SENTENCE_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?](\s|$)").unwrap());

fn heading(body: &str) -> String {
    HEADING.captures(body).map(|caps| caps[1].to_owned()).unwrap_or_default()
}

/// The first sentence of the first paragraph under the title, the cockpit's fallback summary.
fn first_sentence(body: &str) -> String {
    for para in body.split("\n\n") {
        let para = para.trim();
        if para.is_empty() || para.starts_with(['#', '-', '|']) {
            continue;
        }
        let para = para.split_whitespace().collect::<Vec<_>>().join(" ");
        return match SENTENCE_END.find(&para) {
            Some(end) => para[..end.start() + 1].to_owned(),
            None => para,
        };
    }
    String::new()
}

fn first_of<const N: usize>(values: [String; N]) -> String {
    values.into_iter().find(|value| !value.is_empty()).unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn fixture(show_private: bool) -> Brain {
        Brain::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/brain"), show_private)
    }

    #[test]
    fn private_parts() {
        for path in [
            "areas/family/Roadmap.md",
            "areas/kids/About.md",
            "areas/finance",
            "projects/legal/x.md",
            "resources/identity/Passport.md",
        ] {
            assert!(is_private(path), "{path} should be private");
        }
        for path in ["areas/health/About.md", "areas/familyish/About.md", "projects/alpha"] {
            assert!(!is_private(path), "{path} should not be private");
        }
    }

    #[test]
    fn folders_list_areas_and_projects_without_private_ones() {
        let folders = fixture(false).folders().unwrap();
        let by_path: HashMap<_, _> = folders.iter().map(|folder| (folder.path.as_str(), folder)).collect();
        assert_eq!(by_path.len(), 3, "want alpha, beta and health, got {folders:?}");

        let alpha = by_path["projects/alpha"];
        assert_eq!(alpha.kind, "project");
        assert_eq!(alpha.title, "Projet Alpha");
        assert_eq!(alpha.summary, "Le projet alpha, un projet de test");
        assert_eq!(alpha.status, "active");
        assert_eq!(alpha.open, 5);

        let beta = by_path["projects/beta"];
        assert_eq!(beta.title, "Beta — a paused project");
        assert_eq!(beta.summary, "A paused project without French fields.");
        assert_eq!(beta.status, "paused");

        assert_eq!(by_path["areas/health"].kind, "area");
        assert_eq!(by_path["areas/health"].title, "Santé");
    }

    #[test]
    fn folders_show_private_on_request() {
        assert_eq!(fixture(true).folders().unwrap().len(), 5);
    }

    #[test]
    fn today_is_the_day_in_paris() {
        let late: Timestamp = "2026-12-06T23:30:00Z".parse().unwrap();
        assert_eq!(today(late).to_string(), "2026-12-07");
    }
}
