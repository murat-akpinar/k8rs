use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::audit::FILE_MODE;
use crate::k8s::{ContextId, path_end, tilde};
use crate::kubeconfigs::NOT_ADDED;
use crate::theme::{create_user_dir, user_dir};

// --- START FEATURE: marked-contexts ---
// The contexts the user protects, one raw name per line (decision 014), and those of added files that
// are not protected, `<path><tab><name>` (decision 026). A file that cannot be read must never look
// like an empty one: every context then counts as protected.
const MARKS_FILE: &str = "marked-contexts";
const EXCEPTIONS_FILE: &str = "unprotected-contexts";
const MARKS_MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Default)]
pub struct Marks {
    names: BTreeSet<String>,
    exceptions: BTreeSet<String>,
    // Why one of the files could not be read, as the picker says it.
    pub unread: Option<String>,
    // The file of the names, for the screen.
    pub file: String,
}

impl Marks {
    #[cfg(test)]
    pub fn of(names: &[&str]) -> Self {
        Self {
            names: names.iter().map(|n| (*n).to_owned()).collect(),
            file: "~/.config/k8rs/marked-contexts".to_owned(),
            ..Self::default()
        }
    }

    // The same answer for this context, for the same reason.
    pub fn agree(&self, other: &Self, context: &ContextId) -> bool {
        let state = |marks: &Self| {
            let unread = marks.unread.is_some();
            (unread, marks.by_name(context), marks.excepts(context))
        };
        state(self) == state(other)
    }

    pub fn covers(&self, context: impl Into<ContextId>) -> bool {
        let context = context.into();
        self.unread.is_some()
            || self.by_name(&context)
            || (context.file.is_some() && !self.excepts(&context))
    }

    pub fn by_name(&self, context: &ContextId) -> bool {
        self.names.contains(&context.name)
    }

    // An added file has an exception for this name, which counts again without the name mark.
    pub fn opened_in_a_file(&self, name: &str) -> bool {
        let mut names = self.exceptions.iter().filter_map(|l| l.split_once('\t'));
        names.any(|(_, excepted)| excepted == name)
    }

    fn excepts(&self, context: &ContextId) -> bool {
        let file = context.file.as_deref();
        let line = file.and_then(|file| exception(file, &context.name).ok());
        line.is_some_and(|line| self.exceptions.contains(&line))
    }
}

// The first tab ends the path, so a path with one could stand for another file.
fn exception(file: &Path, name: &str) -> io::Result<String> {
    let file = file
        .to_str()
        .filter(|file| !file.contains(['\t', '\n', '\r']));
    let unfit = || io::Error::other("the path has a tab or a line break, or is not UTF-8");
    Ok(format!("{}\t{name}", file.ok_or_else(unfit)?))
}

#[derive(Clone)]
pub(crate) struct NamesFile {
    path: Option<PathBuf>,
    pub(crate) shown: String,
}

impl NamesFile {
    pub(crate) fn new(dir: Option<&Path>, name: &str, home: Option<&str>) -> Self {
        let path = dir.map(|dir| dir.join(name));
        let shown = path.as_ref().map_or_else(
            || name.to_owned(),
            |p| path_end(&tilde(p, home.map(Path::new))),
        );
        Self { path, shown }
    }

    pub(crate) fn refused(&self, what: &str, err: &io::Error, so: &str) -> String {
        format!("{} could not be {what} ({}), {so}", self.shown, reason(err))
    }

    fn located(&self) -> io::Result<&Path> {
        let missing = || io::Error::other("HOME is not set");
        self.path.as_deref().ok_or_else(missing)
    }

    pub(crate) fn names(&self) -> io::Result<BTreeSet<String>> {
        self.located().and_then(read_names)
    }

    pub(crate) fn write(&self, names: &BTreeSet<String>) -> io::Result<()> {
        write_names(self.located()?, names)
    }

    fn read(&self) -> Result<BTreeSet<String>, String> {
        self.names().map_err(|err| {
            format!(
                "{} could not be read ({}), so every context counts as protected.",
                self.shown,
                reason(&err)
            )
        })
    }
}

#[derive(Clone)]
pub struct MarksFile {
    marked: NamesFile,
    excepted: NamesFile,
}

impl MarksFile {
    pub fn new(xdg: Option<&str>, home: Option<&str>) -> Self {
        let dir = user_dir(xdg, home, ".config");
        let file = |name| NamesFile::new(dir.as_deref(), name, home);
        Self {
            marked: file(MARKS_FILE),
            excepted: file(EXCEPTIONS_FILE),
        }
    }

    pub fn read(&self) -> Marks {
        let read = self.marked.read();
        let read = read.and_then(|names| Ok((names, self.excepted.read()?)));
        let (sets, unread) = match read {
            Ok(sets) => (sets, None),
            Err(text) => (Default::default(), Some(text)),
        };
        Marks {
            names: sets.0,
            exceptions: sets.1,
            unread,
            file: self.marked.shown.clone(),
        }
    }

    // For a file or directory that is about to be added: what was opened at its path, or under it,
    // before stays closed. The text
    // says why it was not done, and then the file must not be added (decision 026).
    pub fn drop_exceptions(&self, path: &Path) -> Option<String> {
        let refused = |what, err| Some(self.excepted.refused(what, &err, NOT_ADDED));
        let mut lines = match self.excepted.names() {
            Ok(lines) => lines,
            Err(err) => return refused("read", err),
        };
        let before = lines.len();
        // By whole parts of the path, whatever their spelling.
        let of_path = |line: &String| {
            line.split_once('\t')
                .is_some_and(|(p, _)| Path::new(p).starts_with(path))
        };
        lines.retain(|line| !of_path(line));
        if lines.len() == before {
            return None;
        }
        let written = self.excepted.write(&lines);
        written.err().and_then(|err| refused("written", err))
    }

    // Starts from the files, not from what was read earlier: another k8rs may have marked a context
    // since. The text says why nothing was written.
    // ponytail: no lock, so two k8rs writing within the same moment can lose one mark.
    pub fn change(&self, context: impl Into<ContextId>, protect: bool) -> (Marks, Option<String>) {
        let context = context.into();
        let before = self.read();
        if before.unread.is_some() {
            return (before, None);
        }
        let mut after = before.clone();
        // A line protects in the one file and does the opposite in the other.
        let (file, lines, line, listed) = match &context.file {
            None => (
                &self.marked,
                &mut after.names,
                Ok(context.name.clone()),
                protect,
            ),
            Some(path) => {
                // Marked since the question was asked: the exception would open it later, unasked.
                let marked = !protect && before.by_name(&context);
                let line = if marked {
                    Err(io::Error::other("the name itself is protected"))
                } else {
                    exception(path, &context.name)
                };
                (&self.excepted, &mut after.exceptions, line, !protect)
            }
        };
        let written = storable(&context.name).and(line).and_then(|line| {
            if listed {
                lines.insert(line);
            } else {
                lines.remove(&line);
            }
            file.write(lines)
        });
        match written {
            Ok(()) => (after, None),
            Err(err) => {
                let text = file.refused("written", &err, "so nothing changed.");
                (before, Some(text))
            }
        }
    }
}

fn storable(context: &str) -> io::Result<()> {
    if context.is_empty() || context.contains(['\n', '\r']) {
        return Err(io::Error::other("the name is empty or has a line break"));
    }
    Ok(())
}

// A link whose target is gone, a mount that is not up, is not a missing file.
pub fn is_behind_broken_link(path: &Path) -> bool {
    let is_broken = |path: &Path| path.is_symlink() && !path.exists();
    path.ancestors().any(is_broken)
}

fn read_names(path: &Path) -> io::Result<BTreeSet<String>> {
    let meta = match fs::metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound && !is_behind_broken_link(path) => {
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
pub(crate) fn reason(err: &io::Error) -> String {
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
        assert!(["one", "two", "three"].iter().all(|n| marks.covers(*n)));
        assert!(dir.path().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "one\nthree\ntwo\n");
    }

    #[test]
    fn the_file_is_shown_under_the_home_directory() {
        let marks = MarksFile::new(None, Some("/h"));
        assert_eq!(marks.marked.shown, "~/.config/k8rs/marked-contexts");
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

    fn added(file: &str, name: &str) -> ContextId {
        ContextId {
            file: Some(file.into()),
            name: name.into(),
        }
    }

    #[test]
    fn a_context_of_an_added_file_starts_protected_and_is_opened_alone() {
        let dir = Scratch::new("added");
        let (a, b) = (added("/c/a.yaml", "dev"), added("/c/b.yaml", "dev"));
        assert!(dir.file().read().covers(&a) && !dir.file().read().covers("dev"));
        let (marks, error) = dir.file().change(&a, false);
        assert_eq!(error, None);
        for marks in [marks, dir.file().read()] {
            assert!(!marks.covers(&a) && marks.covers(&b) && !marks.covers("dev"));
            assert!(marks.covers(added("/c/a.yaml", "came later")));
        }
        assert!(!dir.path().exists());
        let opened = dir.0.join("k8rs/unprotected-contexts");
        assert_eq!(fs::read_to_string(&opened).unwrap(), "/c/a.yaml\tdev\n");
        assert_eq!(mode(&opened), 0o600);
        let (marks, error) = dir.file().change(&a, true);
        assert!(marks.covers(&a) && error.is_none());
        assert!(dir.file().read().covers(&a) && !dir.path().exists());
        assert_eq!(fs::read_to_string(&opened).unwrap(), "");
    }

    #[test]
    fn a_name_mark_covers_that_name_in_every_file_also_one_that_was_opened() {
        let dir = Scratch::new("both");
        let a = added("/c/a.yaml", "dev");
        dir.file().change(&a, false);
        let (marks, _) = dir.file().change("dev", true);
        assert!(marks.covers("dev") && marks.covers(&a) && marks.by_name(&a));
        assert_eq!(fs::read_to_string(dir.path()).unwrap(), "dev\n");
        let (marks, _) = dir.file().change("dev", false);
        assert!(!marks.covers("dev") && !marks.covers(&a) && !marks.by_name(&a));
        assert!(marks.covers(added("/c/b.yaml", "dev")));
    }

    // Marked by another k8rs while the prompt was open: the exception would open it later, unasked.
    #[test]
    fn a_name_that_was_marked_meanwhile_gets_no_exception() {
        let dir = Scratch::new("marked-meanwhile");
        let a = added("/c/a.yaml", "dev");
        dir.file().change("dev", true);
        let (marks, error) = dir.file().change(&a, false);
        assert!(marks.covers(&a));
        let error = error.unwrap_or_default();
        assert!(
            error.ends_with(
                "unprotected-contexts could not be written (the name itself is protected), so nothing changed."
            ),
            "{error}"
        );
        assert!(dir.file().change("dev", false).0.covers(&a));
    }

    #[test]
    fn exceptions_that_cannot_be_read_protect_every_context() {
        let dir = Scratch::new("unread-exceptions");
        dir.write(b"");
        let opened = dir.0.join("k8rs/unprotected-contexts");
        fs::write(&opened, b"/c/a.yaml\tdev\n\xff\n").unwrap();
        let marks = dir.file().read();
        assert!(marks.covers("dev") && marks.covers(added("/c/a.yaml", "dev")));
        let text = marks.unread.unwrap();
        assert!(
            text.contains("unprotected-contexts could not be read ("),
            "{text}"
        );
        let (marks, _) = dir.file().change(added("/c/a.yaml", "x"), false);
        assert!(marks.unread.is_some());
        assert_eq!(fs::read(&opened).unwrap(), b"/c/a.yaml\tdev\n\xff\n");
    }

    #[test]
    fn an_exception_that_would_open_another_context_is_refused() {
        let dir = Scratch::new("exception-names");
        for (file, name) in [
            ("/c/a.yaml", "x\n/c/b.yaml\tdev"),
            ("/c/a.yaml", "dev\r"),
            ("/c/a.yaml", ""),
            ("/c/a\tb.yaml", "dev"),
            ("/c/a\nb.yaml", "dev"),
        ] {
            let context = added(file, name);
            let (marks, error) = dir.file().change(&context, false);
            assert!(marks.covers(&context), "{context:?}");
            let error = error.unwrap_or_default();
            assert!(
                error.contains("unprotected-contexts could not be written ("),
                "{error}"
            );
            assert!(dir.file().read().covers(added("/c/b.yaml", "dev")));
        }
        // The first tab ends the path, so a name may hold one.
        let tab = added("/c/a.yaml", "a\tb");
        assert!(!dir.file().change(&tab, false).0.covers(&tab));
        assert!(dir.file().read().covers(added("/c/a.yaml\ta", "b")));
    }

    #[test]
    fn marks_agree_only_when_the_exception_is_the_same_too() {
        let dir = Scratch::new("agree");
        let a = added("/c/a.yaml", "dev");
        let before = dir.file().read();
        let (after, _) = dir.file().change(&a, false);
        assert!(!before.agree(&after, &a) && after.agree(&after, &a));
        assert!(before.agree(&after, &added("/c/b.yaml", "dev")));
        assert!(before.agree(&after, &"dev".into()));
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

    #[test]
    fn the_exceptions_of_one_file_go_in_every_spelling_and_the_others_stay() {
        let dir = Scratch::new("drop-exceptions");
        assert_eq!(dir.file().drop_exceptions(Path::new("/c/a.yaml")), None);
        let path = dir.0.join("k8rs").join(EXCEPTIONS_FILE);
        assert!(!path.exists(), "nothing to write");
        dir.write(b"prod\n");
        let lines = "/c//a.yaml\tdev\n/c/a.yaml\tdev\n/c/a.yaml\tprod\n/c/a.yaml.old\tdev\n/c/b.yaml\tdev\n";
        fs::write(&path, lines).unwrap();
        assert_eq!(dir.file().drop_exceptions(Path::new("/c/a.yaml")), None);
        let left = fs::read_to_string(&path).unwrap();
        assert_eq!(left, "/c/a.yaml.old\tdev\n/c/b.yaml\tdev\n");
        assert_eq!(fs::read(dir.path()).unwrap(), b"prod\n");
    }

    #[test]
    fn exceptions_that_cannot_be_dropped_say_why() {
        let dir = Scratch::new("keep-exceptions");
        dir.write(b"");
        let path = dir.0.join("k8rs").join(EXCEPTIONS_FILE);
        fs::write(&path, b"\xff").unwrap();
        let text = dir.file().drop_exceptions(Path::new("/c/a.yaml"));
        let text = text.expect("not text");
        assert!(
            text.contains("/k8rs/unprotected-contexts could not be read ("),
            "{text}"
        );
        assert!(text.ends_with("), so the file was not added."), "{text}");
    }

    #[test]
    fn the_exceptions_of_every_file_under_a_directory_go_and_those_beside_it_stay() {
        let dir = Scratch::new("drop-directory");
        let path = dir.0.join("k8rs").join(EXCEPTIONS_FILE);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "/c/d/a\tdev\n/c/d//b\tdev\n/c/dd/a\tdev\n/c/d.a\tdev\n",
        )
        .unwrap();
        assert_eq!(dir.file().drop_exceptions(Path::new("/c/d")), None);
        let left = fs::read_to_string(&path).unwrap();
        assert_eq!(left, "/c/d.a\tdev\n/c/dd/a\tdev\n");
    }
}
