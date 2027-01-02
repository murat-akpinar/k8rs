use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::{fs, io};

use kube::config::Kubeconfig;

use super::read_each;
use super::setup::{
    ADDED_FILE_LIMIT, ADDED_FILE_MAX_BYTES, NO_ANSWER, NO_FILE, NOT_THERE, TOO_LARGE,
    answer_within, same_file_key,
};
use crate::kubeconfigs::{Added, AddedFile, FOUND_CUT, problem_of};

// --- START FEATURE: found-files ---
// The files of `~/.kube` that may be kubeconfigs (decision 034). Nobody said yes to them: `listed`
// stays empty, and what they log in with is asked about before the first connection.
const MAX_FOUND: usize = 200;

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
        real: fs::canonicalize(&path).unwrap_or_else(|_| path.clone()),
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

// ponytail: a `~/.kube` that cannot be read finds nothing without a word, as one that is not there.
fn found_in(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = home.filter(|home| home.is_absolute()) else {
        return Vec::new();
    };
    // The spelling of the list.
    let dir: PathBuf = home.join(".kube").components().collect();
    let files = answer_within(ADDED_FILE_LIMIT, move || files_in(dir));
    files.and_then(Result::ok).unwrap_or_default()
}

fn line(path: PathBuf, problem: Option<String>) -> AddedFile {
    AddedFile {
        path,
        problem,
        listed: None,
        found_too: false,
    }
}

// The added files and the found ones, by path. A file is there once: as one of `own`, which is not
// listed here, else as added, else as found.
pub(super) fn with_found(added: Added, own: &[PathBuf], home: Option<&Path>) -> Added {
    let in_kube: HashSet<PathBuf> = found_in(home).into_iter().collect();
    let mut known: HashSet<PathBuf> = own.iter().cloned().collect();
    known.extend(added.files.iter().map(|file| file.path.clone()));
    let mut found: Vec<PathBuf> = in_kube.difference(&known).cloned().collect();
    found.sort();
    let is_cut = found.len() > MAX_FOUND;
    found.truncate(MAX_FOUND);

    let own_files = own.iter().map(|path| line(path.clone(), None));
    let found = found.into_iter().map(|path| {
        let problem = problem_of(&path);
        line(path, problem)
    });
    let all: Vec<AddedFile> = own_files.chain(added.files).chain(found).collect();
    let places = read_each(&all, place_of)
        .into_iter()
        .map(|(_, place)| place.ok());

    let mut own_keys: HashSet<PathBuf> = own.iter().cloned().collect();
    let mut taken = HashSet::new();
    let mut files = Vec::new();
    for (i, (mut file, place)) in all.into_iter().zip(places).enumerate() {
        let real = place.as_ref().map_or(&file.path, |place| &place.real);
        let is_new = taken.insert(real.clone());
        let key = place.as_ref().map_or(&file.path, |place| &place.key);
        let is_kept = match &file.listed {
            _ if i < own.len() => {
                own_keys.insert(key.clone());
                false
            }
            Some(_) => !own_keys.contains(key) && !own_keys.contains(&file.path),
            None => is_new && place.is_none_or(|place| !place.is_other),
        };
        if is_kept {
            file.found_too = file.listed.is_some() && in_kube.contains(&file.path);
            files.push(file);
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let cut = is_cut.then(|| FOUND_CUT.to_owned());
    let problems: Vec<String> = added.problem.into_iter().chain(cut).collect();
    Added {
        files,
        problem: (!problems.is_empty()).then(|| problems.join(" ")),
    }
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
            let added = with_found(Added::default(), &[], home);
            assert_eq!(added, Added::default());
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
}
