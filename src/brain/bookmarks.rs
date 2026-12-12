//! Bookmarks (`resources/bookmarks/Bookmarks.md`): headings `##`…`######` are folders, one
//! `- [Title](url) [pin:: true] [goal:: …] [project:: …] [problem:: …]` line per bookmark. A write changes one line;
//! every other line stays byte for byte.

use std::collections::HashSet;
use std::fs;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::{Brain, Change, Commit, Error};

pub const BOOKMARKS_FILE: &str = "resources/bookmarks/Bookmarks.md";
const MAX_DEPTH: usize = 5;
const HEADER: &str = "# Bookmarks\n\nBrowser bookmarks managed from the cockpit's « Favoris » view: headings are folders, one link per line.\n";
const DEFAULT_INBOX: &str = "0 INBOX";
const DEFAULT_ARCHIVE: &str = "4 ARCHIVE";

/// One link of Bookmarks.md, numbered in file order.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Bookmark {
    pub n: usize,
    pub title: String,
    pub url: String,
    pub site: String,
    pub folder: Vec<String>,
    pub pin: bool,
    pub goals: Vec<String>,
    pub project: String,
    pub problems: Vec<u32>,
    #[serde(skip)]
    line: usize,
    #[serde(skip)]
    rest: String,
}

/// A heading, once per path, in file order.
#[derive(Debug, Clone, Serialize)]
pub struct BookmarkFolder {
    pub path: Vec<String>,
    #[serde(skip)]
    line: usize,
    #[serde(skip)]
    level: usize,
}

/// What the « Favoris » page reads.
#[derive(Debug, Clone, Serialize)]
pub struct Bookmarks {
    pub items: Vec<Bookmark>,
    pub folders: Vec<BookmarkFolder>,
}

static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-*] \[((?:\\.|[^\]\\])*)\]\(((?:\\.|[^)\\\s])+)\)(.*)$").unwrap());
static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\[(pin|goal|project|problem):: ([^\]]*)\]").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{2,6})\s+(.+?)\s*$").unwrap());
static ANY_HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})\s").unwrap());
static ESCAPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\(.)").unwrap());
static INBOX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\d*\s*inbox$").unwrap());
static ARCHIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\d*\s*archives?$").unwrap());
static HOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://([^/?#:]+)").unwrap());
static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:").unwrap());
static HTTP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://[^/?#\s]+").unwrap());
static BARE_HOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w-]+(\.[\w-]+)+([/?#]\S*)?$").unwrap());
static ONE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\r\n\t]\s*").unwrap());

/// A link as the cockpit opens it: an http(s) URL, a bare host gets https://, anything else "".
pub fn link_href(link: &str) -> String {
    let link = link.trim();
    if link.is_empty() || link.contains([' ', '\t', '\r', '\n']) {
        String::new()
    } else if HTTP.is_match(link) {
        link.to_owned()
    } else if SCHEME.is_match(link) {
        String::new()
    } else if BARE_HOST.is_match(link) {
        format!("https://{link}")
    } else {
        String::new()
    }
}

/// A link's host without « www. ».
pub fn site(href: &str) -> String {
    let host = HOST.captures(href).map_or(href, |caps| caps.get(1).unwrap().as_str());
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("WWW.")).unwrap_or(host);
    host.to_lowercase()
}

fn one_line(text: &str) -> String {
    ONE_LINE.replace_all(text, " ").trim().to_owned()
}

fn problem_numbers(raw: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if let Ok(n) = part.parse::<u32>()
            && n >= 1
            && part == n.to_string()
            && !out.contains(&n)
        {
            out.push(n);
        }
    }
    out
}

fn read_bookmark_line(line: &str) -> Option<Bookmark> {
    let caps = LINK.captures(line)?;
    let mut bookmark = Bookmark {
        title: ESCAPED.replace_all(&caps[1], "$1").into_owned(),
        url: ESCAPED.replace_all(&caps[2], "$1").into_owned(),
        ..Bookmark::default()
    };
    for field in FIELD.captures_iter(&caps[3]) {
        let value = field[2].trim();
        match &field[1] {
            "pin" => bookmark.pin = value == "true",
            "goal" => {
                bookmark.goals =
                    value.split(',').map(str::trim).filter(|goal| !goal.is_empty()).map(str::to_owned).collect()
            }
            "problem" => bookmark.problems = problem_numbers(value),
            _ => bookmark.project = value.to_owned(),
        }
    }
    bookmark.rest = FIELD.replace_all(&caps[3], "").trim().to_owned();
    bookmark.site = site(&bookmark.url);
    Some(bookmark)
}

/// A bookmark's line: brackets escaped, fields in a fixed order, then what else it held.
pub fn format_bookmark_line(bookmark: &Bookmark) -> String {
    let title = one_line(&bookmark.title).replace('\\', r"\\").replace('[', r"\[").replace(']', r"\]");
    let url = bookmark.url.trim().replace('\\', r"\\").replace('(', r"\(").replace(')', r"\)").replace(' ', "%20");
    let mut line = format!("- [{title}]({url})");
    if bookmark.pin {
        line += " [pin:: true]";
    }
    if !bookmark.goals.is_empty() {
        line += &format!(" [goal:: {}]", bookmark.goals.join(", "));
    }
    if !bookmark.project.is_empty() {
        line += &format!(" [project:: {}]", bookmark.project);
    }
    if !bookmark.problems.is_empty() {
        let problems: Vec<String> = bookmark.problems.iter().map(u32::to_string).collect();
        line += &format!(" [problem:: {}]", problems.join(", "));
    }
    if !bookmark.rest.is_empty() {
        line += &format!(" {}", bookmark.rest);
    }
    line
}

/// Every bookmark with its folder, and every folder once, in file order.
pub fn parse_bookmarks(source: &str) -> (Vec<Bookmark>, Vec<BookmarkFolder>) {
    let (mut items, mut folders) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    let mut stack: Vec<String> = Vec::new();
    for (i, raw) in source.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(caps) = HEADING.captures(line) {
            let level = caps[1].len();
            stack.truncate((level - 2).min(stack.len()));
            stack.push(caps[2].to_owned());
            if seen.insert(stack.join("\0")) {
                folders.push(BookmarkFolder { path: stack.clone(), line: i, level });
            }
            continue;
        }
        if let Some(mut bookmark) = read_bookmark_line(line) {
            bookmark.n = items.len();
            bookmark.folder = stack.clone();
            bookmark.line = i;
            items.push(bookmark);
        }
    }
    (items, folders)
}

fn top_folder(folders: &[BookmarkFolder], pattern: &Regex, fallback: &str) -> String {
    folders
        .iter()
        .find(|folder| folder.path.len() == 1 && pattern.is_match(&folder.path[0]))
        .map_or_else(|| fallback.to_owned(), |folder| folder.path[0].clone())
}

impl Brain {
    /// Reads Bookmarks.md (empty when missing).
    pub fn bookmarks(&self) -> Result<Bookmarks, Error> {
        let source = match fs::read_to_string(self.root.join(BOOKMARKS_FILE)) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        let (items, folders) = parse_bookmarks(&source);
        Ok(Bookmarks { items, folders })
    }
}

fn level_at(lines: &[String], i: usize) -> usize {
    ANY_HEADING.captures(&lines[i]).map_or(0, |caps| caps[1].len())
}

/// Puts `line` at the end of `folder`'s own links (else right under its heading), creating the headings it lacks at
/// the end of the deepest folder that exists.
fn insert_bookmark(mut lines: Vec<String>, folder: &[String], line: String) -> Result<Vec<String>, Error> {
    let (items, folders) = parse_bookmarks(&lines.join("\n"));
    let is_heading = |lines: &[String], i: usize| ANY_HEADING.is_match(&lines[i]);
    let find = |path: &[String]| folders.iter().find(|f| f.path == path);
    let mut depth = folder.len();
    while depth > 0 && find(&folder[..depth]).is_none() {
        depth -= 1;
    }
    let (start, level): (Option<usize>, usize) = find(&folder[..depth]).map_or((None, 1), |f| (Some(f.line), f.level));
    let after_start = start.map_or(0, |s| s + 1);
    let mut block: Vec<String> = Vec::new();
    let mut position;
    if depth == folder.len() {
        if let Some(last) = items.iter().rfind(|item| item.folder == folder).map(|item| item.line) {
            lines.insert(last + 1, line);
            return Ok(lines);
        }
        match start {
            Some(start) => {
                position = start + 1;
                while position < lines.len() && !is_heading(&lines, position) {
                    position += 1;
                }
            }
            None => {
                position = (0..lines.len())
                    .find(|&i| is_heading(&lines, i) && level_at(&lines, i) >= 2)
                    .unwrap_or(lines.len());
            }
        }
    } else {
        if level + folder.len() - depth > 6 {
            return Err(Error::BadInput);
        }
        position = lines.len();
        if let Some(start) = start {
            position = start + 1;
            while position < lines.len()
                && !(is_heading(&lines, position)
                    && level_at(&lines, position) <= level
                    && level_at(&lines, position) >= 2)
            {
                position += 1;
            }
        }
        for (i, name) in folder[depth..].iter().enumerate() {
            block.push(format!("{} {name}", "#".repeat(level + 1 + i)));
            block.push(String::new());
        }
    }
    block.push(line);
    while position > after_start && lines[position - 1].is_empty() {
        position -= 1;
    }
    if position > 0 && !lines[position - 1].is_empty() {
        block.insert(0, String::new());
    }
    if position < lines.len() && !lines[position].is_empty() {
        block.push(String::new());
    }
    lines.splice(position..position, block);
    Ok(lines)
}

fn check_folder(folder: &[String]) -> Result<Vec<String>, Error> {
    let out: Vec<String> = folder.iter().map(|name| name.trim().to_owned()).collect();
    if out.iter().any(|name| name.is_empty() || name.contains(['\r', '\n'])) || out.len() > MAX_DEPTH {
        return Err(Error::BadInput);
    }
    Ok(out)
}

/// One change to Bookmarks.md: add a link, move one to a folder, pin/unpin, archive or delete one.
#[derive(Debug, Clone, Default)]
pub struct BookmarkOp {
    /// add, move, pin, archive, delete
    pub action: String,
    pub url: String,
    pub title: String,
    /// add: where (none = the inbox); move: to.
    pub folder: Vec<String>,
    pub n: usize,
    /// The bookmark's url as the page saw it (refused when it changed).
    pub item: String,
}

impl Brain {
    /// Applies one bookmark operation and commits it: `done: bookmarks: cockpit bookmark "…"`.
    pub fn change_bookmark(&self, op: &BookmarkOp) -> Result<Commit, Error> {
        self.apply(|tx| {
            let exists = tx.exists(BOOKMARKS_FILE);
            let source = if exists { tx.read(BOOKMARKS_FILE)? } else { HEADER.to_owned() };
            let mut lines: Vec<String> = source.split('\n').map(str::to_owned).collect();
            let (items, folders) = parse_bookmarks(&source);
            let label;
            if op.action == "add" {
                let url = link_href(&op.url);
                if url.is_empty() {
                    return Err(Error::BadInput);
                }
                let mut title = one_line(&op.title);
                if title.is_empty() {
                    title = site(&url);
                }
                if title.chars().count() > 300 {
                    return Err(Error::BadInput);
                }
                let folder = if op.folder.is_empty() {
                    vec![top_folder(&folders, &INBOX, DEFAULT_INBOX)]
                } else {
                    check_folder(&op.folder)?
                };
                let line = format_bookmark_line(&Bookmark { title: title.clone(), url, ..Bookmark::default() });
                lines = insert_bookmark(lines, &folder, line)?;
                label = format!("add {title}");
            } else {
                let current = items.get(op.n).filter(|item| exists && item.url == op.item).ok_or(Error::Stale)?;
                let mut next = current.clone();
                match op.action.as_str() {
                    "delete" => {
                        lines.remove(current.line);
                        label = format!("delete {}", current.title);
                    }
                    "pin" => {
                        next.pin = !current.pin;
                        lines[current.line] = format_bookmark_line(&next);
                        label = format!("{} {}", if next.pin { "pin" } else { "unpin" }, current.title);
                    }
                    "archive" | "move" => {
                        let to = if op.action == "archive" {
                            let root = top_folder(&folders, &ARCHIVE, DEFAULT_ARCHIVE);
                            if current.folder.first() == Some(&root) {
                                return Err(Error::BadInput);
                            }
                            let mut to = vec![root];
                            if current.folder.len() > 1 {
                                to.extend(current.folder.last().cloned());
                            }
                            label = format!("archive {}", current.title);
                            to
                        } else {
                            let to = check_folder(&op.folder)?;
                            if to.is_empty() {
                                return Err(Error::BadInput);
                            }
                            label = format!("move {} → {}", current.title, to.join(" / "));
                            to
                        };
                        if to == current.folder {
                            return Ok(Change::default());
                        }
                        lines.remove(current.line);
                        lines = insert_bookmark(lines, &to, format_bookmark_line(&next))?;
                    }
                    _ => return Err(Error::BadInput),
                }
            }
            tx.write(BOOKMARKS_FILE, &lines.join("\n"))?;
            Ok(Change::new(BOOKMARKS_FILE, "bookmarks", "bookmark", &label))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::repo::tests::Copy;
    use super::*;

    const SOURCE: &str = r"# Bookmarks

- [Root](https://root.example)

## 0 INBOX

- [A](https://a.example)

## 3 RESOURCES

### Tech

- [B \[beta\]](https://b.example/x\(1\)) [goal:: W-1, H-2] [project:: projects/alpha] [problem:: 2] note
* [C](https://c.example) [pin:: true]
";

    #[test]
    fn parse_bookmarks_reads_folders_and_fields() {
        let (items, folders) = parse_bookmarks(SOURCE);
        assert_eq!((items.len(), folders.len()), (4, 3));
        let b = &items[2];
        assert_eq!(b.title, "B [beta]");
        assert_eq!(b.url, "https://b.example/x(1)");
        assert_eq!(b.folder.join("/"), "3 RESOURCES/Tech");
        assert_eq!(b.goals.join(","), "W-1,H-2");
        assert_eq!((b.project.as_str(), b.problems.len(), b.rest.as_str()), ("projects/alpha", 1, "note"));
        assert!(items[3].pin && items[0].folder.is_empty());
        assert_eq!(
            format_bookmark_line(b),
            r"- [B \[beta\]](https://b.example/x\(1\)) [goal:: W-1, H-2] [project:: projects/alpha] [problem:: 2] note"
        );
    }

    #[test]
    fn bookmark_link_href() {
        for (link, want) in [
            ("https://x.fr/a", "https://x.fr/a"),
            ("x.fr/a", "https://x.fr/a"),
            ("javascript:alert(1)", ""),
            ("a b", ""),
            ("", ""),
        ] {
            assert_eq!(link_href(link), want, "{link:?}");
        }
    }

    #[test]
    fn insert_bookmark_creates_missing_folders() {
        let lines: Vec<String> = SOURCE.split('\n').map(str::to_owned).collect();
        let folder = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        let lines =
            insert_bookmark(lines, &folder(&["3 RESOURCES", "Design"]), "- [D](https://d.example)".into()).unwrap();
        let text = lines.join("\n");
        assert!(
            text.ends_with("* [C](https://c.example) [pin:: true]\n\n### Design\n\n- [D](https://d.example)\n"),
            "{text}"
        );
        let lines = insert_bookmark(lines, &folder(&["0 INBOX"]), "- [E](https://e.example)".into()).unwrap();
        let text = lines.join("\n");
        assert!(text.contains("- [A](https://a.example)\n- [E](https://e.example)\n\n## 3 RESOURCES"), "{text}");
    }

    #[test]
    fn change_bookmark_move_keeps_fields_and_refuses_stale() {
        let copy = Copy::new();
        std::fs::create_dir_all(copy.dir.join("resources/bookmarks")).unwrap();
        std::fs::write(copy.dir.join(BOOKMARKS_FILE), SOURCE).unwrap();
        copy.git(&["add", "-A"]);
        copy.git(&["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-qm", "bookmarks"]);
        let brain = copy.brain();
        let mv = |item: &str| BookmarkOp {
            action: "move".into(),
            n: 2,
            item: item.into(),
            folder: vec!["0 INBOX".into()],
            ..BookmarkOp::default()
        };
        assert!(matches!(brain.change_bookmark(&mv("https://wrong.example")), Err(Error::Stale)));
        brain.change_bookmark(&mv("https://b.example/x(1)")).unwrap();
        let moved = brain.bookmarks().unwrap().items[2].clone();
        assert_eq!(moved.title, "B [beta]");
        assert_eq!(moved.folder.join("/"), "0 INBOX");
        assert_eq!((moved.project.as_str(), moved.goals.len(), moved.problems.len()), ("projects/alpha", 2, 1));
        let bad = BookmarkOp { action: "add".into(), url: "javascript:x".into(), ..BookmarkOp::default() };
        assert!(matches!(brain.change_bookmark(&bad), Err(Error::BadInput)));
    }
}
