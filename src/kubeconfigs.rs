use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use crate::audit::name_on_screen;
use crate::k8s::{hides_something, path_end, tilde};
use crate::marks::{NamesFile, reason};
use crate::theme::user_dir;

// --- START FEATURE: added-files ---
// The kubeconfig files and directories the user added, one absolute path per line (decisions 026 and
// 034). Only the path is kept, never anything of a file. A directory ends in `/`: adding it asks
// nothing, so its line accepts no file, not even one that stands in its place later.
const LIST_FILE: &str = "kubeconfigs";
const MAX_FILES: usize = 50;
pub const MAX_PATH_CHARS: usize = 400;
// Follows the path in a sentence, as the reasons of `read_added` do.
const UNUSABLE: &str = "is not a path that k8rs can use";

// Ends the problem of a list that could not be read; of no use where nothing is listed.
pub const NOT_ADDED: &str = "so the file was not added.";
pub const NONE_LISTED: &str = ", so no added file is listed.";
// Of the found files; the list itself is well.
pub const FOUND_CUT: &str =
    "Only the first 200 files of ~/.kube and the added directories are looked at.";

#[derive(Clone, Debug, PartialEq)]
pub struct AddedFile {
    pub path: PathBuf,
    // Why the line itself is of no use.
    pub problem: Option<String>,
    // The line of the list it comes from: itself or its directory; `None` for a file that only lies
    // in `~/.kube`.
    pub listed: Option<PathBuf>,
    // It is on the list and lies in `~/.kube` or a directory of the list too, so without its line it
    // stays a row.
    pub found_too: bool,
    // The line is a directory; on a row, which then says why none of its files is one.
    pub is_dir: bool,
}

impl AddedFile {
    // Nobody said yes to it (decision 034).
    pub fn is_found(&self) -> bool {
        self.listed.as_ref() != Some(&self.path)
    }

    // It comes from this line of the list.
    pub fn is_of(&self, line: &Path) -> bool {
        self.listed.as_deref() == Some(line)
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Added {
    pub files: Vec<AddedFile>,
    // Of the list: it could not be read, and then there are no files, or it is too long.
    pub problem: Option<String>,
}

#[derive(Clone)]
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
        let mut spelled: BTreeMap<PathBuf, bool> = BTreeMap::new();
        for line in &lines {
            let is_dir = spelled.entry(one_spelling(line)).or_insert(true);
            *is_dir &= says_dir(line);
        }
        let lines = spelled;
        let is_long = lines.len() > MAX_FILES;
        let problem =
            is_long.then(|| format!("Only the first {MAX_FILES} files of {shown} are read."));
        let mut lines = lines.into_iter();
        let mut files: Vec<(PathBuf, bool)> = lines.by_ref().take(MAX_FILES).collect();
        // One more for `is_suspect`, which must not miss it; it is no path, so it is never read.
        files.extend(lines.find(|(path, _)| is_no_path(path)));
        let files = files.into_iter().map(|(path, is_dir)| AddedFile {
            problem: problem_of(&path),
            listed: Some(path.clone()),
            found_too: false,
            is_dir,
            path,
        });
        Added {
            files: files.collect(),
            problem,
        }
    }

    // The whole list, one spelling of each path; the text says why nothing can be added to it.
    pub fn paths(&self) -> Result<BTreeSet<PathBuf>, String> {
        let lines = self.list.names();
        let lines = lines.map_err(|err| self.list.refused("read", &err, NOT_ADDED))?;
        Ok(lines.iter().map(|line| one_spelling(line)).collect())
    }

    // The files that the user said yes to.
    pub fn accepted(&self) -> io::Result<BTreeSet<PathBuf>> {
        let lines = self.list.names()?;
        let files = lines.iter().filter(|line| !says_dir(line));
        Ok(files.map(|line| one_spelling(line)).collect())
    }

    // The path of the list, for a sentence.
    pub fn shown(&self) -> &str {
        &self.list.shown
    }

    // Only the path is written. It was looked into before, but another k8rs may have written since.
    // ponytail: no lock, as in `MarksFile::change`.
    pub fn add(&self, path: &Path) -> Option<String> {
        let listed = match self.paths() {
            Ok(listed) if listed.contains(path) => return None,
            Ok(listed) => listed,
            Err(why) => return Some(why),
        };
        if let Err(why) = check_room(listed.len()) {
            return Some(why);
        }
        // Without the `/` of a directory, which is no part of its length.
        let line = path.to_str().filter(|line| is_usable(&one_spelling(line)));
        let line = line.ok_or_else(|| io::Error::other(UNUSABLE));
        let written = line.and_then(|line| {
            let mut lines = self.list.names()?;
            lines.insert(line.to_owned());
            self.list.write(&lines)
        });
        let refused = |err| self.list.refused("written", &err, NOT_ADDED);
        written.err().map(refused)
    }

    // Starts from the whole file, not from what was read earlier or is shown of it. The text says why
    // nothing was written.
    // ponytail: no lock, as in `MarksFile::change`.
    pub fn remove(&self, path: &Path) -> Option<String> {
        let failed = |what, err| self.list.refused(what, &err, "so nothing changed.");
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

pub fn problem_of(path: &Path) -> Option<String> {
    (!is_usable(path)).then(|| UNUSABLE.to_owned())
}

fn says_dir(line: &str) -> bool {
    line.ends_with('/')
}

// As `AddedFiles::add` has to write it.
pub fn dir_line(dir: &Path) -> PathBuf {
    dir.join("")
}

fn one_spelling(line: &str) -> PathBuf {
    Path::new(line).components().collect()
}

pub fn check_room(listed: usize) -> Result<(), String> {
    let full = || format!("{MAX_FILES} files are the most k8rs remembers.");
    (listed < MAX_FILES).then_some(()).ok_or_else(full)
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

pub fn told_file(file: &Path) -> String {
    path_end(&whole_file(file))
}

// Of any length. What hides something is written out.
pub fn whole_file(file: &Path) -> String {
    let raw = file.display().to_string();
    match hides_something(&raw) {
        true => name_on_screen(&raw),
        false => tilde(file, std::env::home_dir().as_deref()),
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

    #[test]
    fn a_long_path_that_hides_something_keeps_its_end() {
        let path = format!("/c\u{200b}/{}/evil", "x".repeat(500));
        let told = told_file(Path::new(&path));
        assert!(told.starts_with('…') && told.ends_with("/evil"), "{told}");
    }

    #[test]
    fn an_added_file_makes_a_private_list_with_its_path_and_nothing_else() {
        let dir = Scratch::new("add");
        fs::remove_dir(dir.0.join("k8rs")).unwrap();
        let files = AddedFiles::new(dir.0.to_str(), None);
        assert_eq!(files.add(Path::new("/c/b.yaml")), None);
        assert_eq!(fs::read_to_string(dir.list()).unwrap(), "/c/b.yaml\n");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.list()), 0o600);
        assert_eq!(files.add(Path::new("/c/a b.yaml")), None);
        assert_eq!(files.add(Path::new("/c/b.yaml")), None);
        let list = fs::read_to_string(dir.list()).unwrap();
        assert_eq!(list, "/c/a b.yaml\n/c/b.yaml\n");
    }

    #[test]
    fn the_51st_file_is_not_added() {
        let dir = Scratch::new("add-full");
        let lines: String = (0..49).map(|i| format!("/c/{i:02}.yaml\n")).collect();
        // A second spelling is no file of its own.
        fs::write(dir.list(), lines + "/c//00.yaml\n").unwrap();
        let files = AddedFiles::new(dir.0.to_str(), None);
        assert_eq!(files.add(Path::new("/c/new.yaml")), None);
        let before = fs::read(dir.list()).unwrap();
        let full = Some("50 files are the most k8rs remembers.".to_owned());
        assert_eq!(files.add(Path::new("/c/newer.yaml")), full);
        assert_eq!(fs::read(dir.list()).unwrap(), before);
    }

    #[test]
    fn a_list_that_cannot_take_a_file_says_why_and_stays() {
        let dir = Scratch::new("add-closed");
        let files = AddedFiles::new(dir.0.to_str(), None);
        fs::write(dir.list(), b"\xff\n").unwrap();
        let text = files.add(Path::new("/c/a.yaml")).expect("not text");
        assert!(
            text.contains("/k8rs/kubeconfigs could not be read ("),
            "{text}"
        );
        assert!(text.ends_with("), so the file was not added."), "{text}");
        assert_eq!(fs::read(dir.list()).unwrap(), b"\xff\n");

        fs::write(dir.list(), "").unwrap();
        let folder = dir.0.join("k8rs");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o500)).unwrap();
        let text = files.add(Path::new("/c/a.yaml"));
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        let text = text.expect("a closed directory");
        let end = "/k8rs/kubeconfigs could not be written (permission denied), so the file was not added.";
        assert!(text.ends_with(end), "{text}");
    }
}
