use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::{fs, io};

use kube::config::Kubeconfig;

use super::setup::{
    ADDED_FILE_LIMIT, ADDED_FILE_MAX_BYTES, NO_ANSWER, NO_FILE, NOT_THERE, TOO_LARGE,
    answer_within, real_path, same_file_key, unreadable,
};
use super::{AddedContexts, read_each};
use crate::kubeconfigs::{Added, AddedFile, FOUND_CUT, problem_of, told_file};

// --- START FEATURE: found-files ---
// The files of `~/.kube` and of the added directories that may be kubeconfigs (decision 034). Nobody said yes to them:
// `listed` is never the file itself, and what they log in with is asked about before the first
// connection.
const MAX_FOUND: usize = 200;
// Of a directory without a row of its own.
const NO_KUBECONFIG: &str = "has no kubeconfig in it";
const ONLY_KNOWN: &str = "has only files that k8rs reads already";
const NO_DIR: &str = "is not a directory";
const NOT_LOOKED: &str = "has files that were not looked at";

// Where a file is, by the two ways to compare it.
struct Place {
    // Its directory resolved, not the file: see `same_file_key`.
    key: PathBuf,
    // All links resolved.
    real: PathBuf,
    is_other: bool,
}

// On a disk that may not answer; then only the path says which file it is.
fn place_of(file: &AddedFile) -> Result<Place, String> {
    let path = file.path.clone();
    let look = move || Place {
        key: same_file_key(&path),
        real: real_path(&path),
        is_other: fs::metadata(&path).is_ok_and(|meta| !meta.is_file()),
    };
    answer_within(ADDED_FILE_LIMIT, look).ok_or(NO_ANSWER.into())
}

// Files and links, by path. Where a link leads is not looked at here: one to a dead disk would hide
// all the others.
fn files_in(dir: PathBuf) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_file() || kind.is_symlink() {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

// What a line of the list leads to, or why nobody can see it.
pub(super) enum Target {
    File,
    Dir(Result<Vec<PathBuf>, String>),
    Unseen(String),
}

fn target_of(path: PathBuf) -> Target {
    match fs::metadata(&path) {
        Ok(meta) if meta.is_dir() => Target::Dir(files_in(path).map_err(|err| unreadable(&err))),
        Ok(_) => Target::File,
        Err(err) => Target::Unseen(unreadable(&err)),
    }
}

pub(super) fn look_at(path: &Path) -> Result<Target, String> {
    let path = path.to_path_buf();
    answer_within(ADDED_FILE_LIMIT, move || target_of(path)).ok_or(NO_ANSWER.into())
}

pub(super) fn kube_dir(home: Option<&Path>) -> Option<PathBuf> {
    let home = home.filter(|home| home.is_absolute())?;
    // The spelling of the list.
    Some(home.join(".kube").components().collect())
}

// ponytail: a `~/.kube` that cannot be read finds nothing without a word, as one that is not there.
fn found_in(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(dir) = kube_dir(home) else {
        return Vec::new();
    };
    let files = answer_within(ADDED_FILE_LIMIT, move || files_in(dir));
    files.and_then(Result::ok).unwrap_or_default()
}

fn line(path: PathBuf, problem: Option<String>) -> AddedFile {
    AddedFile {
        path,
        problem,
        listed: None,
        found_too: false,
        is_dir: false,
    }
}

// A directory of the list, and why it has no row of its own when none of its files is one.
pub(super) struct Dir {
    path: PathBuf,
    files: Vec<PathBuf>,
    why: &'static str,
}

// The lines without the directories that could be read; any other line that is of no use has its
// problem, so nobody waits for it twice.
fn open_lines(
    lines: Vec<AddedFile>,
    look: impl Fn(&Path) -> Result<Target, String> + Sync,
) -> (Vec<AddedFile>, Vec<Dir>) {
    let targets = read_each(&lines, |line| look(&line.path));
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for (mut line, (path, target)) in lines.into_iter().zip(targets) {
        match target {
            Ok(Target::Dir(Ok(files))) => {
                let why = NO_KUBECONFIG;
                dirs.push(Dir { path, files, why });
                continue;
            }
            Ok(Target::Dir(Err(why))) => (line.problem, line.is_dir) = (Some(why), true),
            Ok(Target::File) if line.is_dir => line.problem = Some(NO_DIR.into()),
            Ok(Target::Unseen(why)) if line.is_dir => line.problem = Some(why),
            // It is read as a file, which says the same.
            Ok(Target::File | Target::Unseen(_)) => {}
            Err(why) => line.problem = Some(why),
        }
        files.push(line);
    }
    (files, dirs)
}

// The first files that no line names and that are not of `own`, and whether there are more. Every
// directory gives its first ones, so that a large one leaves room for the others. Those of an added
// one come first: only its own rows can take it off the list.
fn found_files(
    in_kube: Vec<PathBuf>,
    dirs: &mut [Dir],
    known: &HashSet<PathBuf>,
) -> (Vec<AddedFile>, bool) {
    let mut seen = known.clone();
    let mut found = Vec::new();
    let added = dirs.iter().map(|dir| (Some(&dir.path), &dir.files));
    for (listed, paths) in added.chain([(None, &in_kube)]) {
        let new = paths.iter().filter(|path| seen.insert((*path).clone()));
        found.extend(
            new.enumerate()
                .map(|(nth, path)| (nth, listed.cloned(), path.clone())),
        );
    }
    found.sort_by_key(|(nth, ..)| *nth);
    let left = found.split_off(found.len().min(MAX_FOUND));
    found.sort_by_key(|(_, listed, _)| listed.is_none());
    for dir in dirs {
        if left
            .iter()
            .any(|(_, listed, _)| listed.as_ref() == Some(&dir.path))
        {
            dir.why = NOT_LOOKED;
        } else if dir.files.iter().any(|path| known.contains(path)) {
            dir.why = ONLY_KNOWN;
        }
    }
    let files = found.into_iter().map(|(_, listed, path)| {
        let problem = problem_of(&path);
        AddedFile {
            listed,
            ..line(path, problem)
        }
    });
    (files.collect(), !left.is_empty())
}

// Each file once: as one of `own`, which is left out, else with its line, else as found.
fn each_once(own: &[PathBuf], files: Vec<AddedFile>, dirs: &mut [Dir]) -> Vec<AddedFile> {
    let own_files = own.iter().map(|path| line(path.clone(), None));
    let all: Vec<AddedFile> = own_files.chain(files).collect();
    let places = read_each(&all, place_of)
        .into_iter()
        .map(|(_, place)| place.ok());
    let mut own_keys: HashSet<PathBuf> = own.iter().cloned().collect();
    let mut taken = HashSet::new();
    let mut files = Vec::new();
    for (i, (file, place)) in all.into_iter().zip(places).enumerate() {
        let real = place.as_ref().map_or(&file.path, |place| &place.real);
        let is_new = taken.insert(real.clone());
        let key = place.as_ref().map_or(&file.path, |place| &place.key);
        if i < own.len() {
            own_keys.insert(key.clone());
            continue;
        }
        let is_kept = match file.is_found() {
            false => !own_keys.contains(key) && !own_keys.contains(&file.path),
            true => is_new && place.is_none_or(|place| !place.is_other),
        };
        if is_kept {
            files.push(file);
        } else if !is_new && let Some(dir) = dirs.iter_mut().find(|d| file.is_of(&d.path)) {
            dir.why = ONLY_KNOWN;
        }
    }
    files
}

// The added files and the found ones, by path, and the added directories.
pub(super) fn with_found(added: Added, own: &[PathBuf], home: Option<&Path>) -> (Added, Vec<Dir>) {
    let in_kube = found_in(home);
    let (lines, mut dirs) = open_lines(added.files, look_at);
    let in_dirs = dirs.iter().flat_map(|dir| &dir.files);
    let in_any: HashSet<PathBuf> = in_kube.iter().chain(in_dirs).cloned().collect();
    let paths = lines.iter().map(|file| &file.path);
    let known: HashSet<PathBuf> = own.iter().chain(paths).cloned().collect();
    let (found, is_cut) = found_files(in_kube, &mut dirs, &known);

    let all = lines.into_iter().chain(found).collect();
    let mut files = each_once(own, all, &mut dirs);
    for file in &mut files {
        file.found_too = !file.is_found() && in_any.contains(&file.path);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let cut = is_cut.then(|| FOUND_CUT.to_owned());
    let problems: Vec<String> = added.problem.into_iter().chain(cut).collect();
    let problem = (!problems.is_empty()).then(|| problems.join(" "));
    (Added { files, problem }, dirs)
}

// A directory without any row could not be taken off the list. One of its files with a line of its
// own is enough: without that line it is a row of the directory.
pub(super) fn with_empty_dirs(
    mut listed: Vec<AddedContexts>,
    dirs: Vec<Dir>,
) -> Vec<AddedContexts> {
    for Dir { path, why, .. } in dirs {
        let is_row = |row: &AddedContexts| {
            row.listed.as_ref() == Some(&path) || row.path.parent() == Some(&path)
        };
        if !listed.iter().any(is_row) {
            listed.push(AddedContexts {
                names: Err(why.to_owned()),
                open_to_others: false,
                listed: Some(path.clone()),
                found_too: false,
                is_dir: true,
                path,
            });
        }
    }
    listed.sort_by(|a, b| a.path.cmp(&b.path));
    listed
}

// Whether a directory that is about to be added has a context in it, or why not. A reason of one of
// its files says more than that there is none.
pub(super) fn check_dir(
    dir: &Path,
    files: Vec<PathBuf>,
    list: fn(&[AddedFile]) -> Vec<AddedContexts>,
) -> Result<(), String> {
    let mut dirs = [Dir {
        path: dir.to_path_buf(),
        files,
        why: NO_KUBECONFIG,
    }];
    let (found, _) = found_files(Vec::new(), &mut dirs, &HashSet::new());
    let rows = list(&found);
    if rows.iter().any(|row| row.names.is_ok()) {
        return Ok(());
    }
    let told = |path: &Path, why: &str| format!("{} {why}.", told_file(path));
    let of_file = rows.iter().find_map(|row| {
        let why = row.names.as_ref().err()?;
        Some(told(&row.path, why))
    });
    Err(of_file.unwrap_or_else(|| told(dir, dirs[0].why)))
}

// Whether a found file is worth a row. `read` is what `read_with_mode` said of it.
pub(super) fn is_kubeconfig(path: &Path, read: &Result<Kubeconfig, String>) -> bool {
    match read {
        Ok(config) => !config.contexts.is_empty(),
        Err(why) => match why.as_str() {
            NO_ANSWER => true,
            NO_FILE | TOO_LARGE | NOT_THERE => false,
            _ => names_both(path),
        },
    }
}

// Also when its text cannot be seen: then it may be one.
fn names_both(path: &Path) -> bool {
    let has_both = |text: &str| text.contains("clusters") && text.contains("contexts");
    look_at_text(path, has_both).unwrap_or(true)
}

// Asked before the YAML is parsed, which takes long for a large file that is something else.
pub(super) fn may_have_contexts(path: &Path) -> bool {
    look_at_text(path, |text| text.contains("contexts")).unwrap_or(true)
}

// `None` when it cannot be seen. kube reads UTF-16 too, where every second byte is 0.
fn look_at_text(path: &Path, look: fn(&str) -> bool) -> Option<bool> {
    let path = path.to_path_buf();
    let read = move || {
        // Opening a pipe would wait for its other end.
        if !fs::metadata(&path).ok()?.is_file() {
            return None;
        }
        let mut text = Vec::new();
        let file = fs::File::open(path).ok()?;
        file.take(ADDED_FILE_MAX_BYTES)
            .read_to_end(&mut text)
            .ok()?;
        text.retain(|byte| *byte != 0);
        Some(look(&String::from_utf8_lossy(&text)))
    };
    answer_within(ADDED_FILE_LIMIT, read).flatten()
}
// --- END FEATURE: found-files ---

#[cfg(test)]
mod tests {
    use super::super::{AddedContexts, OwnFiles, list_beside};
    use super::*;
    use crate::kubeconfigs::AddedFiles;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const DEV: &str = "contexts:\n- name: dev\n  context: {cluster: c, user: u}\n";

    // A home directory with a `.kube`, and the list of added files beside it.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("k8rs-found-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join(".kube")).unwrap();
            fs::create_dir_all(dir.join("k8rs")).unwrap();
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(".kube").join(name)
        }

        fn file(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
            let path = self.path(name);
            fs::write(&path, text).unwrap();
            path
        }

        fn add(&self, paths: &[&Path]) {
            let lines = paths.iter().map(|path| format!("{}\n", path.display()));
            fs::write(self.0.join("k8rs/kubeconfigs"), lines.collect::<String>()).unwrap();
        }

        // `own` is `$KUBECONFIG`; none of it is `~/.kube/config`.
        fn list(&self, own: &[&Path]) -> (Vec<AddedContexts>, Option<String>) {
            let env = (!own.is_empty()).then(|| std::env::join_paths(own).unwrap());
            let home = Some(self.0.clone());
            let added = AddedFiles::new(self.0.to_str(), None).read();
            list_beside(&OwnFiles { env, home }, added)
        }

        // By file name: whether it has contexts.
        fn rows(&self, own: &[&Path]) -> Vec<(String, bool)> {
            let (listed, problem) = self.list(own);
            assert_eq!(problem, None);
            let row = |l: &AddedContexts| (name_of(l), l.names.is_ok());
            listed.iter().map(row).collect()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn name_of(listed: &AddedContexts) -> String {
        let name = listed.path.file_name().unwrap();
        name.to_string_lossy().into_owned()
    }

    fn good(name: &str) -> (String, bool) {
        (name.to_owned(), true)
    }

    const ELSEWHERE: &str = "/nonexistent/k8rs";

    #[test]
    fn only_what_holds_a_context_or_looks_like_a_kubeconfig_is_listed() {
        let home = Home::new("kinds");
        home.file("config", DEV);
        home.file("ansible-test", DEV);
        fs::create_dir(home.path("cache")).unwrap();
        fs::write(home.path("cache/inside"), DEV).unwrap();
        symlink(home.path("cache"), home.path("cache-link")).unwrap();
        symlink(ELSEWHERE, home.path("dangling")).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(home.path("pipe"))
            .status();
        assert!(made.unwrap().success());
        home.file("binary", [0xff, 0x00, 0xfe, 0x80]);
        home.file("deploy.yaml", "kind: Deployment\nspec: {replicas: 1}\n");
        home.file("empty", "");
        home.file("notes", "the clusters: are\n- down: [\n");
        home.file("broken", "clusters: [\ncontexts: s3cretvalue12345\n");
        home.file("large", vec![b'#'; 4 * 1024 * 1024 + 1]);
        let (listed, problem) = home.list(&[Path::new(ELSEWHERE)]);
        let names: Vec<_> = listed
            .iter()
            .map(|l| (name_of(l), l.names.clone()))
            .collect();
        let dev = || Ok(vec!["dev".to_owned()]);
        let expected = [
            ("ansible-test".to_owned(), dev()),
            ("broken".to_owned(), Err("is not valid YAML".to_owned())),
            ("config".to_owned(), dev()),
        ];
        assert_eq!(names, expected);
        assert_eq!(problem, None);
        assert!(listed.iter().all(|l| l.listed.is_none() && !l.found_too));
    }

    #[test]
    fn a_file_without_permission_is_a_row_with_its_reason() {
        let home = Home::new("closed");
        let file = home.file("eks", DEV);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&file).is_err() {
            let (listed, _) = home.list(&[]);
            let names: Vec<_> = listed.into_iter().map(|l| l.names).collect();
            let why = "could not be read (permission denied)".to_owned();
            assert_eq!(names, [Err(why)]);
        }
    }

    // A file that does not answer keeps its row, and is not read a second time for it.
    #[test]
    fn what_a_found_file_says_decides_whether_it_is_a_row() {
        let kept = |why: &str| is_kubeconfig(Path::new(ELSEWHERE), &Err(why.to_owned()));
        assert!(kept("gave no answer in 2 s"));
        for why in [
            "is not there",
            "is not a regular file",
            "is larger than 4 MiB",
        ] {
            assert!(!kept(why), "{why}");
        }
    }

    #[test]
    fn of_201_files_200_are_looked_at_and_that_is_said() {
        let home = Home::new("many");
        let name = |i: usize| format!("{i:03}");
        (0..200).for_each(|i| drop(home.file(&name(i), DEV)));
        let (listed, problem) = home.list(&[]);
        assert_eq!((listed.len(), problem), (200, None));
        home.file(&name(200), DEV);
        // One of the list is not one of the 200.
        home.add(&[&home.path("000")]);
        assert_eq!(home.list(&[]).1, None);
        home.file(&name(201), DEV);
        let (listed, problem) = home.list(&[]);
        assert_eq!(listed.len(), 201);
        assert_eq!(name_of(&listed[200]), "200");
        let cut = "Only the first 200 files of ~/.kube and the added directories are looked at.";
        assert_eq!(problem.as_deref(), Some(cut));
        // Beside what is wrong with the list.
        fs::write(home.0.join("k8rs/kubeconfigs"), b"\xff").unwrap();
        home.file(&name(202), DEV);
        let text = home.list(&[]).1.unwrap();
        let both = format!("), so no added file is listed. {cut}");
        assert!(text.ends_with(&both), "{text}");
    }

    #[test]
    fn a_file_shows_once() {
        let home = Home::new("once");
        let eks = home.file("eks", DEV);
        symlink(&eks, home.path("zlink")).unwrap();
        assert_eq!(home.rows(&[]), [good("eks")]);
        // As the user's own, also under another spelling.
        assert_eq!(home.rows(&[&eks]), []);
        assert_eq!(home.rows(&[&home.path("../.kube/eks")]), []);
        assert_eq!(home.rows(&[&home.path("zlink")]), []);
        // As an added one.
        home.add(&[&eks]);
        let (listed, _) = home.list(&[]);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].listed.as_deref(), Some(eks.as_path()));
        assert!(listed[0].found_too);
        assert_eq!(home.rows(&[&eks]), [], "own and added");
        // The link was accepted, and its target lies beside it.
        home.add(&[&home.path("zlink")]);
        assert_eq!(home.rows(&[]), [good("zlink")]);
    }

    #[test]
    fn the_default_kubeconfig_is_found_only_when_it_is_not_the_own_one() {
        let home = Home::new("default");
        home.file("config", DEV);
        assert_eq!(home.rows(&[]), []);
        assert_eq!(home.rows(&[Path::new(ELSEWHERE)]), [good("config")]);
    }

    #[test]
    fn added_and_found_files_are_sorted_together_by_path() {
        let home = Home::new("sorted");
        home.file("b", DEV);
        let elsewhere = home.0.join("k8rs/other.yaml");
        fs::write(&elsewhere, DEV).unwrap();
        let before = home.0.join(".a.yaml");
        fs::write(&before, DEV).unwrap();
        home.add(&[&elsewhere, &before]);
        let rows = [good(".a.yaml"), good("b"), good("other.yaml")];
        assert_eq!(home.rows(&[]), rows);
        let (listed, _) = home.list(&[]);
        let too: Vec<_> = listed.iter().map(|l| l.found_too).collect();
        assert_eq!(too, [false; 3]);
    }

    // A pipe: reading it would never end.
    #[test]
    fn a_name_that_hides_something_is_a_row_and_is_never_read() {
        let home = Home::new("hides");
        home.file("a\u{200b}", DEV);
        let (listed, _) = home.list(&[]);
        assert_eq!(listed.len(), 1);
        let why = "is not a path that k8rs can use".to_owned();
        assert_eq!(listed[0].names, Err(why));
        assert!(!listed[0].open_to_others, "its mode was not looked at");
    }

    #[test]
    fn without_a_home_nothing_is_found() {
        for home in [None, Some(Path::new("")), Some(Path::new("relative"))] {
            let (added, dirs) = with_found(Added::default(), &[], home);
            assert_eq!(added, Added::default());
            assert!(dirs.is_empty());
        }
    }

    #[test]
    fn a_file_that_never_says_contexts_is_not_parsed() {
        let home = Home::new("words");
        assert!(!may_have_contexts(
            &home.file("a", "kind: List\nitems: []\n")
        ));
        assert!(may_have_contexts(&home.file("b", DEV)));
        assert!(may_have_contexts(Path::new(ELSEWHERE)), "not seen");
        let wide = DEV.encode_utf16().flat_map(u16::to_le_bytes);
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(wide).collect();
        home.file("a", wide);
        assert_eq!(home.rows(&[]), [good("a"), good("b")]);
    }

    // A directory beside the home, with two kubeconfigs and a file that is none.
    fn with_dir(name: &str) -> (Home, PathBuf) {
        let home = Home::new(name);
        let dir = home.0.join("poc");
        fs::create_dir(&dir).unwrap();
        for file in ["one", "two"] {
            fs::write(dir.join(file), DEV).unwrap();
        }
        fs::write(dir.join("notes"), "nothing").unwrap();
        (home, dir)
    }

    // By file name: the line of the list it comes from, and whether it stays without that line.
    fn lines(home: &Home, own: &[&Path]) -> Vec<(String, Option<PathBuf>, bool)> {
        let (listed, _) = home.list(own);
        let row = |l: &AddedContexts| (name_of(l), l.listed.clone(), l.found_too);
        listed.iter().map(row).collect()
    }

    // The one row, which has a reason.
    fn only_reason(home: &Home, own: &[&Path], dir: &Path) -> String {
        let (mut listed, _) = home.list(own);
        assert_eq!(listed.len(), 1, "{listed:?}");
        let row = listed.remove(0);
        assert_eq!(
            (row.path.as_path(), row.listed.as_deref()),
            (dir, Some(dir))
        );
        row.names.unwrap_err()
    }

    #[test]
    fn the_files_of_an_added_directory_are_rows_and_a_new_one_is_there_at_the_next_read() {
        let (home, dir) = with_dir("dir");
        fs::create_dir(dir.join("below")).unwrap();
        fs::write(dir.join("below/deep"), DEV).unwrap();
        home.add(&[&dir]);
        let of_dir = |name: &str| (name.to_owned(), Some(dir.clone()), false);
        assert_eq!(lines(&home, &[]), [of_dir("one"), of_dir("two")]);
        assert_eq!(home.rows(&[]), [good("one"), good("two")]);
        fs::write(dir.join("three"), DEV).unwrap();
        let three = [of_dir("one"), of_dir("three"), of_dir("two")];
        assert_eq!(lines(&home, &[]), three);
    }

    #[test]
    fn a_file_that_is_added_itself_is_one_row_and_a_row_of_its_directory_without_its_line() {
        let (home, dir) = with_dir("dir-and-file");
        let one = dir.join("one");
        let two = ("two".to_owned(), Some(dir.clone()), false);
        home.add(&[&dir, &one]);
        let itself = |too| ("one".to_owned(), Some(one.clone()), too);
        assert_eq!(lines(&home, &[]), [itself(true), two.clone()]);
        home.add(&[&one]);
        assert_eq!(lines(&home, &[]), [itself(false)]);
        home.add(&[&dir]);
        let of_dir = ("one".to_owned(), Some(dir.clone()), false);
        assert_eq!(lines(&home, &[]), [of_dir, two]);
    }

    #[test]
    fn a_directory_that_cannot_be_used_is_one_row_with_its_reason() {
        let (home, dir) = with_dir("dir-bad");
        home.add(&[&dir]);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
        let is_closed = fs::read_dir(&dir).is_err();
        let (listed, _) = home.list(&[]);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        if is_closed {
            assert!(listed[0].is_dir);
            let why = "could not be read (permission denied)".to_owned();
            assert_eq!(listed[0].names, Err(why));
            assert_eq!(listed.len(), 1);
        }
        for file in ["one", "two"] {
            fs::remove_file(dir.join(file)).unwrap();
        }
        assert_eq!(only_reason(&home, &[], &dir), "has no kubeconfig in it");
        assert!(home.list(&[]).0[0].is_dir);
        fs::remove_file(dir.join("notes")).unwrap();
        assert_eq!(only_reason(&home, &[], &dir), "has no kubeconfig in it");
        fs::remove_dir(&dir).unwrap();
        assert_eq!(only_reason(&home, &[], &dir), "is not there");
    }

    // Without a row nobody could take it off the list.
    #[test]
    fn a_directory_whose_files_are_all_rows_elsewhere_keeps_one_of_its_own() {
        let (home, dir) = with_dir("dir-known");
        home.add(&[&dir]);
        let own = [dir.join("one"), dir.join("two")];
        let own: Vec<&Path> = own.iter().map(PathBuf::as_path).collect();
        let why = "has only files that k8rs reads already";
        assert_eq!(only_reason(&home, &own, &dir), why);
        // `D` takes the line of the file first, then the directory.
        fs::remove_file(dir.join("two")).unwrap();
        home.add(&[&dir, own[0]]);
        assert_eq!(home.rows(&[]), [good("one")]);
        // The same directory under a second name.
        let link = home.0.join("link");
        symlink(&dir, &link).unwrap();
        home.add(&[&dir, &link]);
        let (listed, _) = home.list(&[]);
        let names: Vec<_> = listed.iter().map(|l| l.names.clone()).collect();
        assert_eq!(names, [Ok(vec!["dev".to_owned()]), Err(why.to_owned())]);
    }

    // Only the rows of a directory can take it off.
    #[test]
    fn a_link_to_kube_on_the_list_has_the_rows() {
        let home = Home::new("dir-link");
        home.file("eks", DEV);
        let link = home.0.join("zlink");
        symlink(home.0.join(".kube"), &link).unwrap();
        home.add(&[&link]);
        let row = ("eks".to_owned(), Some(link), false);
        assert_eq!(lines(&home, &[]), [row]);
    }

    // A large directory must not take the place of everything else.
    #[test]
    fn the_first_200_files_are_shared_out_between_the_directories() {
        let home = Home::new("dir-share");
        home.file("eks", DEV);
        let dirs = ["a-large", "b-small"].map(|name| home.0.join(name));
        dirs.iter().for_each(|dir| fs::create_dir(dir).unwrap());
        for i in 0..250 {
            fs::write(dirs[0].join(format!("{i:03}")), "nothing").unwrap();
        }
        fs::write(dirs[0].join("zone"), DEV).unwrap();
        fs::write(dirs[1].join("one"), DEV).unwrap();
        home.add(&[&dirs[0], &dirs[1]]);
        let (listed, problem) = home.list(&[]);
        assert_eq!(problem.as_deref(), Some(FOUND_CUT));
        let rows: Vec<_> = listed
            .iter()
            .map(|l| (name_of(l), l.names.clone()))
            .collect();
        let dev = || Ok(vec!["dev".to_owned()]);
        let expected = [
            ("eks".to_owned(), dev()),
            ("a-large".to_owned(), Err(NOT_LOOKED.to_owned())),
            ("one".to_owned(), dev()),
        ];
        assert_eq!(rows, expected);
        assert_eq!(NOT_LOOKED, "has files that were not looked at");
    }

    // Nobody was asked about it, so it is no accepted file either.
    #[test]
    fn a_file_in_the_place_of_an_added_directory_is_one_row_with_its_reason() {
        let (home, dir) = with_dir("dir-swapped");
        let list = home.0.join("k8rs/kubeconfigs");
        fs::write(&list, format!("{}/\n", dir.display())).unwrap();
        assert_eq!(home.rows(&[]), [good("one"), good("two")]);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(only_reason(&home, &[], &dir), "is not there");
        assert!(home.list(&[]).0[0].is_dir);
        fs::write(&dir, DEV).unwrap();
        assert_eq!(only_reason(&home, &[], &dir), "is not a directory");
        assert!(home.list(&[]).0[0].is_dir);
    }

    #[test]
    fn ten_directories_that_never_answer_take_no_longer_than_one() {
        let lines = (0..10).map(|i| {
            let path = PathBuf::from(format!("/c/{i}"));
            AddedFile {
                listed: Some(path.clone()),
                ..line(path, None)
            }
        });
        let start = std::time::Instant::now();
        let never = |_: &Path| {
            let (_open, never) = std::sync::mpsc::channel::<()>();
            let answer = answer_within(ADDED_FILE_LIMIT, move || never.recv().is_ok());
            assert_eq!(answer, None);
            Err(NO_ANSWER.to_owned())
        };
        let (lines, dirs) = open_lines(lines.collect(), never);
        assert!(
            start.elapsed() < ADDED_FILE_LIMIT * 2,
            "{:?}",
            start.elapsed()
        );
        assert!(dirs.is_empty());
        // With a problem it is not asked again.
        let problems: Vec<_> = lines.into_iter().map(|line| line.problem).collect();
        assert_eq!(problems, vec![Some("gave no answer in 2 s".to_owned()); 10]);
    }
}
