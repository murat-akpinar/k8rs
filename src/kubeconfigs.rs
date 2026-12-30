use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::audit::told_name;
use crate::k8s::{hides_something, path_end, tilde};
use crate::marks::{NamesFile, reason};
use crate::theme::user_dir;

// --- START FEATURE: added-files ---
// The kubeconfig files the user added, one absolute path per line (decision 026). Only the path is
// kept, never anything of a file.
const LIST_FILE: &str = "kubeconfigs";
const MAX_FILES: usize = 50;
const MAX_PATH_CHARS: usize = 400;
// Follows the path in a sentence, as the reasons of `read_added` do.
const UNUSABLE: &str = "is not a path that k8rs can use";

// Ends the problem of a list that could not be read; of no use where nothing is listed.
pub const NONE_LISTED: &str = ", so no added file is listed.";

#[derive(Debug, PartialEq)]
pub struct AddedFile {
    pub path: PathBuf,
    // Why the line itself is of no use.
    pub problem: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Added {
    pub files: Vec<AddedFile>,
    // Of the list: it could not be read, and then there are no files, or it is too long.
    pub problem: Option<String>,
}

pub struct AddedFiles {
    list: NamesFile,
}

impl AddedFiles {
    pub fn new(xdg: Option<&str>, home: Option<&str>) -> Self {
        let dir = user_dir(xdg, home, ".config");
        Self {
            list: NamesFile::new(dir.as_deref(), LIST_FILE, home),
        }
    }

    pub fn read(&self) -> Added {
        let shown = &self.list.shown;
        let lines = match self.list.names() {
            Ok(lines) => lines,
            Err(err) => {
                let why = reason(&err);
                let text = format!("{shown} could not be read ({why}){NONE_LISTED}");
                return Added {
                    files: Vec::new(),
                    problem: Some(text),
                };
            }
        };
        // One spelling of each path: `Path` takes `/c//a` for `/c/a`, the exceptions of `Marks` do not.
        let one_spelling = |line: String| Path::new(&line).components().collect::<PathBuf>();
        let lines: BTreeSet<PathBuf> = lines.into_iter().map(one_spelling).collect();
        let is_long = lines.len() > MAX_FILES;
        let problem =
            is_long.then(|| format!("Only the first {MAX_FILES} files of {shown} are read."));
        let mut lines = lines.into_iter();
        let mut files: Vec<PathBuf> = lines.by_ref().take(MAX_FILES).collect();
        // One more for `is_suspect`, which must not miss it; it is no path, so it is never read.
        files.extend(lines.find(|path| is_no_path(path)));
        let files = files.into_iter().map(|path| AddedFile {
            problem: (!is_usable(&path)).then(|| UNUSABLE.to_owned()),
            path,
        });
        Added {
            files: files.collect(),
            problem,
        }
    }

    // Starts from the whole file, not from what was read earlier or is shown of it. The text says why
    // nothing was written.
    // ponytail: no lock, as in `MarksFile::change`.
    pub fn remove(&self, path: &Path) -> Option<String> {
        let failed = |what, err| {
            let (shown, why) = (&self.list.shown, reason(&err));
            format!("{shown} could not be {what} ({why}), so nothing changed.")
        };
        let mut lines = match self.list.names() {
            Ok(lines) => lines,
            Err(err) => return Some(failed("read", err)),
        };
        let before = lines.len();
        // `Path` takes every spelling of `read` for the same.
        lines.retain(|line| Path::new(line) != path);
        if lines.len() == before {
            return None;
        }
        let written = self.list.write(&lines);
        written.err().map(|err| failed("written", err))
    }
}

// Whether a path may be read, and stand in a command: it means the same file wherever it is used, and
// reads as no other one.
pub fn is_usable(path: &Path) -> bool {
    let fits = |text: &str| text.chars().count() <= MAX_PATH_CHARS && !hides_something(text);
    path.is_absolute() && path.to_str().is_some_and(fits)
}

// A kubeconfig or a key was perhaps written into the list. A line of a key can start with `/` too, so
// then no line that leads to no contexts is shown.
pub fn is_suspect<'a>(mut paths: impl Iterator<Item = &'a PathBuf>) -> bool {
    paths.any(|path| is_no_path(path))
}

fn is_no_path(path: &Path) -> bool {
    !path.is_absolute() && !path.starts_with("~")
}

pub fn shown_file(file: &Path) -> String {
    path_end(&tilde(file, std::env::home_dir().as_deref()))
}

// What hides something is written out.
pub fn told_file(file: &Path) -> String {
    let raw = file.display().to_string();
    match hides_something(&raw) {
        true => path_end(&told_name(&raw)),
        false => shown_file(file),
    }
}
// --- END FEATURE: added-files ---

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("k8rs-files-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("k8rs")).unwrap();
            Self(dir)
        }

        fn list(&self) -> PathBuf {
            self.0.join("k8rs/kubeconfigs")
        }

        fn read(&self, list: &[u8]) -> Added {
            fs::write(self.list(), list).unwrap();
            AddedFiles::new(self.0.to_str(), None).read()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn paths(added: &Added) -> Vec<&str> {
        let files = added.files.iter();
        files.filter_map(|f| f.path.to_str()).collect()
    }

    #[test]
    fn the_files_come_by_path_and_a_list_that_is_not_there_is_empty() {
        let dir = Scratch::new("sorted");
        let none = AddedFiles::new(dir.0.to_str(), None).read();
        assert_eq!(none, Added::default());
        let added = dir.read(b"/c/b.yaml\n\n/c/a b.yaml\r\n/a/z.yaml");
        assert_eq!(paths(&added), ["/a/z.yaml", "/c/a b.yaml", "/c/b.yaml"]);
        assert!(added.files.iter().all(|f| f.problem.is_none()));
        assert_eq!(added.problem, None);
    }

    // `Path` takes them for equal and the exceptions of `Marks` do not.
    #[test]
    fn one_path_in_several_spellings_is_one_file() {
        let dir = Scratch::new("spellings");
        let added = dir.read(b"/c//a.yaml\n/c/./a.yaml\n/c/a.yaml\n/c/a.yaml/\n//c/b.yaml\n");
        assert_eq!(paths(&added), ["/c/a.yaml", "/c/b.yaml"]);
    }

    #[test]
    fn a_line_that_is_no_usable_path_says_so_and_leaves_the_others() {
        let dir = Scratch::new("lines");
        let longest = format!("/{}", "x".repeat(399));
        let bad = [
            format!("/{}", "x".repeat(400)),
            "clusters/a.yaml".to_owned(),
            "~/a.yaml".to_owned(),
            "/c/a\u{200b}.yaml".to_owned(),
            "/c/a.yaml ".to_owned(),
            "/c/a\x1b[2J.yaml".to_owned(),
            "/c/a.yaml\tdev".to_owned(),
        ];
        let added = dir.read(format!("{longest}\n{}\n/c/ş.yaml\n", bad.join("\n")).as_bytes());
        assert_eq!(added.files.len(), 9);
        for file in &added.files {
            let path = file.path.to_str().unwrap();
            let expected = bad
                .iter()
                .any(|b| b == path)
                .then_some("is not a path that k8rs can use");
            assert_eq!(file.problem.as_deref(), expected, "{path:?}");
        }
    }

    #[test]
    fn of_a_long_list_the_first_50_are_read_and_that_is_said() {
        let dir = Scratch::new("long");
        let lines = |n: usize| {
            let lines = (0..n).rev().map(|i| format!("/c/{i:02}.yaml\n"));
            lines.collect::<String>()
        };
        let added = dir.read(lines(50).as_bytes());
        assert_eq!((added.files.len(), added.problem), (50, None));
        let added = dir.read(lines(51).as_bytes());
        assert_eq!(added.files.len(), 50);
        assert_eq!(paths(&added)[49], "/c/49.yaml");
        let text = added.problem.unwrap();
        assert!(text.starts_with("Only the first 50 files of "), "{text}");
        assert!(text.ends_with("/k8rs/kubeconfigs are read."), "{text}");
    }

    // Also what is past the first 50, and what is no path.
    #[test]
    fn a_file_is_taken_off_the_whole_list_and_the_mode_stays() {
        let dir = Scratch::new("remove");
        let mut lines: Vec<String> = (0..50).map(|i| format!("/c/{i:02}.yaml")).collect();
        lines.push("not a path".to_owned());
        fs::write(dir.list(), lines.join("\n")).unwrap();
        fs::set_permissions(dir.list(), fs::Permissions::from_mode(0o640)).unwrap();
        let files = AddedFiles::new(dir.0.to_str(), None);
        assert_eq!(files.remove(Path::new("/c/07.yaml")), None);
        lines.remove(7);
        let left = fs::read_to_string(dir.list()).unwrap();
        assert_eq!(left.lines().collect::<Vec<_>>(), lines);
        let mode = fs::metadata(dir.list()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        assert_eq!(files.remove(Path::new("not a path")), None);
        assert_eq!(files.read().files.len(), 49);
    }

    #[test]
    fn every_spelling_of_the_path_goes_and_no_other_path() {
        let dir = Scratch::new("remove-spellings");
        let list = "/c//a.yaml\n/c/./a.yaml\n/c/a.yaml\r\n/c/a.yaml/\n/c/a.yaml.old\n/c/a\n/c/x/../a.yaml\n";
        fs::write(dir.list(), list).unwrap();
        let files = AddedFiles::new(dir.0.to_str(), None);
        assert_eq!(files.remove(Path::new("/c/a.yaml")), None);
        let left = fs::read_to_string(dir.list()).unwrap();
        assert_eq!(left, "/c/a\n/c/a.yaml.old\n/c/x/../a.yaml\n");
    }

    #[test]
    fn a_list_that_has_not_got_the_file_is_not_written() {
        let dir = Scratch::new("remove-none");
        let files = AddedFiles::new(dir.0.to_str(), None);
        assert_eq!(files.remove(Path::new("/c/a.yaml")), None);
        assert!(!dir.list().exists());
        fs::write(dir.list(), "/c/b.yaml\r\n").unwrap();
        assert_eq!(files.remove(Path::new("/c/a.yaml")), None);
        assert_eq!(fs::read(dir.list()).unwrap(), b"/c/b.yaml\r\n");
    }

    #[test]
    fn a_list_that_cannot_be_changed_says_why_and_stays() {
        let dir = Scratch::new("remove-closed");
        let files = AddedFiles::new(dir.0.to_str(), None);
        let path = Path::new("/c/a.yaml");
        fs::write(dir.list(), b"/c/a.yaml\n\xff\n").unwrap();
        let text = files.remove(path).expect("not text");
        assert!(
            text.contains("/k8rs/kubeconfigs could not be read ("),
            "{text}"
        );
        assert!(text.ends_with("), so nothing changed."), "{text}");
        assert_eq!(fs::read(dir.list()).unwrap(), b"/c/a.yaml\n\xff\n");

        fs::write(dir.list(), "/c/a.yaml\n").unwrap();
        let folder = dir.0.join("k8rs");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
        let text = files.remove(path);
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        let text = text.expect("a closed directory");
        let end = "/k8rs/kubeconfigs could not be written (permission denied), so nothing changed.";
        assert!(text.ends_with(end), "{text}");
        assert_eq!(fs::read_to_string(dir.list()).unwrap(), "/c/a.yaml\n");
    }

    // Without it, a line of a key that starts with `/` would read as a missing file.
    #[test]
    fn a_long_list_keeps_a_line_that_shows_it_may_hold_a_secret() {
        let dir = Scratch::new("long-key");
        let lines = (0..50).map(|i| format!("/c/{i:02}.yaml\n"));
        let list = lines.collect::<String>() + "/MadeUpKeyLine\nMadeUpKeyLine\nMadeUpKeyEnd\n";
        let added = dir.read(list.as_bytes());
        assert!(is_suspect(added.files.iter().map(|f| &f.path)));
        assert_eq!(added.files.len(), 51);
        assert!(added.files[50].problem.is_some());
        assert!(added.problem.is_some());
    }

    #[test]
    fn a_list_that_cannot_be_read_says_why_and_has_no_files() {
        let dir = Scratch::new("closed");
        let not_text = dir.read(b"/c/a.yaml\n\xff\n");
        assert!(not_text.files.is_empty());
        let text = not_text.problem.unwrap();
        assert!(
            text.contains("/k8rs/kubeconfigs could not be read ("),
            "{text}"
        );
        assert!(text.ends_with("), so no added file is listed."), "{text}");

        fs::set_permissions(dir.list(), fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(dir.list()).is_err() {
            let closed = AddedFiles::new(dir.0.to_str(), None).read();
            let text = closed.problem.unwrap();
            let end = "could not be read (permission denied), so no added file is listed.";
            assert!(closed.files.is_empty() && text.ends_with(end), "{text}");
        }
    }
}
