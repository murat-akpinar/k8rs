use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::audit::FILE_MODE;
use crate::k8s::{path_end, tilde};
use crate::theme::{create_user_dir, user_dir};

// --- START FEATURE: marked-contexts ---
// The contexts the user protects, one raw name per line (decision 014). A file that cannot be read
// must never look like a file without marks: every context then counts as marked.
const MARKS_FILE: &str = "marked-contexts";
const MARKS_MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Default)]
pub struct Marks {
    names: BTreeSet<String>,
    // Why the file could not be read, as the picker says it.
    pub unread: Option<String>,
}

impl Marks {
    #[cfg(test)]
    pub fn of(names: &[&str]) -> Self {
        Self {
            names: names.iter().map(|n| (*n).to_owned()).collect(),
            unread: None,
        }
    }

    // The same answer for this context, for the same reason.
    pub fn agree(&self, other: &Self, context: &str) -> bool {
        let state = |marks: &Self| (marks.unread.is_some(), marks.names.contains(context));
        state(self) == state(other)
    }

    pub fn covers(&self, context: &str) -> bool {
        self.unread.is_some() || self.names.contains(context)
    }
}

#[derive(Clone)]
pub struct MarksFile {
    path: Option<PathBuf>,
    shown: String,
}

impl MarksFile {
    pub fn new(xdg: Option<&str>, home: Option<&str>) -> Self {
        let path = user_dir(xdg, home, ".config").map(|dir| dir.join(MARKS_FILE));
        let shown = path.as_ref().map_or_else(
            || MARKS_FILE.to_owned(),
            |p| path_end(&tilde(p, home.map(Path::new))),
        );
        Self { path, shown }
    }

    pub fn read(&self) -> Marks {
        let names = self.located().and_then(read_names);
        match names {
            Ok(names) => Marks {
                names,
                unread: None,
            },
            Err(err) => Marks {
                names: BTreeSet::new(),
                unread: Some(format!(
                    "{} could not be read ({}), so every context counts as protected.",
                    self.shown,
                    reason(&err)
                )),
            },
        }
    }

    // Starts from the file, not from what was read earlier: another k8rs may have marked a context
    // since. The text says why nothing was written.
    // ponytail: no lock, so two k8rs writing within the same moment can lose one mark.
    pub fn change(&self, context: &str, protect: bool) -> (Marks, Option<String>) {
        let before = self.read();
        if before.unread.is_some() {
            return (before, None);
        }
        let mut names = before.names.clone();
        if protect {
            names.insert(context.to_owned());
        } else {
            names.remove(context);
        }
        let written = storable(context)
            .and_then(|()| self.located())
            .and_then(|path| write_names(path, &names));
        match written {
            Ok(()) => (
                Marks {
                    names,
                    unread: None,
                },
                None,
            ),
            Err(err) => {
                let (file, why) = (&self.shown, reason(&err));
                let text = format!("{file} could not be written ({why}), so nothing changed.");
                (before, Some(text))
            }
        }
    }

    fn located(&self) -> io::Result<&Path> {
        let missing = || io::Error::other("HOME is not set");
        self.path.as_deref().ok_or_else(missing)
    }
}

fn storable(context: &str) -> io::Result<()> {
    if context.is_empty() || context.contains(['\n', '\r']) {
        return Err(io::Error::other("the name is empty or has a line break"));
    }
    Ok(())
}

fn is_broken(path: &Path) -> bool {
    path.is_symlink() && !path.exists()
}

fn read_names(path: &Path) -> io::Result<BTreeSet<String>> {
    let meta = match fs::metadata(path) {
        // A link whose target is gone, a mount that is not up, is not "no marks".
        Err(err) if err.kind() == io::ErrorKind::NotFound && !path.ancestors().any(is_broken) => {
            return Ok(BTreeSet::new());
        }
        meta => meta?,
    };
    // Opening a pipe would wait for ever.
    if !meta.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    if meta.len() > MARKS_MAX_BYTES {
        return Err(io::Error::other("too large"));
    }
    let mut text = String::new();
    File::open(path)?
        .take(MARKS_MAX_BYTES)
        .read_to_string(&mut text)?;
    let names = text.lines().filter(|line| !line.is_empty());
    Ok(names.map(str::to_owned).collect())
}

// Through a second file: a full disk must not leave the marks cut short. A link stays a link.
fn write_names(path: &Path, names: &BTreeSet<String>) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        create_user_dir(dir)?;
    }
    let target = if path.is_symlink() {
        path.canonicalize()?
    } else {
        path.to_owned()
    };
    // Private when it is new; who may use one that is there was somebody's choice.
    let old_mode = fs::metadata(&target).map(|old| old.permissions());
    let draft = target.with_extension(format!("{}.new", std::process::id()));
    let text: String = names.iter().map(|name| format!("{name}\n")).collect();
    // Left by a k8rs that was killed. `create_new` follows no link, and the mode counts.
    let _ = fs::remove_file(&draft);
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(&draft)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            if let Ok(mode) = old_mode {
                file.set_permissions(mode)?;
            }
            file.sync_all()
        })
        .and_then(|()| fs::rename(&draft, &target));
    if written.is_err() {
        let _ = fs::remove_file(&draft);
    }
    written
}

// "Permission denied (os error 13)" inside a sentence is "permission denied".
fn reason(err: &io::Error) -> String {
    let text = err.to_string();
    let text = text.split(" (os error").next().unwrap_or_default();
    if err.raw_os_error().is_none() {
        return text.to_owned();
    }
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_ascii_lowercase());
    first.into_iter().chain(chars).collect()
}
// --- END FEATURE: marked-contexts ---

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("k8rs-marks-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self) -> MarksFile {
            MarksFile::new(self.0.to_str(), None)
        }

        fn path(&self) -> PathBuf {
            self.0.join("k8rs").join(MARKS_FILE)
        }

        fn write(&self, bytes: &[u8]) {
            fs::create_dir_all(self.0.join("k8rs")).unwrap();
            fs::write(self.path(), bytes).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_mark_survives_a_restart_and_can_be_removed() {
        let dir = Scratch::new("restart");
        assert!(!dir.file().read().covers("prod"));
        let (marks, error) = dir.file().change("prod", true);
        assert!(marks.covers("prod") && !marks.covers("dev") && error.is_none());
        dir.file().change("a b\x1b", true);
        assert_eq!(fs::read_to_string(dir.path()).unwrap(), "a b\x1b\nprod\n");
        let restarted = dir.file().read();
        assert!(restarted.covers("prod") && restarted.covers("a b\x1b"));
        assert!(!restarted.covers("PROD"));
        let (marks, error) = dir.file().change("prod", false);
        assert!(!marks.covers("prod") && marks.covers("a b\x1b") && error.is_none());
        assert!(!dir.file().read().covers("prod"));
        assert_eq!(fs::read_dir(dir.0.join("k8rs")).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_cannot_be_read_marks_every_context_and_is_not_overwritten() {
        let dir = Scratch::new("broken");
        for bad in [
            b"prod\n\xff\n".to_vec(),
            vec![b'a'; 1 + MARKS_MAX_BYTES as usize],
        ] {
            dir.write(&bad);
            let marks = dir.file().read();
            assert!(marks.covers("prod") && marks.covers("dev"));
            let text = marks.unread.unwrap();
            assert!(text.contains("marked-contexts could not be read ("));
            assert!(text.ends_with("), so every context counts as protected."));
            let (marks, _) = dir.file().change("prod", false);
            assert!(marks.unread.is_some() && marks.covers("prod"));
            assert!(fs::read(dir.path()).unwrap() == bad);
        }
        fs::remove_file(dir.path()).unwrap();
        fs::create_dir(dir.path()).unwrap();
        assert!(dir.file().read().covers("dev"));
        fs::remove_dir(dir.path()).unwrap();
        symlink(dir.0.join("gone"), dir.path()).unwrap();
        assert!(dir.file().read().covers("dev"));
        assert!(MarksFile::new(None, None).read().covers("dev"));
    }

    #[test]
    fn a_linked_directory_whose_target_is_gone_is_not_a_file_without_marks() {
        let dir = Scratch::new("unmounted");
        assert!(!dir.file().read().covers("prod"));
        symlink(dir.0.join("mnt"), dir.0.join("k8rs")).unwrap();
        assert!(dir.file().read().covers("prod"));
        fs::create_dir(dir.0.join("mnt")).unwrap();
        assert!(!dir.file().read().covers("prod"));
        assert!(dir.file().change("prod", true).0.covers("prod"));
        assert!(dir.file().read().covers("prod"));
    }

    #[test]
    fn a_mark_that_cannot_be_written_says_why_and_changes_nothing() {
        let dir = Scratch::new("unwritable");
        dir.write(b"prod\n");
        let folder = dir.0.join("k8rs");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
        let (marks, error) = dir.file().change("prod", false);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(marks.covers("prod"));
        let error = error.unwrap();
        assert!(
            error.ends_with("could not be written (permission denied), so nothing changed."),
            "{error}"
        );
        for name in ["", "a\nprod", "a\r"] {
            let (marks, error) = dir.file().change(name, true);
            assert!(!marks.covers(name) && error.is_some());
        }
        assert_eq!(fs::read_to_string(dir.path()).unwrap(), "prod\n");
    }

    #[test]
    fn a_change_keeps_what_another_k8rs_wrote_and_a_linked_file_stays_a_link() {
        let dir = Scratch::new("shared");
        dir.write(b"");
        let real = dir.0.join("dotfiles");
        fs::write(&real, "one\r\n\ntwo").unwrap();
        fs::remove_file(dir.path()).unwrap();
        symlink(&real, dir.path()).unwrap();
        let (marks, error) = dir.file().change("three", true);
        assert!(error.is_none());
        assert!(["one", "two", "three"].iter().all(|n| marks.covers(n)));
        assert!(dir.path().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "one\nthree\ntwo\n");
    }

    #[test]
    fn the_file_is_shown_under_the_home_directory() {
        let marks = MarksFile::new(None, Some("/h"));
        assert_eq!(marks.shown, "~/.config/k8rs/marked-contexts");
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_new_file_and_its_directory_are_private() {
        let dir = Scratch::new("mode");
        assert_eq!(dir.file().change("prod", true).1, None);
        let modes = (mode(&dir.path()), mode(&dir.0.join("k8rs")));
        assert_eq!(modes, (0o600, 0o700));
    }

    // A team can share it through a link to the file or to the directory.
    #[test]
    fn a_change_keeps_the_mode_the_file_had() {
        for linked in ["nothing", "file", "directory"] {
            for was in [0o600, 0o640, 0o644, 0o664] {
                let dir = Scratch::new(&format!("keeps-{linked}-{was:o}"));
                dir.write(b"prod\n");
                let (own, team) = (dir.0.join("k8rs"), dir.0.join("team"));
                if linked == "file" {
                    fs::rename(dir.path(), &team).unwrap();
                    symlink(&team, dir.path()).unwrap();
                } else if linked == "directory" {
                    fs::rename(&own, &team).unwrap();
                    symlink(&team, &own).unwrap();
                }
                set_mode(&dir.path(), was);
                assert_eq!(dir.file().change("dev", true).1, None);
                assert_eq!(mode(&dir.path()), was, "{was:o}, linked: {linked}");
            }
        }
    }

    #[test]
    fn a_draft_that_was_left_behind_is_not_written_through() {
        let dir = Scratch::new("draft");
        dir.write(b"");
        let other = dir.0.join("other");
        fs::write(&other, "kept").unwrap();
        let draft = dir
            .path()
            .with_extension(format!("{}.new", std::process::id()));
        symlink(&other, &draft).unwrap();
        assert_eq!(dir.file().change("prod", true).1, None);
        assert_eq!(fs::read_to_string(&other).unwrap(), "kept");
        assert!(!dir.path().is_symlink() && dir.file().read().covers("prod"));
    }
}
