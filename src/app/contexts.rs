use std::path::{Path, PathBuf};

use ratatui::crossterm::event::KeyCode;

use super::add_file::{AddFile, ask_first, is_enter_of_adding};
use super::confirm::say;
use super::describe::resume_describe;
use super::guard::{apply_marks, mark_key};
use super::logs::resume_log;
use super::reports::ask_for_reports;
use super::resources::ask_for_kind;
use super::yaml::restart as restart_yaml;
use super::{App, Resources, Tab, moved, request_kind, request_reports};
use crate::k8s::{
    AddedContexts, Clashes, ContextId, Mark, ShellCommand, bounded, contexts_command, is_ambiguous,
    named_command,
};
use crate::kubeconfigs::{FOUND_CUT, NONE_LISTED, is_suspect, shown_file, told_file};
use crate::marks::Marks;

const FILE_IN_USE: &str =
    "k8rs is connected through this file. Pick a context of another file first.";
const DIR_IN_USE: &str =
    "k8rs is connected through a file of this directory. Pick a context outside of it first.";
const HIDES_OTHERS: &str = "Because of this line, others that may hold a secret are not shown. Take those off first, or edit the list by hand.";
const UNPRINTABLE: &str = "(unprintable name)";
const HIDDEN: &str = "A line of the list";
const HIDDEN_WHY: &str =
    "is not a path that k8rs can use. It is not shown, because it may hold a secret";

// `id` is what `connect` matches; `shown` is the only copy that is ever drawn or compared with
// `App.context`.
pub struct ContextName {
    pub id: ContextId,
    pub shown: String,
    // Why it may not be the context the user means (decision 015).
    pub warnings: Vec<String>,
    // The row is a file without contexts: why it has none.
    pub problem: Option<String>,
    // Other users can read its file. No doubt about the context, so writes stay possible.
    pub exposed: Option<String>,
    // Its path is shown nowhere.
    pub is_hidden: bool,
    // As in `AddedFile`.
    pub listed: Option<PathBuf>,
    pub found_too: bool,
    pub is_dir: bool,
}

impl ContextName {
    // As `AddedFile::is_found`; the user's own kubeconfig has neither.
    fn is_found(&self) -> bool {
        self.listed != self.id.file
    }

    // `D` takes a directory off the list, not a file.
    pub fn is_of_dir(&self) -> bool {
        self.is_dir || (self.listed.is_some() && self.is_found())
    }
}

// Names only, as read from the kubeconfigs when `x` was pressed; `error` is why the user's own could
// not be read.
pub struct ContextPicker {
    pub names: Vec<ContextName>,
    pub at: usize,
    // The row of the context the session is on (matched by its id); `⏎` on it changes nothing.
    pub current: Option<usize>,
    pub error: Option<String>,
    // The same for the list of added files, and what is left out of a long one.
    pub list_error: Option<String>,
    pub list_warning: Option<String>,
    // Why the last key did nothing; the next key takes it away.
    pub note: Option<String>,
    // The file that was just added: the highlight goes to it once it is listed. The next key ends that.
    pub wanted: Option<PathBuf>,
}

// Set by a key; the event loop has the list of added files written and clears it.
#[derive(Debug, PartialEq)]
pub enum FileRequest {
    Forget(PathBuf),
    // Reads the file to be added, and says what logs in with it.
    Look(u64, PathBuf),
    // The same for a file that k8rs found, before the first connection through it.
    LookFound(u64, PathBuf),
    Add(PathBuf),
}

// A file or directory on its way off the list of added files.
pub struct Forgetting {
    pub file: PathBuf,
    // What to say once it is off.
    pub told: String,
    // Only the user's yes goes: k8rs finds the file there, so its rows stay.
    pub stays: bool,
}

impl ContextPicker {
    // The highlighted row is a file without contexts, so there is nothing to pick or to protect.
    pub fn has_problem(&self) -> bool {
        self.names.get(self.at).is_some_and(|n| n.problem.is_some())
    }

    pub fn can_add(&self) -> bool {
        self.list_error.is_none()
    }
}

// A row, and a name to type, is never blank.
pub fn shown_name(raw: &str) -> String {
    Some(bounded(raw))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| UNPRINTABLE.to_owned())
}

// The same with the file, where two contexts have to be told apart by more than the name.
pub fn place_name(id: &ContextId) -> String {
    let name = shown_name(&id.name);
    match &id.file {
        Some(file) => format!("{name} · {}", shown_file(file)),
        None => name,
    }
}

// The command with what takes it to the open context, when kubectl alone would not go there. A name
// that could be read as another one goes into no command: the list of the contexts shows them all.
// Nor does an empty one, which kubectl takes for none.
pub fn aim(app: &App, command: ShellCommand) -> ShellCommand {
    let flags = app.context_id().flags(app.off_current);
    if flags.as_ref().is_empty() || command.as_ref().is_empty() {
        return command;
    }
    if app.raw_context.is_empty() || is_ambiguous(&app.raw_context) {
        return contexts_command(app.kubeconfig.as_deref());
    }
    command.to_cluster(&flags)
}

// For a user whose pods are in a namespace the open context does not name. By its name: the current
// context may have become another one since. Not aimed yet.
pub fn namespace_command(app: &App) -> ShellCommand {
    let base = "kubectl config set-context";
    let flag = " --namespace=<namespace>";
    let name = &app.raw_context;
    if name.is_empty() || is_ambiguous(name) {
        return ShellCommand::from(base).then(" --current").then(flag);
    }
    named_command(base, &[name], flag.into())
}

pub type OwnContexts = Result<(Vec<String>, Clashes), String>;
// The added files, and what is wrong with their list. Only one that could not be read has no files.
pub type Listed = (Vec<AddedContexts>, Option<String>);

// `Clashes` go by the name and are only of the user's own kubeconfig (decision 026).
fn rows_of(added: AddedContexts, is_suspect: bool) -> Vec<ContextName> {
    let AddedContexts {
        path,
        names,
        open_to_others,
        listed,
        found_too,
        is_dir,
    } = added;
    // What lies in `~/.kube` or a directory is no line of the list.
    let is_suspect = is_suspect && listed.as_ref() == Some(&path);
    let is_hidden = is_suspect && names.is_err();
    let exposed = (open_to_others && !is_hidden).then(|| {
        let file = told_file(&path);
        format!("Other users of this computer can read {file}. chmod 600 closes it.")
    });
    let row = |name: String, shown, problem: Option<String>| ContextName {
        id: ContextId {
            file: Some(path.clone()),
            name,
        },
        shown,
        warnings: Vec::new(),
        exposed: exposed.clone(),
        is_hidden,
        problem,
        listed: listed.clone(),
        found_too,
        is_dir,
    };
    let reason = match names {
        Ok(names) => {
            let named = |raw: String| (shown_name(&raw), raw);
            let rows = names.into_iter().map(named);
            return rows.map(|(shown, raw)| row(raw, shown, None)).collect();
        }
        Err(reason) => reason,
    };
    let (shown, reason) = match is_suspect {
        true => (HIDDEN.to_owned(), HIDDEN_WHY),
        false => (told_file(&path), reason.as_str()),
    };
    let problem = format!("{shown} {reason}.");
    vec![row(String::new(), shown, Some(problem))]
}

// The row that was highlighted, another one of its file, or the nearest one that is still there:
// first those under it.
fn kept_row(before: &ContextPicker, names: &[ContextName]) -> Option<usize> {
    let (above, below) = before.names.split_at_checked(before.at)?;
    let same = |old: &ContextName| names.iter().position(|n| n.id == old.id);
    let of_its_file = |old: &ContextName| {
        let file = old.id.file.as_ref()?;
        names.iter().position(|n| n.id.file.as_ref() == Some(file))
    };
    let at = below.first()?;
    let mut nearest = below.iter().chain(above.iter().rev());
    let kept = same(at).or_else(|| of_its_file(at));
    kept.or_else(|| nearest.find_map(same))
}

// The picker opens on the current context, so `x` then `Enter` changes nothing. An open one that is
// read again stays where it is.
pub fn open_contexts(
    app: &mut App,
    read: OwnContexts,
    added: Listed,
    current: impl Into<ContextId>,
) {
    let ((names, clashes), error) = match read {
        Ok(read) => (read, None),
        Err(text) => (Default::default(), Some(text)),
    };
    let own = names.into_iter().map(|raw| ContextName {
        shown: shown_name(&raw),
        warnings: clashes.get(&raw).cloned().unwrap_or_default(),
        id: raw.into(),
        problem: None,
        exposed: None,
        is_hidden: false,
        listed: None,
        found_too: false,
        is_dir: false,
    });
    let (files, list_problem) = added;
    let is_unread =
        |text: &str| text.contains(NONE_LISTED) || (files.is_empty() && text != FOUND_CUT);
    let (list_error, list_warning) = match list_problem.as_deref().is_some_and(is_unread) {
        true => (list_problem, None),
        false => (None, list_problem),
    };
    let is_suspect = is_suspect(files.iter().map(|file| &file.path));
    let added = files.into_iter().flat_map(|file| rows_of(file, is_suspect));
    let names: Vec<ContextName> = own.chain(added).collect();
    let current = current.into();
    let is_current = |n: &ContextName| n.problem.is_none() && n.id == current;
    let current = names.iter().position(is_current);
    let before = app.contexts.take();
    let wanted = before.as_ref().and_then(|p| p.wanted.clone());
    let of_wanted =
        |n: &ContextName| wanted.is_some() && (n.id.file == wanted || n.listed == wanted);
    let added_at = names.iter().position(of_wanted);
    let kept = before.as_ref().and_then(|p| kept_row(p, &names));
    let kept = added_at.or(kept);
    let at = kept.or(current).unwrap_or(0);
    app.contexts_loading = false;
    app.contexts = Some(ContextPicker {
        names,
        at,
        current,
        error,
        list_error,
        list_warning,
        note: before.and_then(|p| p.note),
        wanted: wanted.filter(|_| added_at.is_none()),
    });
}

fn is_leaving(forgetting: Option<&Forgetting>, p: &ContextPicker) -> bool {
    let line = p.names.get(p.at).and_then(|n| n.listed.as_ref());
    forgetting.is_some_and(|f| line == Some(&f.file))
}

pub fn contexts_key(app: &mut App, code: KeyCode) {
    if code == KeyCode::Enter && is_enter_of_adding(app) {
        return;
    }
    let Some(p) = app.contexts.as_mut() else {
        return;
    };
    let len = p.names.len();
    match code {
        KeyCode::Char('j') | KeyCode::Down => p.at = moved(p.at, len, 1),
        KeyCode::Char('k') | KeyCode::Up => p.at = moved(p.at, len, -1),
        KeyCode::Char('g') => p.at = 0,
        KeyCode::Char('G') => p.at = len.saturating_sub(1),
        KeyCode::Char('p') | KeyCode::Enter if p.has_problem() => {}
        KeyCode::Char('p') => mark_key(app),
        KeyCode::Char('A') if p.can_add() => app.add_file = Some(AddFile::default()),
        KeyCode::Char('D') => forget_key(app),
        KeyCode::Enter if is_leaving(app.forgetting.as_ref(), p) => {}
        KeyCode::Enter => pick_key(app),
        _ => {}
    }
}

fn pick_key(app: &mut App) {
    let Some(p) = app.contexts.as_ref() else {
        return;
    };
    let is_current = p.current == Some(p.at);
    let chosen = p.names.get(p.at);
    // The current one only when it could not be reached: perhaps because nobody was asked.
    let asked = chosen.filter(|n| n.is_found() && (!is_current || app.failure.is_some()));
    if let Some(id) = asked.map(|n| n.id.clone()) {
        return ask_first(app, id);
    }
    app.switch_request = chosen.filter(|_| !is_current).map(|n| n.id.clone());
    app.contexts = None;
}

// Asks nothing: only the line of the list goes, the file stays as it is.
fn forget_key(app: &mut App) {
    let Some(p) = app.contexts.as_mut().filter(|_| app.forgetting.is_none()) else {
        return;
    };
    let Some(name) = p.names.get(p.at) else {
        return;
    };
    let Some(file) = name.listed.clone() else {
        return;
    };
    let in_use = app.kubeconfig.as_deref();
    let refused = match () {
        () if in_use == Some(&file) => Some(FILE_IN_USE),
        () if in_use.and_then(Path::parent) == Some(&file) => Some(DIR_IN_USE),
        () if hides_others(p, &file) => Some(HIDES_OTHERS),
        () => None,
    };
    if let Some(why) = refused {
        p.note = Some(why.to_owned());
        return;
    }
    // One with a problem may be no row without its line: only the next read knows.
    let stays = name.found_too && name.problem.is_none();
    // Of a file that could not be read, nobody knows whether it is there.
    let told = match name.problem {
        _ if name.is_hidden => "Took the line off the list.".to_owned(),
        _ if name.is_found() => {
            format!("Forgot {}. Its files are still there.", told_file(&file))
        }
        Some(_) => format!("Forgot {}.", name.shown),
        None if stays => format!(
            "Forgot {}. It is still listed, because k8rs finds it there.",
            told_file(&file)
        ),
        None => format!("Forgot {}. The file is still there.", told_file(&file)),
    };
    app.file_request = Some(FileRequest::Forget(file.clone()));
    app.forgetting = Some(Forgetting { file, told, stays });
}

// Without this line the next read would no longer take the others for a possible secret, and show
// them; of a list that was cut they may stand past its end.
fn hides_others(p: &ContextPicker, file: &PathBuf) -> bool {
    let others = || p.names.iter().filter(|n| n.listed.as_ref() != Some(file));
    let still_suspect = is_suspect(others().filter_map(|n| n.listed.as_ref()));
    let is_cut = p.list_warning.as_deref().is_some_and(|w| w != FOUND_CUT);
    is_suspect([file].into_iter()) && !still_suspect && (is_cut || others().any(|n| n.is_hidden))
}

// The highlight goes to the next row that is left, or to the last one.
fn drop_rows(p: &mut ContextPicker, file: &PathBuf) {
    let is_left = |n: &ContextName| n.listed.as_ref() != Some(file);
    let place = |at: usize| p.names.iter().take(at).filter(|n| is_left(n)).count();
    (p.at, p.current) = (place(p.at), p.current.map(place));
    p.names.retain(is_left);
    p.at = p.at.min(p.names.len().saturating_sub(1));
}

// `Enter` asks again at once, also before the list is read again.
fn unlist_rows(p: &mut ContextPicker, file: &PathBuf) {
    let rows = p.names.iter_mut();
    for row in rows.filter(|n| n.id.file.as_ref() == Some(file)) {
        (row.listed, row.found_too) = (None, false);
    }
}

// The answer to a `FileRequest`. The picker may be closed by now, so the reason of a failure waits
// for the next one. The rows go at once: to read the contexts again may take long.
pub fn apply_files_change(app: &mut App, marks: Marks, error: Option<String>) {
    apply_marks(app, marks);
    let done = app.forgetting.take().filter(|_| error.is_none());
    app.file_error = error;
    let Some(Forgetting { file, told, stays }) = done else {
        return;
    };
    if let Some(p) = app.contexts.as_mut() {
        match stays {
            true => unlist_rows(p, &file),
            false => drop_rows(p, &file),
        }
    }
    say(app, Mark::Ok, &told);
}

// --- START FEATURE: context-reset ---
// Nothing of the old context may show under the new name: the state is rebuilt from `Default`.
// Kept: the marks and why the last one was not written, a file being taken off the list, the theme, the clock and window size, the open tab, a quit already asked for, and every counter that tells a
// stale answer from a current one (log, describe, YAML, owner, write, kind-watch and report ids only ever grow).
// Not kept: `timer_pending`. A retry timer already sleeping carries the old epoch and is dropped
// on arrival, so the flag would stay set with no timer behind it.
// Every later box that adds a store or a watch adds it to the reset test.
pub fn reset_for_context(app: &mut App, context: ContextId) {
    let resources = Resources {
        id: app.resources.id + 1,
        ..Resources::default()
    };
    let reports = app.reports.restarted();
    *app = App {
        tab: app.tab,
        read_only: app.read_only,
        marks: std::mem::take(&mut app.marks),
        mark_error: app.mark_error.take(),
        forgetting: app.forgetting.take(),
        file_error: app.file_error.take(),
        now: app.now,
        width: app.width,
        height: app.height,
        quit: app.quit,
        look_ids: app.look_ids,
        log_ids: app.log_ids,
        describe_ids: app.describe_ids,
        yaml_ids: app.yaml_ids,
        owner_ids: app.owner_ids,
        confirm_ids: app.confirm_ids,
        resources,
        reports,
        // Until the connection says whether it is.
        off_current: true,
        ..App::new(app.theme, context, String::new())
    };
}
// --- END FEATURE: context-reset ---

// Two tabs have watches of their own: they start when the tab is opened, and again once a new
// connection exists.
pub fn resume_view(app: &mut App) {
    match app.tab {
        Tab::Resources => request_kind(app),
        Tab::Analysis => request_reports(app),
        Tab::Overview | Tab::Nodes | Tab::Pods | Tab::Problems => {}
    }
}

// The same after a new login, also for an open describe or YAML view and a log that ended for it.
// It is the same cluster, so what is on screen stays until the answers come.
pub fn renew_view(app: &mut App) {
    resume_describe(app);
    restart_yaml(app);
    resume_log(app);
    match app.tab {
        Tab::Resources => ask_for_kind(app),
        Tab::Analysis => ask_for_reports(app),
        Tab::Overview | Tab::Nodes | Tab::Pods | Tab::Problems => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::handle_key;
    use ratatui::crossterm::event::KeyEvent;

    const DIR: &str = "/p/poc";

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::from(code));
    }

    fn row(path: &str, listed: &str, found_too: bool) -> AddedContexts {
        AddedContexts {
            path: path.into(),
            names: Ok(vec!["dev".into()]),
            open_to_others: false,
            listed: Some(listed.into()),
            found_too,
            is_dir: false,
        }
    }

    // `one` of the directory was accepted, so it has a line of its own.
    fn files() -> Vec<AddedContexts> {
        vec![
            row("/p/other", "/p/other", false),
            row("/p/poc/broken", DIR, false),
            row("/p/poc/one", "/p/poc/one", true),
            row("/p/poc/two", DIR, false),
            row("/p/poc2/one", "/p/poc2", false),
        ]
    }

    fn read(a: &mut App, mut files: Vec<AddedContexts>) {
        if let Some(file) = files.iter_mut().find(|f| f.path.ends_with("broken")) {
            file.names = Err("is not valid YAML".into());
        }
        open_contexts(a, Ok(Default::default()), (files, None), "");
    }

    // With the highlight on the row of this file.
    fn on(path: &str) -> App {
        let mut a = App::default();
        read(&mut a, files());
        let p = a.contexts.as_mut().unwrap();
        let of_path = |n: &ContextName| n.id.file.as_deref() == Some(Path::new(path));
        p.at = p.names.iter().position(of_path).unwrap();
        a
    }

    fn paths(a: &App) -> Vec<&str> {
        let names = a.contexts.iter().flat_map(|p| &p.names);
        names.filter_map(|n| n.id.file.as_ref()?.to_str()).collect()
    }

    fn forgets(path: &str) -> Option<FileRequest> {
        Some(FileRequest::Forget(path.into()))
    }

    #[test]
    fn d_on_a_file_of_a_directory_takes_the_directory_off_with_its_rows_only() {
        for path in ["/p/poc/two", "/p/poc/broken"] {
            let mut a = on(path);
            press(&mut a, KeyCode::Char('D'));
            assert_eq!(a.file_request.take(), forgets(DIR), "{path}");
            apply_files_change(&mut a, Marks::default(), None);
            let told = a.status.as_ref().map(|s| s.text.as_str());
            assert_eq!(told, Some("Forgot /p/poc. Its files are still there."));
            assert_eq!(paths(&a), ["/p/other", "/p/poc/one", "/p/poc2/one"]);
        }
    }

    #[test]
    fn d_on_an_accepted_file_of_a_directory_takes_only_its_own_line() {
        let mut a = on("/p/poc/one");
        press(&mut a, KeyCode::Char('D'));
        assert_eq!(a.file_request.take(), forgets("/p/poc/one"));
        apply_files_change(&mut a, Marks::default(), None);
        let told = "Forgot /p/poc/one. It is still listed, because k8rs finds it there.";
        assert_eq!(a.status.as_ref().map(|s| s.text.as_str()), Some(told));
        assert_eq!(paths(&a).len(), 5);
        let mut again = files();
        again[2] = row("/p/poc/one", DIR, false);
        read(&mut a, again);
        press(&mut a, KeyCode::Char('D'));
        assert_eq!(a.file_request.take(), forgets(DIR));
    }

    #[test]
    fn a_directory_stays_while_k8rs_is_connected_through_a_file_in_it() {
        let why = "k8rs is connected through a file of this directory. Pick a context outside of it first.";
        // Also through the one with a line of its own.
        for connected in ["/p/poc/two", "/p/poc/one"] {
            let mut a = on("/p/poc/two");
            a.kubeconfig = Some(connected.into());
            press(&mut a, KeyCode::Char('D'));
            assert!(a.file_request.is_none() && a.forgetting.is_none());
            let note = a.contexts.as_ref().unwrap().note.as_deref();
            assert_eq!(note, Some(why), "{connected}");
        }
        let mut a = on("/p/poc/two");
        a.kubeconfig = Some("/p/poc2/one".into());
        press(&mut a, KeyCode::Char('D'));
        assert_eq!(a.file_request, forgets(DIR));
    }

    #[test]
    fn enter_opens_no_file_of_a_directory_that_is_being_taken_off() {
        let mut a = on("/p/poc/two");
        press(&mut a, KeyCode::Char('D'));
        press(&mut a, KeyCode::Enter);
        assert!(a.add_file.is_none() && a.switch_request.is_none());
        press(&mut a, KeyCode::Char('j'));
        press(&mut a, KeyCode::Enter);
        assert!(a.add_file.is_some(), "the next directory stays");
    }

    #[test]
    fn a_bad_line_hides_lines_and_no_file_of_a_directory() {
        let bad = |path: &str, listed: &str| AddedContexts {
            names: Err("could not be read".into()),
            ..row(path, listed, false)
        };
        let mut a = App::default();
        let listed = vec![bad("/p/poc/one", DIR), bad("MadeUpKey", "MadeUpKey")];
        open_contexts(&mut a, Ok(Default::default()), (listed, None), "");
        let names = &a.contexts.as_ref().unwrap().names;
        assert_eq!(names[0].shown, "/p/poc/one");
        assert_eq!(names[1].shown, "A line of the list");
    }

    #[test]
    fn after_adding_a_directory_the_highlight_goes_to_its_first_file() {
        let mut a = App::default();
        read(&mut a, vec![row("/p/other", "/p/other", false)]);
        a.contexts.as_mut().unwrap().wanted = Some(DIR.into());
        read(&mut a, files());
        let p = a.contexts.as_ref().unwrap();
        assert_eq!(
            p.names[p.at].id.file.as_deref(),
            Some(Path::new("/p/poc/broken"))
        );
        assert_eq!(p.wanted, None);
    }
}
