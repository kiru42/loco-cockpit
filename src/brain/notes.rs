use std::fs;
use std::sync::LazyLock;

use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, html};
use regex::Regex;
use serde::Serialize;

use super::{Brain, Error, first_of, frontmatter, heading, is_private};

#[derive(Debug, Clone, Serialize)]
pub struct Note {
    pub path: String,
    pub title: String,
    pub html: String,
}

impl Brain {
    /// Reads one Markdown note and renders it: frontmatter and title left out (the page shows the title), raw HTML
    /// dropped, links to other notes pointed at the note viewer. Paths out of the brain, private, in `files/` or not
    /// Markdown are refused, symlinks included.
    pub fn note(&self, rel: &str) -> Result<Note, Error> {
        let clean = self.note_path(rel)?;
        let real = match fs::canonicalize(self.root.join(&clean)) {
            Ok(real) => real,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(Error::NotFound),
            Err(error) => return Err(error.into()),
        };
        let root = fs::canonicalize(&self.root)?;
        let real_rel = real.strip_prefix(&root).map_err(|_| Error::Invalid)?;
        self.note_path(&real_rel.to_string_lossy())?;

        let source = fs::read_to_string(&real).map_err(|_| Error::NotFound)?;
        let (meta, body) = frontmatter(&source);
        let base = clean.rsplit('/').next().unwrap_or(&clean);
        let title = first_of([
            meta.get("title_fr").cloned().unwrap_or_default(),
            heading(&body),
            base.trim_end_matches(".md").to_owned(),
        ]);
        let dir = clean.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
        let html = render(&drop_title(&body), dir);

        Ok(Note { path: clean, title, html })
    }

    fn note_path(&self, rel: &str) -> Result<String, Error> {
        if rel.is_empty() || rel.contains('\0') || rel.starts_with('/') || rel.contains('\\') {
            return Err(Error::Invalid);
        }
        if rel.split('/').any(|segment| segment == "..") {
            return Err(Error::Invalid);
        }
        let clean = clean_path(rel);
        if !clean.ends_with(".md") {
            return Err(Error::Invalid);
        }
        let mut dirs = clean.split('/').rev().skip(1);
        if dirs.any(|segment| segment == "files" || segment.starts_with('.')) {
            return Err(Error::Invalid);
        }
        if !self.show_private && is_private(&clean) {
            return Err(Error::NotFound);
        }
        Ok(clean)
    }
}

static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#[ \t]+.+$").unwrap());

fn drop_title(body: &str) -> String {
    TITLE.replace(body, "").into_owned()
}

fn render(body: &str, dir: &str) -> String {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let events = Parser::new_ext(body, options).filter_map(|event| match event {
        // raw HTML never reaches the page (the client inserts this HTML as is)...
        Event::Html(_) | Event::InlineHtml(_) => None,
        Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
            Some(Event::Start(Tag::Link { link_type, dest_url: note_link(&dest_url, dir).into(), title, id }))
        }
        Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
            Some(Event::Start(Tag::Image { link_type, dest_url: safe_url(dest_url), title, id }))
        }
        event => Some(event),
    });

    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}

/// Points relative links to `.md` notes at the in-app viewer; refuses script-like schemes.
fn note_link(dest: &str, dir: &str) -> String {
    let dest = safe_url(dest.into()).into_string();
    if dest.contains("://") || dest.starts_with('#') || dest.starts_with("mailto:") {
        return dest;
    }
    let target = dest.split('#').next().unwrap_or_default();
    let Some(target) = percent_decode(target).filter(|target| target.ends_with(".md")) else {
        return dest;
    };
    let joined = if dir.is_empty() { target } else { format!("{dir}/{target}") };

    format!("/notes?path={}", query_escape(&clean_path(&joined)))
}

fn safe_url(url: CowStr<'_>) -> CowStr<'_> {
    let scheme = url.split_once(':').map(|(scheme, _)| scheme.trim().to_ascii_lowercase());
    match scheme.as_deref() {
        Some("javascript" | "vbscript" | "data" | "file") => "#".into(),
        _ => url,
    }
}

/// `path.Clean` for slash paths: drops empty and `.` segments and resolves `..` (leading ones kept).
pub(crate) fn clean_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            segment => parts.push(segment),
        }
    }
    parts.join("/")
}

pub(crate) fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The in-app address of a note.
pub fn note_href(path: &str) -> String {
    format!("/notes?path={}", query_escape(path))
}

pub fn query_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;

    #[test]
    fn a_note_renders_markdown_with_in_app_links() {
        let note = fixture(false).note("resources/reference/Guide.md").unwrap();

        assert_eq!(note.title, "Guide");
        for want in [
            "<strong>bold</strong>",
            "<li>one</li>",
            r#"href="/notes?path=projects%2Falpha%2FAbout.md""#,
            r#"href="https://example.com""#,
            "<table>",
        ] {
            assert!(note.html.contains(want), "html misses {want}:\n{}", note.html);
        }
        for bad in ["<script", "type: reference", "<h1"] {
            assert!(!note.html.contains(bad), "html should not hold {bad}:\n{}", note.html);
        }
    }

    #[test]
    fn script_links_are_neutralised() {
        let html = render("[click](javascript:alert(1)) ![x](data:text/html,hi) [ok](Other%20note.md#part)", "a/b");

        assert!(!html.contains("javascript:") && !html.contains("data:"), "{html}");
        assert!(html.contains(r#"href="/notes?path=a%2Fb%2FOther+note.md""#), "{html}");
    }

    #[test]
    fn a_note_refuses_unsafe_and_private_paths() {
        let brain = fixture(false);
        for path in [
            "../README.md",
            "/etc/passwd",
            "areas/health/files/Secret scan.md",
            "areas/family/About.md",
            "resources/identity/Passport.md",
            "projects/alpha",
            ".git/config",
            "projects/alpha/../../../x.md",
        ] {
            assert!(
                matches!(brain.note(path), Err(Error::NotFound | Error::Invalid)),
                "note({path:?}) should be refused"
            );
        }
        assert!(matches!(brain.note("projects/alpha/Nope.md"), Err(Error::NotFound)));
        assert!(fixture(true).note("areas/family/About.md").is_ok());
    }
}
