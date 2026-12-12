//! Writes to the brain copy: one git commit per write, refused when a file is being edited outside the cockpit, and
//! « Annuler » as a revert commit. The copy is never pushed (policy until the go/no-go).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex};

use regex::Regex;
use serde::Serialize;

use super::{Brain, Error};

/// One write at a time, whichever brain: writes are rare and each is a few git commands.
static WRITES: Mutex<()> = Mutex::new(());

/// The brain's commits are the owner's, as with the TS cockpit.
const AUTHOR: [&str; 6] =
    ["-c", "user.name=Cockpit", "-c", "user.email=owner@example.com", "-c", "commit.gpgsign=false"];

static COCKPIT_SUBJECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^done: ([^:]+): cockpit ").unwrap());
static SHA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9a-f]{7,40}$").unwrap());

/// What one write did: the files it wrote (the commit stages exactly these) and the commit naming.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub files: Vec<String>,
    pub project: String,
    pub action: String,
    pub summary: String,
}

impl Change {
    pub fn new(file: impl Into<String>, project: &str, action: &str, summary: &str) -> Self {
        Self {
            files: vec![file.into()],
            project: project.to_owned(),
            action: action.to_owned(),
            summary: summary.to_owned(),
        }
    }
}

/// The commit subject of a change: `done: <project>: cockpit <action> "<summary, 60 chars max>"`.
pub fn subject(change: &Change) -> String {
    let mut short = change.summary.clone();
    if short.chars().count() > 60 {
        short = short.chars().take(57).collect::<String>() + "...";
    }
    format!("done: {}: cockpit {} \"{}\"", change.project, change.action, short.replace('"', "'"))
}

/// What a write or an undo left in the brain's history; an empty sha: nothing changed.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
}

/// One write in progress: it reads and writes brain files and remembers each file as it was before, so a failed
/// write puts them back.
pub struct Tx {
    root: PathBuf,
    before: HashMap<String, Option<Vec<u8>>>,
    order: Vec<String>,
    dirs: Vec<PathBuf>,
}

impl Tx {
    /// A transaction that only reads (it is never applied).
    pub(crate) fn reader(root: PathBuf) -> Self {
        Self { root, before: HashMap::new(), order: Vec::new(), dirs: Vec::new() }
    }

    /// A brain file's text ("" when it does not exist).
    pub fn read(&self, rel: &str) -> Result<String, Error> {
        match fs::read_to_string(self.path(rel)?) {
            Ok(text) => Ok(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).is_ok_and(|abs| abs.exists())
    }

    /// Replaces a brain file's text, creating it and its folders when missing.
    pub fn write(&mut self, rel: &str, text: &str) -> Result<(), Error> {
        let abs = self.path(rel)?;
        if !self.before.contains_key(rel) {
            let was = match fs::read(&abs) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            self.before.insert(rel.to_owned(), was);
            self.order.push(rel.to_owned());
        }
        if let Some(dir) = abs.parent() {
            self.mkdirs(dir)?;
        }
        fs::write(abs, text)?;
        Ok(())
    }

    fn mkdirs(&mut self, dir: &Path) -> Result<(), Error> {
        if dir.exists() {
            return Ok(());
        }
        if let Some(parent) = dir.parent() {
            self.mkdirs(parent)?;
        }
        match fs::create_dir(dir) {
            Ok(()) => self.dirs.push(dir.to_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// The absolute path of a brain-relative file: no `..`, no absolute path, never inside `.git`.
    fn path(&self, rel: &str) -> Result<PathBuf, Error> {
        if rel.is_empty() || rel.contains('\0') || rel.starts_with('/') || rel.contains('\\') {
            return Err(Error::Invalid);
        }
        let segments: Vec<&str> = rel.split('/').collect();
        if segments.iter().any(|segment| matches!(*segment, "" | "." | "..")) || segments[0] == ".git" {
            return Err(Error::Invalid);
        }
        Ok(self.root.join(rel))
    }

    /// Puts every touched file back as it was (removing the ones the write created) and the folders it made.
    fn restore(&self) {
        for rel in &self.order {
            let abs = self.root.join(rel);
            match &self.before[rel] {
                None => drop(fs::remove_file(abs)),
                Some(was) => drop(fs::write(abs, was)),
            }
        }
        for dir in self.dirs.iter().rev() {
            drop(fs::remove_dir(dir)); // only when empty
        }
    }
}

impl Brain {
    /// Runs one write under the lock and makes exactly one commit of the files it reports. A write on a file that held
    /// changes not committed yet (being edited outside the cockpit) is refused with `EditedOutside` and the file is
    /// left as it was; a write or commit that fails puts every file it touched back. A write that changed nothing
    /// makes no commit (empty sha). Never pushes.
    pub fn apply(&self, write: impl FnOnce(&mut Tx) -> Result<Change, Error>) -> Result<Commit, Error> {
        let _lock = WRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut tx = Tx::reader(self.root.clone());
        let change = match write(&mut tx) {
            Ok(change) => change,
            Err(error) => {
                tx.restore();
                return Err(error);
            }
        };
        let mut seen = HashSet::new();
        let files: Vec<String> = change.files.iter().filter(|file| seen.insert(*file)).cloned().collect();
        if files.is_empty() {
            tx.restore();
            return Ok(Commit::default());
        }
        for file in &files {
            let Some(was) = tx.before.get(file) else { continue };
            let head = self.head_blob(file);
            if head.as_deref() != was.as_deref() {
                tx.restore();
                return Err(Error::EditedOutside);
            }
        }

        let paths = |args: &[&str]| -> Vec<String> {
            args.iter()
                .map(|arg| arg.to_string())
                .chain(std::iter::once("--".to_owned()))
                .chain(files.iter().cloned())
                .collect()
        };
        if let Err(error) = self.git(&paths(&["add"])) {
            tx.restore();
            return Err(error);
        }
        if self.git(&paths(&["diff", "--cached", "--quiet"])).is_ok() {
            tx.restore();
            drop(self.git(&paths(&["reset", "-q"])));
            return Ok(Commit::default());
        }
        let subject = subject(&change);
        let mut commit: Vec<&str> = AUTHOR.to_vec();
        commit.extend(["commit", "--quiet", "--no-verify", "-m", &subject]);
        if let Err(error) = self.git(&paths(&commit)) {
            tx.restore();
            drop(self.git(&paths(&["reset", "-q"])));
            return Err(error);
        }
        Ok(Commit { sha: self.git(&["rev-parse", "HEAD"])?, subject })
    }

    /// Reverts one cockpit commit with a new commit `done: <project>: cockpit undo "…"`. A sha that is malformed,
    /// unknown or not the cockpit's is refused (`NotCockpit`), and so is a commit whose files changed since
    /// (`CannotUndo`).
    pub fn undo(&self, sha: &str) -> Result<Commit, Error> {
        let _lock = WRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !SHA.is_match(sha) {
            return Err(Error::NotCockpit);
        }
        let full = self
            .git(&["rev-parse", "--verify", "--quiet", &format!("{sha}^{{commit}}")])
            .map_err(|_| Error::NotCockpit)?;
        if self.git(&["merge-base", "--is-ancestor", &full, "HEAD"]).is_err() {
            return Err(Error::Stale);
        }
        let subject = self.git(&["log", "-1", "--format=%s", &full])?;
        let Some(project) = COCKPIT_SUBJECT.captures(&subject).map(|caps| caps[1].to_owned()) else {
            return Err(Error::NotCockpit);
        };
        if self.git(&["revert", "--no-commit", &full]).is_err() {
            drop(self.git(&["revert", "--abort"]));
            return Err(Error::CannotUndo);
        }
        let what: String = COCKPIT_SUBJECT.replace(&subject, "").chars().take(70).collect();
        let undo = format!("done: {project}: cockpit undo \"{}\"", what.replace('"', "'"));
        let mut commit: Vec<&str> = AUTHOR.to_vec();
        commit.extend(["commit", "--quiet", "--no-verify", "-m", &undo]);
        if let Err(error) = self.git(&commit) {
            drop(self.git(&["revert", "--abort"]));
            return Err(error);
        }
        Ok(Commit { sha: self.git(&["rev-parse", "HEAD"])?, subject: undo })
    }

    /// A file's content in HEAD (None when HEAD has no such file).
    fn head_blob(&self, rel: &str) -> Option<Vec<u8>> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["cat-file", "--filters", &format!("HEAD:{rel}")])
            .output()
            .ok()?;
        output.status.success().then_some(output.stdout)
    }

    pub(crate) fn git<S: AsRef<str>>(&self, args: &[S]) -> Result<String, Error> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args.iter().map(AsRef::as_ref))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .output()?;
        if !output.status.success() {
            let name = args.first().map_or("", AsRef::as_ref);
            return Err(Error::Git(format!("git {name}: {}", String::from_utf8_lossy(&output.stderr).trim())));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const ROADMAP: &str = "projects/alpha/Roadmap.md";

    /// A fresh git repository holding the fixture brain, one commit, removed when dropped.
    pub struct Copy {
        pub dir: PathBuf,
    }

    impl Copy {
        pub fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("cockpit-rust-unit-{}-{n}", std::process::id()));
            drop(fs::remove_dir_all(&dir));
            copy_dir(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/brain")), &dir);
            let copy = Self { dir };
            copy.git(&["init", "-q", "-b", "main"]);
            copy.git(&["add", "-A"]);
            copy.git(&["-c", "user.name=Agent", "-c", "user.email=agent@example.com", "commit", "-q", "-m", "fixture"]);
            copy
        }

        pub fn brain(&self) -> Brain {
            Brain::new(&self.dir, false)
        }

        pub fn git(&self, args: &[&str]) -> String {
            let output = Command::new("git").arg("-C").arg(&self.dir).args(args).output().unwrap();
            assert!(output.status.success(), "git {args:?}: {output:?}");
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        }

        pub fn read(&self, rel: &str) -> String {
            fs::read_to_string(self.dir.join(rel)).unwrap()
        }

        pub fn commits(&self) -> String {
            self.git(&["rev-list", "--count", "HEAD"])
        }
    }

    impl Drop for Copy {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.dir));
        }
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let dest = to.join(entry.file_name());
            if kind.is_symlink() {
                std::os::unix::fs::symlink(fs::read_link(entry.path()).unwrap(), dest).unwrap();
            } else if kind.is_dir() {
                copy_dir(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }

    fn append_line(line: &str) -> impl FnOnce(&mut Tx) -> Result<Change, Error> + '_ {
        move |tx| {
            let text = tx.read(ROADMAP)?;
            tx.write(ROADMAP, &format!("{text}{line}\n"))?;
            Ok(Change::new(ROADMAP, "alpha", "add", line))
        }
    }

    #[test]
    fn a_write_makes_exactly_one_cockpit_commit() {
        let copy = Copy::new();
        let commit = copy.brain().apply(append_line(r#"- [ ] Say "hi""#)).unwrap();

        assert_eq!(copy.commits(), "2");
        let want = r#"done: alpha: cockpit add "- [ ] Say 'hi'""#;
        assert_eq!(copy.git(&["log", "-1", "--format=%s"]), want);
        assert_eq!(commit.subject, want);
        assert_eq!(commit.sha, copy.git(&["rev-parse", "HEAD"]));
        assert_eq!(copy.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn the_subject_cuts_long_summaries() {
        let change = Change::new("x", "p", "done", &"é".repeat(80));
        assert_eq!(subject(&change), format!("done: p: cockpit done \"{}...\"", "é".repeat(57)));
    }

    #[test]
    fn a_write_on_a_file_edited_outside_is_refused_and_the_file_stays() {
        let copy = Copy::new();
        let edited = copy.read(ROADMAP) + "- [ ] Agent is typing\n";
        fs::write(copy.dir.join(ROADMAP), &edited).unwrap();

        let result = copy.brain().apply(append_line("- [ ] From the cockpit"));
        assert!(matches!(result, Err(Error::EditedOutside)), "{result:?}");
        assert_eq!(copy.read(ROADMAP), edited);
        assert_eq!(copy.commits(), "1");
    }

    #[test]
    fn a_failed_write_puts_back_every_file_it_touched() {
        let copy = Copy::new();
        let before = copy.read(ROADMAP);

        let result = copy.brain().apply(|tx| {
            tx.write(ROADMAP, "broken")?;
            tx.write("projects/gamma/new/Roadmap.md", "new")?;
            Err(Error::BadInput)
        });
        assert!(result.is_err());
        assert_eq!(copy.read(ROADMAP), before);
        assert!(!copy.dir.join("projects/gamma").exists(), "created folder left behind");
        assert_eq!(copy.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn a_write_refuses_paths_out_of_the_brain() {
        let copy = Copy::new();
        for path in ["../escape.md", "/etc/passwd", ".git/config", "a/../../b.md", "a//b.md"] {
            let result = copy.brain().apply(|tx| {
                tx.write(path, "x")?;
                Ok(Change::new(path, "p", "add", "x"))
            });
            assert!(matches!(result, Err(Error::Invalid)), "{path}: {result:?}");
        }
    }

    #[test]
    fn undo_reverts_a_cockpit_commit() {
        let copy = Copy::new();
        let before = copy.read(ROADMAP);
        let commit = copy.brain().apply(append_line("- [ ] Undo me")).unwrap();

        let undo = copy.brain().undo(&commit.sha[..12]).unwrap();
        assert_eq!(copy.read(ROADMAP), before);
        assert_eq!(undo.subject, r#"done: alpha: cockpit undo "add '- [ ] Undo me'""#);
        assert_eq!(copy.commits(), "3", "history kept");
    }

    #[test]
    fn undo_refuses_a_commit_the_cockpit_did_not_make() {
        let copy = Copy::new();
        let head = copy.git(&["rev-parse", "HEAD"]);
        for sha in [head.as_str(), "not-a-sha", "0123456789abcdef"] {
            let result = copy.brain().undo(sha);
            assert!(matches!(result, Err(Error::NotCockpit)), "{sha}: {result:?}");
        }
        assert_eq!(copy.commits(), "1");
    }

    #[test]
    fn a_write_that_changes_nothing_makes_no_commit() {
        let copy = Copy::new();
        let commit = copy
            .brain()
            .apply(|tx| {
                let text = tx.read(ROADMAP)?;
                tx.write(ROADMAP, &text)?;
                Ok(Change::new(ROADMAP, "alpha", "edit", ""))
            })
            .unwrap();
        assert_eq!(commit.sha, "");
        assert_eq!(copy.commits(), "1");
    }
}
