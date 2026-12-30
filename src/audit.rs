use std::fs::{File, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use k8s_openapi::jiff::Timestamp;

use crate::k8s::{cut_line, cut_text, hides_something};
use crate::theme::{create_user_dir, user_dir};

// --- START FEATURE: audit-log ---
// Every write attempt leaves one line, and a write whose line cannot be written is refused
// (decision 014). A field must never be able to start a line or a column of its own.
const AUDIT_FILE: &str = "audit.log";
pub const FILE_MODE: u32 = 0o600;
const DIR_MODE: u32 = 0o700;
const OTHERS: u32 = 0o077;
const NO_NAMESPACE: &str = "-";

pub struct AuditEntry {
    pub at: Timestamp,
    pub context: String,
    pub namespace: Option<String>,
    pub kind: String,
    pub name: String,
    pub kubectl: String,
    // A column of its own before the outcome, only where the names do not say enough.
    pub about: Option<String>,
    pub outcome: String,
}

pub fn audit_line(entry: &AuditEntry) -> String {
    let at = entry.at.to_string();
    let fields = [
        at.as_str(),
        &entry.context,
        entry.namespace.as_deref().unwrap_or(NO_NAMESPACE),
        &entry.kind,
        &entry.name,
        &entry.kubectl,
    ];
    let about = entry.about.as_deref();
    let fields = fields.into_iter().chain(about).chain([&*entry.outcome]);
    fields.map(cut_line).collect::<Vec<_>>().join("\t")
}

// Written out when `audit_line` would take a character away or when one is not seen, such as a space
// at an end: without it the line would read as the record of another object. Then all that is not
// ASCII is written out, letters too.
pub fn escape_hidden(text: &str) -> String {
    if !hides_something(text) {
        return text.to_owned();
    }
    let inner = text.trim_matches(' ');
    let start = text.len() - text.trim_start_matches(' ').len();
    let inside = start..start + inner.len();
    let shown = |i: usize, c: char| c.is_ascii_graphic() || (c == ' ' && inside.contains(&i));
    text.char_indices()
        .map(|(i, c)| match shown(i, c) {
            true => c.to_string(),
            false => c.escape_unicode().to_string(),
        })
        .collect()
}

// The same for the screen, where a name without anything hidden stays as kubectl shows it.
// Backslashes are doubled only where one could be taken for such an escape, not in `CORP\jane`. Only
// for a raw name: a second time doubles them again.
pub fn name_on_screen(name: &str) -> String {
    match hides_something(name) || name.contains(r"\u{") {
        true => escape_hidden(&name.replace('\\', r"\\")),
        false => name.to_owned(),
    }
}

// For a sentence or a fact: every name that the API server takes with nearly any character.
pub fn told_name(raw: &str) -> String {
    cut_text(&name_on_screen(raw))
}

// For a name that stands in a list or a sentence: in quotes when it could be read as more than one
// name or as words of ours. No real one has a space, a comma or a quote.
pub fn told_part(raw: &str) -> String {
    told_apart(raw, &[' ', ',', '"'])
}

// The same for a name beside a namespace, a kind or a port, as in `shop/web:80`.
pub fn told_target(raw: &str) -> String {
    told_apart(raw, &[' ', ',', '"', '/', ':'])
}

// The same for a kind or a resource, which its group follows: `Bucket.example.io`.
pub fn told_before_group(raw: &str) -> String {
    told_apart(raw, &[' ', ',', '"', '/', ':', '.'])
}

// `Bucket.example.io/a`, or `Bucket/a` in the core group.
pub fn told_object(kind: &str, group: Option<&str>, name: &str) -> String {
    let group = group.filter(|g| !g.is_empty());
    let group = group.map(|g| format!(".{}", told_target(g)));
    let (kind, name) = (told_before_group(kind), told_target(name));
    cut_text(&format!("{kind}{}/{name}", group.unwrap_or_default()))
}

// The same for a path before its target, as in `/api → web:80`. A comma is common in a pattern.
pub fn told_path(raw: &str) -> String {
    told_apart(raw, &[' ', '"', '→'])
}

fn told_apart(raw: &str, separators: &[char]) -> String {
    // A space at an end is written out, so it separates nothing.
    if !raw.trim_matches(' ').contains(separators) {
        return told_name(raw);
    }
    let inner = raw.replace('\\', r"\\").replace('"', r#"\""#);
    format!("\"{}\"", cut_text(&escape_hidden(&inner)))
}

pub fn audit_path(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let (xdg, home) = (env("XDG_STATE_HOME"), env("HOME"));
    let dir = user_dir(xdg.as_deref(), home.as_deref(), ".local/state")?;
    Some(dir.join(AUDIT_FILE))
}

// Without a path every line, and with it every write, is refused.
pub struct AuditLog {
    path: Option<PathBuf>,
    // How long the disk takes for each of the next lines.
    #[cfg(test)]
    pub stalls: std::sync::Mutex<std::collections::VecDeque<std::time::Duration>>,
}

impl AuditLog {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            #[cfg(test)]
            stalls: Default::default(),
        }
    }

    // Whether a line could be written now, before a call that writes its line afterwards.
    pub fn check(&self) -> Result<()> {
        open_file(self.path()?).map(drop)
    }

    fn path(&self) -> Result<&Path> {
        self.path
            .as_deref()
            .context("neither XDG_STATE_HOME nor HOME names a directory for it")
    }

    // Opened for every line: a file that was rotated or deleted meanwhile would take the lines
    // of a handle kept open with it.
    pub fn append(&self, entry: &AuditEntry) -> Result<()> {
        #[cfg(test)]
        self.stall();
        let path = self.path()?;
        let mut file = open_file(path)?;
        line_start(&file)
            .and_then(|start| {
                file.write_all(format!("{start}{}\n", audit_line(entry)).as_bytes())?;
                file.sync_data()
            })
            .with_context(|| format!("could not write {}", path.display()))
    }

    #[cfg(test)]
    fn stall(&self) {
        let next = self.stalls.lock().unwrap().pop_front();
        std::thread::sleep(next.unwrap_or_default());
    }
}

// A full disk can leave half a line behind; the next record must not become part of it.
fn line_start(file: &File) -> std::io::Result<&'static str> {
    let Some(end) = file.metadata()?.len().checked_sub(1) else {
        return Ok("");
    };
    let mut last = [0];
    file.read_exact_at(&mut last, end)?;
    Ok(if last == *b"\n" { "" } else { "\n" })
}

// The mode given at creation does not reach what already exists. A mode that is private already is
// left alone: chmod fails on an append-only file (chattr +a), which can still take a line.
fn make_private(file: &File, mode: u32) -> std::io::Result<()> {
    if file.metadata()?.permissions().mode() & OTHERS == 0 {
        return Ok(());
    }
    file.set_permissions(Permissions::from_mode(mode))
}

fn open_file(path: &Path) -> Result<File> {
    let open = || {
        if let Some(dir) = path.parent() {
            create_user_dir(dir)?;
            make_private(&File::open(dir)?, DIR_MODE)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(FILE_MODE)
            .open(path)?;
        // A link to /dev/null would lose its mode for the whole machine.
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::other("not a regular file"));
        }
        make_private(&file, FILE_MODE)?;
        Ok::<_, std::io::Error>(file)
    };
    open().with_context(|| format!("could not open {}", path.display()))
}
// --- END FEATURE: audit-log ---

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn entry() -> AuditEntry {
        AuditEntry {
            at: Timestamp::from_second(0).unwrap(),
            context: "kind-k8rs".into(),
            namespace: Some("lab".into()),
            kind: "Deployment".into(),
            name: "web".into(),
            kubectl: "kubectl rollout restart deployment/web -n lab".into(),
            about: None,
            outcome: "done".into(),
        }
    }

    #[test]
    fn a_line_holds_every_field_between_tabs() {
        assert_eq!(
            audit_line(&entry()),
            "1970-01-01T00:00:00Z\tkind-k8rs\tlab\tDeployment\tweb\t\
             kubectl rollout restart deployment/web -n lab\tdone"
        );
        let node = AuditEntry {
            namespace: None,
            ..entry()
        };
        assert_eq!(audit_line(&node).split('\t').nth(2), Some("-"));
    }

    #[test]
    fn what_a_line_is_about_stands_before_the_outcome() {
        let line = audit_line(&AuditEntry {
            about: Some("user \"jane\"\tx\ny".into()),
            ..entry()
        });
        assert!(
            line.ends_with("deployment/web -n lab\tuser \"jane\"xy\tdone"),
            "{line}"
        );
    }

    #[test]
    fn no_field_can_forge_a_line_or_a_column() {
        let bad = "x\n1970\r\ty\u{85}\u{b}\u{c}\u{2028}\u{2029}\u{1b}[2K\u{202e}\u{61c}\0z";
        let fields: [fn(&mut AuditEntry) -> &mut String; 6] = [
            |e| &mut e.context,
            |e| e.namespace.get_or_insert_default(),
            |e| &mut e.kind,
            |e| &mut e.name,
            |e| &mut e.kubectl,
            |e| &mut e.outcome,
        ];
        for (i, field) in fields.into_iter().enumerate() {
            let mut entry = entry();
            *field(&mut entry) = bad.into();
            let line = audit_line(&entry);
            let columns: Vec<&str> = line.split('\t').collect();
            assert_eq!(columns.len(), 7, "{line:?}");
            assert_eq!(columns[i + 1], "x1970y[2Kz");
        }
    }

    #[test]
    fn a_huge_field_is_cut_and_the_outcome_stays() {
        let line = audit_line(&AuditEntry {
            kubectl: "a".repeat(1_000_000),
            ..entry()
        });
        assert!(line.len() < 5000);
        assert!(line.ends_with("…\tdone"));
    }

    #[test]
    fn the_path_is_under_the_state_home_then_home() {
        let path = |xdg: Option<&str>, home: Option<&str>| {
            audit_path(|name| match name {
                "XDG_STATE_HOME" => xdg.map(str::to_owned),
                "HOME" => home.map(str::to_owned),
                _ => None,
            })
        };
        let in_home = Some(PathBuf::from("/h/.local/state/k8rs/audit.log"));
        assert_eq!(
            path(Some("/x"), Some("/h")),
            Some(PathBuf::from("/x/k8rs/audit.log"))
        );
        assert_eq!(path(Some("rel"), Some("/h")), in_home);
        assert_eq!(path(None, Some("/h")), in_home);
        assert_eq!(path(None, None), None);
    }

    fn open_log(path: &Path) -> Result<AuditLog> {
        let log = AuditLog::new(Some(path.to_owned()));
        log.check().map(|()| log)
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn scratch(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("k8rs-audit-{name}-{}", std::process::id()));
        let path = dir.join(AUDIT_FILE);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
        (dir, path)
    }

    #[test]
    fn the_log_is_private_and_only_grows() {
        let (dir, path) = scratch("grow");
        let log = open_log(&path).unwrap();
        assert_eq!((mode(&dir), mode(&path)), (0o700, 0o600));
        log.append(&entry()).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        let again = open_log(&path).unwrap();
        assert_eq!(mode(&path), 0o600, "an older file is made private too");
        again.append(&entry()).unwrap();
        let line = format!("{}\n", audit_line(&entry()));
        assert_eq!(fs::read_to_string(&path).unwrap(), line.repeat(2));

        fs::remove_file(&path).unwrap();
        log.append(&entry()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), line, "after a rotation");
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn an_open_directory_is_made_private_and_a_link_to_a_device_is_refused_untouched() {
        let (dir, path) = scratch("device");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("/dev/null", &path).unwrap();
        let before = mode(Path::new("/dev/null"));
        let err = open_log(&path).err().unwrap();
        assert!(format!("{err:#}").contains("not a regular file"), "{err:#}");
        assert_eq!(mode(Path::new("/dev/null")), before);
        assert_eq!(mode(&dir), 0o700);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn only_a_mode_open_to_others_is_changed() {
        let (dir, path) = scratch("strict");
        open_log(&path).unwrap();
        for (given, want) in [
            (0o600, 0o600),
            (0o700, 0o700),
            (0o640, 0o600),
            (0o604, 0o600),
        ] {
            fs::set_permissions(&path, Permissions::from_mode(given)).unwrap();
            open_log(&path).unwrap();
            assert_eq!(mode(&path), want, "{given:o}");
        }
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_half_written_line_does_not_swallow_the_next_one() {
        let (dir, path) = scratch("half");
        let log = open_log(&path).unwrap();
        fs::write(&path, "half a li").unwrap();
        log.append(&entry()).unwrap();
        log.append(&entry()).unwrap();
        let line = audit_line(&entry());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("half a li\n{line}\n{line}\n")
        );
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_log_that_cannot_be_written_is_an_error_with_its_path() {
        let (dir, path) = scratch("blocked");
        let log = open_log(&path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let err = log.append(&entry()).unwrap_err();
        assert!(err.to_string().contains(path.to_str().unwrap()));
        assert!(open_log(&path).is_err());
        fs::remove_dir(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
