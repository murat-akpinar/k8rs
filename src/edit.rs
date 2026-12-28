use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use k8s_openapi::serde::de::DeserializeOwned;
use k8s_openapi::serde::{Deserialize, Serialize};
use k8s_openapi::serde_json::{Value, to_value};
use kube::core::DynamicObject;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;

use crate::login::{private_dir, runtime_dir};
use crate::yaml::to_yaml;

const DEFAULT_EDITOR: &str = "vi";
// kubectl's own setting first, then everybody's.
const EDITORS: [&str; 2] = ["KUBE_EDITOR", "EDITOR"];
const PRIVATE: u32 = 0o600;
// A file name holds 255 bytes and a Kubernetes name up to 253.
const NAME_MAX: usize = 200;
// Not the panic's own words, which may repeat the file.
pub const CRASHED: &str = "k8rs failed during the edit";
const IDENTITY: [&str; 4] = [
    "/apiVersion",
    "/kind",
    "/metadata/name",
    "/metadata/namespace",
];
const OTHER_OBJECT: &str =
    "the kind, name or namespace is another one now, and an edit cannot change these";
const NO_OBJECT: &str = "the file is no Kubernetes object any more";

// --- START FEATURE: edit-file ---
// The file holds the values k8rs hides elsewhere (decision 021): private, in a directory of its own
// that goes with the `Draft`, together with the swap and backup files an editor leaves beside it.
// No Debug, and no error repeats a line of it.
pub struct Draft {
    dir: PathBuf,
    path: PathBuf,
    text: String,
}

pub fn edit_file<K: Serialize>(obj: &K) -> Result<Draft> {
    let mut object = to_value(obj).context("could not write the object as JSON")?;
    if let Some(fields) = object.as_object_mut() {
        fields.remove("status");
    }
    let meta = object.get_mut("metadata").and_then(Value::as_object_mut);
    meta.map(|meta| meta.remove("managedFields"));
    let text = to_yaml(&object)?;
    let dir = edit_dir()?;
    let path = dir.join(file_name(&object));
    // From here on the directory goes with it, also when the file cannot be written.
    let draft = Draft { dir, path, text };
    let mut options = OpenOptions::new();
    let file = options.write(true).create_new(true).mode(PRIVATE);
    file.open(&draft.path)
        .and_then(|mut file| file.write_all(draft.text.as_bytes()))
        .with_context(|| format!("could not write {}", draft.path.display()))?;
    Ok(draft)
}

fn edit_dir() -> Result<PathBuf> {
    let create = |base| private_dir(base, "k8rs-edit");
    if let Some(Ok(dir)) = runtime_dir().map(create) {
        return Ok(dir);
    }
    let shared = std::path::absolute(std::env::temp_dir());
    create(shared.context("could not find the temporary directory")?)
}

// The kind keeps a name that starts with `-` or `.` from being anything else.
fn file_name(object: &Value) -> String {
    let text = |path| object.pointer(path).and_then(Value::as_str);
    let kind = text("/kind").unwrap_or("object").to_lowercase();
    let name = text("/metadata/name").unwrap_or_default();
    let safe = |c: char| match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '.' => c,
        _ => '_',
    };
    let name: String = [&kind, "-", name].concat();
    let name: String = name.chars().map(safe).take(NAME_MAX).collect();
    format!("{name}.yaml")
}

// YAML 1.1 as kubectl reads it, where the file mode `0644` is octal.
fn parse(text: &str) -> Result<Value> {
    let options = serde_saphyr::options! { legacy_octal_numbers: true };
    serde_saphyr::from_str_with_options(text, options).map_err(|err| match err.location() {
        Some(at) => anyhow!("line {} of the file is not valid YAML", at.line()),
        None => anyhow!("the file is not valid YAML"),
    })
}

impl Draft {
    pub fn path(&self) -> &Path {
        &self.path
    }

    // `None` when the object is the same, whatever else changed in the file.
    pub fn read_back<K: DeserializeOwned>(&self) -> Result<Option<K>> {
        let bytes = std::fs::read(&self.path).context("the file cannot be read")?;
        let text = String::from_utf8(bytes).map_err(|_| anyhow!("the file is not UTF-8 text"))?;
        if text.trim().is_empty() {
            bail!("the file is empty");
        }
        let now = parse(&text)?;
        if now == parse(&self.text)? {
            return Ok(None);
        }
        let object = k8s_openapi::serde_json::from_value(now);
        object.map(Some).map_err(|_| anyhow!(NO_OBJECT))
    }

    // As `read_back`, for the object it was made of: only what may be sent in its place.
    pub fn changed(&self) -> Result<Option<Value>> {
        let Some(mut now) = self.read_back::<Value>()? else {
            return Ok(None);
        };
        DynamicObject::deserialize(&now).map_err(|_| anyhow!(NO_OBJECT))?;
        let was = parse(&self.text)?;
        if IDENTITY.iter().any(|at| now.pointer(at) != was.pointer(at)) {
            bail!(OTHER_OBJECT);
        }
        for at in ["uid", "resourceVersion"] {
            if let Some(own) = was["metadata"].get(at) {
                now["metadata"][at] = own.clone();
            }
        }
        Ok((now != was).then_some(now))
    }

    fn has_text(&self) -> bool {
        std::fs::read(&self.path).is_ok_and(|text| !text.trim_ascii().is_empty())
    }

    // As dropping it does, but a failure is told.
    pub fn remove(self) -> Result<()> {
        std::fs::remove_dir_all(&self.dir).with_context(|| {
            let dir = self.dir.display();
            format!("could not remove {dir}, which holds the values of the object")
        })
    }
}

// The directories that could not be removed: nobody may be left to tell when a `Draft` is dropped.
static LEFT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

impl Drop for Draft {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        if self.dir.exists()
            && let Ok(mut left) = LEFT.lock()
        {
            left.push(self.dir.clone());
        }
    }
}

// What to say of them when k8rs is left.
pub fn left_behind() -> Vec<String> {
    let left = LEFT.lock().map(|mut left| std::mem::take(&mut *left));
    let left = left.unwrap_or_default().into_iter();
    left.map(|dir| {
        let dir = dir.display();
        format!("remove {dir} by hand: it holds the values of an object you edited")
    })
    .collect()
}
// --- END FEATURE: edit-file ---

// --- START FEATURE: run-editor ---
// Split at spaces and never read by a shell, so quotes mean nothing.
pub fn editor_argv(editor: &str, path: &Path) -> Vec<OsString> {
    let mut words = editor.split_whitespace().peekable();
    let default = words.peek().is_none().then_some(DEFAULT_EDITOR);
    let argv = default.into_iter().chain(words).map(OsString::from);
    argv.chain([path.into()]).collect()
}

pub fn editor_of(get: impl Fn(&str) -> Option<String>) -> String {
    let set = EDITORS.into_iter().filter_map(get);
    set.into_iter()
        .find(|editor| !editor.trim().is_empty())
        .unwrap_or_default()
}

#[derive(Debug, PartialEq)]
pub enum Closed {
    Saved,
    Failed(String),
    // k8rs itself has to go.
    Stopped,
}

// How an edit ended. The draft is there while its text may still be wanted.
pub struct Ended {
    pub draft: Option<Draft>,
    // The object to send, or nothing when it is the same.
    pub object: Result<Option<Value>, String>,
}

// Runs the editor and reads the file. `keeps`: the text was changed before, so a failure does not
// cost it. Nothing when k8rs has to go.
pub async fn edited(draft: Draft, keeps: bool, stop: watch::Receiver<bool>) -> Option<Ended> {
    let editor = editor_of(|name| std::env::var(name).ok());
    let closed = run_editor(&editor_argv(&editor, draft.path()), stop).await;
    let done = tokio::task::spawn_blocking(move || finish(draft, keeps, closed)).await;
    done.unwrap_or_else(|_| {
        Some(Ended {
            draft: None,
            object: Err(CRASHED.to_owned()),
        })
    })
}

fn finish(draft: Draft, keeps: bool, closed: Closed) -> Option<Ended> {
    let (read, keeps) = match closed {
        Closed::Saved => {
            let read = draft.changed();
            let usable = matches!(read, Ok(Some(_)));
            let broken = read.is_err() && (keeps || draft.has_text());
            (read, usable || broken)
        }
        // No comparison: its half-saved file is not what was wanted.
        Closed::Failed(why) => (Err(anyhow!(why)), keeps),
        Closed::Stopped => return None,
    };
    let (draft, read) = match keeps {
        true => (Some(draft), read),
        false => (None, draft.remove().and(read)),
    };
    let object = read.map_err(|err| format!("{err:#}"));
    Some(Ended { draft, object })
}

// Until it ends or `stop` turns true. It has the terminal of k8rs.
pub async fn run_editor(argv: &[OsString], stop: watch::Receiver<bool>) -> Closed {
    let Some((program, args)) = argv.split_first() else {
        return Closed::Failed("there is no editor".into());
    };
    match wait_for(Command::new(program).args(args), stop).await {
        Ok(closed) => closed,
        Err(err) => Closed::Failed(format!(
            "the editor {} (set EDITOR to change it) did not start: {err}",
            program.display()
        )),
    }
}

async fn wait_for(
    editor: &mut Command,
    mut stop: watch::Receiver<bool>,
) -> std::io::Result<Closed> {
    // Before the start, or an end right after it would be missed.
    let mut changed = signal(SignalKind::child())?;
    let mut child = editor.spawn()?;
    loop {
        if let Some(status) = child.try_wait()? {
            let failed = || failure(editor.get_program(), &status.to_string());
            return Ok(if status.success() {
                Closed::Saved
            } else {
                failed()
            });
        }
        tokio::select! {
            _ = changed.recv() => {}
            _ = stop.wait_for(|stop| *stop) => {
                end(&mut child)?;
                return Ok(Closed::Stopped);
            }
        }
    }
}

// With what it started in the same terminal: `EDITOR` may be a script that waits for the real one.
fn end(child: &mut Child) -> std::io::Result<()> {
    let table = Command::new("ps")
        .args(["-A", "-o", "pid=", "-o", "ppid=", "-o", "pgid="])
        .stderr(Stdio::null())
        .output();
    let table = table.map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    let started = started_by(child.id(), &table.unwrap_or_default());
    child.kill()?;
    child.wait()?;
    if !started.is_empty() {
        // std can end only a child of its own, and not every system has `kill` as a program.
        Command::new("sh")
            .args(["-c", "kill -KILL \"$@\"", "sh"])
            .args(started.iter().map(u32::to_string))
            .stderr(Stdio::null())
            .status()?;
    }
    Ok(())
}

// `table` has a process, its parent and its group in each line. One in a group of its own has left
// the terminal, such as the window of a graphical editor with other files in it.
fn started_by(root: u32, table: &str) -> Vec<u32> {
    let row = |line: &str| {
        let mut cells = line.split_whitespace().map(str::parse::<u32>);
        let mut cell = || cells.next()?.ok();
        Some((cell()?, cell()?, cell()?))
    };
    let rows: Vec<_> = table.lines().filter_map(row).collect();
    let group = rows.iter().find(|r| r.0 == root).map(|r| r.2);
    let mut found = vec![root];
    let mut at = 0;
    while let Some(&parent) = found.get(at) {
        let children = rows
            .iter()
            .filter(|r| r.1 == parent && Some(r.2) == group && !found.contains(&r.0));
        let children: Vec<u32> = children.map(|r| r.0).collect();
        found.extend(children);
        at += 1;
    }
    found.split_off(1)
}

fn failure(program: &OsStr, status: &str) -> Closed {
    let program = program.display();
    Closed::Failed(format!(
        "the editor {program} ended with an error ({status})"
    ))
}
// --- END FEATURE: run-editor ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
    use k8s_openapi::serde_json::{from_str, json};
    use std::fmt::Debug;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    const WEB: &str = include_str!("../tests/fixtures/deployments/web.json");
    const DB: &str = include_str!("../tests/fixtures/statefulsets/db.json");
    const KINDNET: &str = include_str!("../tests/fixtures/daemonsets/kindnet.json");

    fn read(draft: &Draft) -> String {
        std::fs::read_to_string(draft.path()).unwrap()
    }

    fn change(draft: &Draft, from: &str, to: &str) {
        let text = read(draft);
        assert!(text.contains(from), "no {from:?} in {text}");
        std::fs::write(draft.path(), text.replace(from, to)).unwrap();
    }

    fn argv(editor: &str) -> Vec<String> {
        let argv = editor_argv(editor, Path::new("/run/a b/web.yaml"));
        argv.into_iter().map(|a| a.into_string().unwrap()).collect()
    }

    #[test]
    fn the_editor_is_split_at_spaces_and_the_path_stays_one_argument() {
        assert_eq!(argv("vim"), ["vim", "/run/a b/web.yaml"]);
        assert_eq!(argv(" code  -w "), ["code", "-w", "/run/a b/web.yaml"]);
        assert_eq!(argv(""), ["vi", "/run/a b/web.yaml"]);
        assert_eq!(argv("  "), ["vi", "/run/a b/web.yaml"]);
        let quoted = ["\"my", "editor\"", "$(id)", "/run/a b/web.yaml"];
        assert_eq!(argv("\"my editor\" $(id)"), quoted, "no shell reads it");
    }

    #[test]
    fn kubectls_own_editor_comes_before_the_general_one() {
        let set = |kube: Option<&str>, own: Option<&str>| {
            let (kube, own) = (kube.map(str::to_owned), own.map(str::to_owned));
            editor_of(|name| match name {
                "KUBE_EDITOR" => kube.clone(),
                "EDITOR" => own.clone(),
                _ => None,
            })
        };
        assert_eq!(set(Some("nano"), Some("vim")), "nano");
        assert_eq!(set(Some(" "), Some("vim")), "vim");
        assert_eq!(set(None, Some("code -w")), "code -w");
        assert_eq!(set(None, None), "");
    }

    #[test]
    fn the_file_is_private_and_has_no_status_and_no_managed_fields() {
        let mut web: Value = from_str(WEB).unwrap();
        web["metadata"]["managedFields"] = json!([{ "manager": "kubectl" }]);
        web["spec"]["template"]["spec"]["containers"][0]["env"] =
            json!([{ "name": "A", "value": "made-up-value" }]);
        assert!(web.get("status").is_some());
        let draft = edit_file(&web).unwrap();
        let text = read(&draft);
        assert!(!text.contains("status:") && !text.contains("managedFields"));
        assert!(text.contains("made-up-value"), "m is the reveal: {text}");
        assert!(text.contains("resourceVersion:") && text.contains("uid:"));
        let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(draft.path()), 0o600);
        assert_eq!(mode(draft.path().parent().unwrap()), 0o700);
        assert!(draft.path().is_absolute());
        let name = draft.path().file_name().unwrap().to_str().unwrap();
        assert_eq!(name, "deployment-web.yaml");
    }

    #[test]
    fn a_name_never_leaves_the_directory() {
        for name in [
            "../../etc/passwd",
            "a/b",
            "-x\u{1b}[2J",
            &"n".repeat(300),
            "",
        ] {
            let object = json!({ "kind": "Deployment", "metadata": { "name": name } });
            let draft = edit_file(&object).unwrap();
            let dir = draft.path().parent().unwrap().to_owned();
            let files: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
            assert_eq!(files.len(), 1, "{name:?}");
            let file = draft.path().file_name().unwrap().to_str().unwrap();
            assert!(file.starts_with("deployment-") && file.ends_with(".yaml"));
            assert!(!file.contains(|c: char| c.is_control() || c == '/'));
        }
    }

    fn comes_back<K: DeserializeOwned + Serialize + PartialEq + Debug>(json: &str) {
        let object: K = from_str(json).unwrap();
        let mut sent = to_value(&object).unwrap();
        sent.as_object_mut().unwrap().remove("status");
        let meta = sent["metadata"].as_object_mut().unwrap();
        meta.remove("managedFields");
        let wanted: K = k8s_openapi::serde_json::from_value(sent.clone()).unwrap();
        let draft = edit_file(&object).unwrap();
        assert!(draft.read_back::<K>().unwrap().is_none());
        assert_eq!(serde_saphyr::from_str::<K>(&read(&draft)).unwrap(), wanted);
        assert_eq!(
            serde_saphyr::from_str::<Value>(&read(&draft)).unwrap(),
            sent
        );
    }

    #[test]
    fn workloads_come_back_from_the_file_unchanged() {
        comes_back::<Deployment>(WEB);
        comes_back::<StatefulSet>(DB);
        comes_back::<DaemonSet>(KINDNET);
        for json in [WEB, DB, KINDNET] {
            comes_back::<DynamicObject>(json);
        }
    }

    #[test]
    fn a_text_that_looks_like_something_else_in_yaml_stays_that_text() {
        let texts = [
            "",
            " ",
            "1",
            "0x10",
            "1e3",
            "1_000",
            "0o17",
            "017",
            ".inf",
            "nan",
            "true",
            "yes",
            "No",
            "on",
            "y",
            "null",
            "~",
            "2020-01-01",
            "12:30:45",
            "- a",
            "a: b",
            "a #b",
            "#a",
            "'",
            "\"",
            "\\n",
            "|",
            ">",
            "%a",
            "@a",
            "`a",
            "&a",
            "*a",
            "!a",
            "? a",
            "{a",
            "[a",
            "<<",
            "---",
            "...",
            "=",
            "a\nb",
            "a\nb\n",
            "a\n\n\n",
            "\n",
            "\n a\nb",
            "  a\n b\n",
            "a \nb",
            "\ta",
            "a\tb",
            "a\r\nb",
            "a\r",
            "\u{85}",
            "\u{2028}x",
            "\u{feff}a",
            "ğ😀",
            "\u{7f}",
            "\u{1b}[2J",
            " a",
            "a ",
            "a:",
            ":a",
            "a,b",
            "-",
            "-1",
            "+1",
            "1.0",
            "0",
            "1:2",
        ];
        for long in [
            texts.join("\n"),
            "x".repeat(5000),
            "word ".repeat(400),
            "x y\n".repeat(400),
        ] {
            let value = json!({ "a": { "b": [long] } });
            comes_back_as(&value);
        }
        for text in texts {
            comes_back_as(&json!({ "a": { "b": [text, { "c": text }] }, text: "k" }));
        }
        comes_back_as(&json!({ "a": [1, -1, 1.5, true, null, {}, [], [[1], { "b": [] }]] }));
    }

    fn comes_back_as(value: &Value) {
        let draft = edit_file(value).unwrap();
        let read = serde_saphyr::from_str::<Value>(&read(&draft));
        assert_eq!(read.as_ref().ok(), Some(value), "{read:?}");
    }

    #[test]
    fn only_a_change_of_the_object_counts() {
        let web: DynamicObject = from_str(WEB).unwrap();
        let draft = edit_file(&web).unwrap();
        change(&draft, "apiVersion:", "# a comment\n\napiVersion:");
        assert!(draft.read_back::<DynamicObject>().unwrap().is_none());
        change(&draft, "replicas: 2", "replicas: 3");
        let changed = draft.read_back::<DynamicObject>().unwrap().unwrap();
        assert_eq!(changed.data["spec"]["replicas"], 3);
        assert_eq!(changed.metadata.uid, web.metadata.uid);
    }

    #[test]
    fn a_file_mode_is_octal_as_kubectl_reads_it() {
        let web = json!({ "spec": { "defaultMode": 420 } });
        let draft = edit_file(&web).unwrap();
        change(&draft, "420", "0644");
        assert!(draft.read_back::<Value>().unwrap().is_none());
        change(&draft, "0644", "0600");
        let changed = draft.read_back::<Value>().unwrap().unwrap();
        assert_eq!(changed, json!({ "spec": { "defaultMode": 384 } }));
    }

    #[test]
    fn a_large_object_comes_back_too() {
        let env = |i| json!({ "name": format!("N{i}"), "value": "v".repeat(100) });
        let env: Vec<Value> = (0..8000).map(env).collect();
        let draft = edit_file(&json!({ "spec": { "env": env } })).unwrap();
        assert!(draft.read_back::<Value>().unwrap().is_none());
    }

    #[test]
    fn a_file_that_is_no_object_is_an_error_that_repeats_nothing_of_it() {
        let web: DynamicObject = from_str(WEB).unwrap();
        for (text, says) in [
            ("", "the file is empty"),
            (" \n\n", "the file is empty"),
            ("a: made-up-value\nb: [made-up-value\n", "is not valid YAML"),
            ("a: 1\na: made-up-value\n", "is not valid YAML"),
            ("made-up-value", "the file is no Kubernetes object any more"),
            (
                "metadata: made-up-value\n",
                "the file is no Kubernetes object any more",
            ),
        ] {
            let draft = edit_file(&web).unwrap();
            std::fs::write(draft.path(), text).unwrap();
            let err = draft.read_back::<DynamicObject>().err().unwrap();
            let err = format!("{err:#}");
            assert!(err.contains(says), "{text:?}: {err}");
            assert!(!err.contains("made-up"), "{err}");
        }
        let draft = edit_file(&web).unwrap();
        std::fs::remove_file(draft.path()).unwrap();
        assert!(draft.read_back::<DynamicObject>().is_err());
    }

    #[test]
    fn what_is_sent_is_the_same_object_in_the_version_that_was_opened() {
        let web: DynamicObject = from_str(WEB).unwrap();
        let (uid, version) = (&web.metadata.uid, &web.metadata.resource_version);
        let draft = edit_file(&web).unwrap();
        change(&draft, uid.as_ref().unwrap(), "another-uid");
        change(&draft, version.as_ref().unwrap(), "1");
        assert!(draft.changed().unwrap().is_none());
        change(&draft, "replicas: 2", "replicas: 3\n  notKnownYet: 1");
        let changed = draft.changed().unwrap().unwrap();
        assert_eq!(changed["metadata"]["uid"], json!(uid));
        assert_eq!(changed["metadata"]["resourceVersion"], json!(version));
        assert_eq!(changed["spec"]["notKnownYet"], 1);
        for (from, to) in [
            ("kind: Deployment", "kind: StatefulSet"),
            ("apiVersion: apps/v1", "apiVersion: apps/v2"),
            ("\n  name: web", "\n  name: web2"),
            ("\n  namespace: ", "\n  namespace: x"),
        ] {
            let draft = edit_file(&web).unwrap();
            change(&draft, from, to);
            assert_eq!(draft.changed().unwrap_err().to_string(), OTHER_OBJECT);
        }
    }

    #[test]
    fn a_text_that_cannot_be_used_is_kept_unless_there_is_none() {
        let end = |text: &str, keeps, closed| {
            let web: DynamicObject = from_str(WEB).unwrap();
            let draft = edit_file(&web).unwrap();
            let dir = draft.path().parent().unwrap().to_owned();
            std::fs::write(draft.path(), text).unwrap();
            let ended = finish(draft, keeps, closed);
            let kept = ended.as_ref().is_some_and(|e| e.draft.is_some());
            assert_eq!(dir.exists(), kept);
            (kept, ended.map(|e| e.object.map(|o| o.is_some())))
        };
        let failed = || Closed::Failed("no".into());
        let bad = "line 2 of the file is not valid YAML".to_owned();
        assert_eq!(
            end("a: 1\nb: [", false, Closed::Saved),
            (true, Some(Err(bad)))
        );
        let empty = || Some(Err("the file is empty".to_owned()));
        assert_eq!(end(" \n", false, Closed::Saved), (false, empty()));
        assert_eq!(end(" \n", true, Closed::Saved), (true, empty()));
        assert_eq!(
            end("a: 1", false, failed()),
            (false, Some(Err("no".into())))
        );
        assert_eq!(end("a: 1", true, failed()), (true, Some(Err("no".into()))));
        assert_eq!(end("a: 1", true, Closed::Stopped), (false, None));
    }

    #[test]
    fn a_text_in_another_encoding_is_kept() {
        let web: DynamicObject = from_str(WEB).unwrap();
        let draft = edit_file(&web).unwrap();
        std::fs::write(draft.path(), b"a: \xfc").unwrap();
        let ended = finish(draft, false, Closed::Saved).unwrap();
        assert!(ended.draft.is_some());
        let why = "the file is not UTF-8 text".to_owned();
        assert_eq!(ended.object, Err(why));
    }

    #[test]
    fn the_directory_goes_with_whatever_the_editor_left_in_it() {
        for drop_it in [false, true] {
            let draft = edit_file(&json!({ "a": 1 })).unwrap();
            let dir = draft.path().parent().unwrap().to_owned();
            std::fs::write(dir.join(".x.swp"), "made-up").unwrap();
            std::fs::create_dir(dir.join("backup")).unwrap();
            match drop_it {
                true => drop(draft),
                false => draft.remove().unwrap(),
            }
            assert!(!dir.exists(), "drop {drop_it}");
        }
    }

    fn run(argv: &[&str], stop: bool) -> Closed {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (_halt, stop) = watch::channel(stop);
        let argv: Vec<OsString> = argv.iter().map(Into::into).collect();
        runtime.block_on(run_editor(&argv, stop))
    }

    #[test]
    fn an_editor_that_changes_the_file_is_waited_for() {
        let web: DynamicObject = from_str(WEB).unwrap();
        let draft = edit_file(&web).unwrap();
        let script = r#"sleep 0.3; sed -i 's/replicas: 2/replicas: 3/' "$0""#;
        let path = draft.path().to_str().unwrap();
        assert_eq!(run(&["sh", "-c", script, path], false), Closed::Saved);
        let changed = draft.read_back::<DynamicObject>().unwrap().unwrap();
        assert_eq!(changed.data["spec"]["replicas"], 3);
        let dir = draft.path().parent().unwrap().to_owned();
        drop(draft);
        assert!(!dir.exists());
    }

    #[test]
    fn an_editor_that_fails_or_does_not_start_says_so() {
        let Closed::Failed(why) = run(&["sh", "-c", "exit 3"], false) else {
            panic!("it failed");
        };
        assert_eq!(why, "the editor sh ended with an error (exit status: 3)");
        let Closed::Failed(why) = run(&["/no/such/editor"], false) else {
            panic!("it did not start");
        };
        assert!(
            why.starts_with(
                "the editor /no/such/editor (set EDITOR to change it) did not start: No such file"
            ),
            "{why}"
        );
    }

    #[test]
    fn a_directory_that_cannot_be_removed_is_told_when_k8rs_is_left() {
        let draft = edit_file(&json!({ "a": 1 })).unwrap();
        let dir = draft.path().parent().unwrap().to_owned();
        let mode = |bits| std::fs::set_permissions(&dir, PermissionsExt::from_mode(bits));
        mode(0o500).unwrap();
        drop(draft);
        let told = left_behind().join("\n");
        mode(0o700).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(told.contains(dir.to_str().unwrap()), "{told}");
    }

    #[test]
    fn only_what_shares_the_terminal_with_the_editor_is_ended() {
        let table = "    1     0     1\n   10     1    10\n   11    10    10\n   12    11    10\n   \
                     13    12    10\n   14    11    14\n   15    14    14\n   16    10    10\nbad\n";
        assert_eq!(started_by(11, table), [12, 13]);
        assert_eq!(started_by(13, table), [0; 0]);
        assert_eq!(started_by(99, table), [0; 0]);
        assert_eq!(started_by(11, ""), [0; 0]);
    }

    #[test]
    fn a_stop_ends_the_editor_at_once() {
        let began = Instant::now();
        assert_eq!(run(&["sleep", "20"], true), Closed::Stopped);
        assert!(began.elapsed() < Duration::from_secs(5));
    }
}
