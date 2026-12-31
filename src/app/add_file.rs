use std::path::{Path, PathBuf};

use k8s_openapi::jiff::{SignedDuration, Timestamp};
use ratatui::crossterm::event::KeyCode;

use super::App;
use super::contexts::FileRequest;
use super::guard::{apply_marks, type_text};
use crate::k8s::{Logins, typed_path};
use crate::marks::Marks;

// What the user is asked, or told, about the path they typed.
#[derive(Debug, Default, PartialEq)]
pub enum AddStage {
    #[default]
    Typing,
    // Why not; the text stays for editing.
    Refused(String),
    Reading(PathBuf),
    // The file logs in by programs or by other files, so it is asked about once.
    Programs(PathBuf, Logins),
    Saving(PathBuf),
}

// How far the question was read, in rows. `top` never goes past `seen`, so no row is skipped.
#[derive(Default)]
struct Reading {
    total: usize,
    room: usize,
    top: usize,
    // All rows above this one were on the screen.
    seen: usize,
}

impl Reading {
    fn last_top(&self) -> usize {
        self.total.saturating_sub(self.room)
    }

    // With the rows that the next draw shows.
    fn reach(&self) -> usize {
        self.seen.max(self.top + self.room)
    }
}

#[derive(Default)]
pub struct AddFile {
    pub typed: String,
    pub stage: AddStage,
    reading: Reading,
    // Of the last look at a file; the answer to an older one does not count.
    look: u64,
    // Since when the question is on the screen and `Enter` was not pressed.
    quiet_since: Option<Timestamp>,
}

impl AddFile {
    #[cfg(test)]
    pub fn at(typed: &str, stage: AddStage) -> Self {
        Self {
            typed: typed.to_owned(),
            stage,
            ..Self::default()
        }
    }

    // The first row of the question that is drawn.
    pub fn top(&self) -> usize {
        self.reading.top
    }

    pub fn is_too_long(&self) -> bool {
        self.reading.last_top() > 0
    }

    // Also when the end is on the screen with this draw.
    pub fn is_read(&self) -> bool {
        self.reading.reach() >= self.reading.total
    }
}

// --- START FEATURE: add-file ---
// Every key but Ctrl+C belongs to the box. What logs in with a file is shown before it is added, and
// only a second `Enter` adds it then, once all of it was on the screen (decisions 026, 027, 029).

// More than a path may have, so that a longer one is refused and never cut without a word.
const MAX_TYPED: usize = 4096;
// An `Enter` that is held down is repeated after up to 0.7 s, and must not answer the question.
const TIME_TO_READ: SignedDuration = SignedDuration::from_secs(1);

fn is_quiet(since: Timestamp, now: Timestamp) -> bool {
    now.duration_since(since) >= TIME_TO_READ
}

// The `Enter` that added a file, held down or pressed twice, must not pick a context as well.
pub fn is_enter_of_adding(app: &mut App) -> bool {
    let is_same = app.file_added_at.is_some_and(|at| !is_quiet(at, app.now));
    app.file_added_at = is_same.then_some(app.now);
    is_same
}

pub fn add_file_key(app: &mut App, code: KeyCode) {
    let Some(add) = app.add_file.as_mut() else {
        return;
    };
    match (&add.stage, code) {
        (AddStage::Saving(_), _) => {}
        (_, KeyCode::Esc) => app.add_file = None,
        (AddStage::Programs(path, _), KeyCode::Enter) => {
            let path = path.clone();
            if add.quiet_since.is_some_and(|at| is_quiet(at, app.now)) {
                return save(app, path);
            }
            // Only a question that is on the screen starts to count.
            add.quiet_since = add.quiet_since.map(|_| app.now);
        }
        (AddStage::Programs(..), KeyCode::Char('j') | KeyCode::Down) => {
            let read = &mut add.reading;
            read.top = (read.top + 1).min(read.seen).min(read.last_top());
        }
        (AddStage::Programs(..), KeyCode::Char('k') | KeyCode::Up) => {
            add.reading.top = add.reading.top.saturating_sub(1);
        }
        (AddStage::Programs(..) | AddStage::Reading(_), _) => {}
        (AddStage::Typing | AddStage::Refused(_), KeyCode::Enter) => look(app),
        (AddStage::Typing | AddStage::Refused(_), code) => {
            type_text(&mut add.typed, code, MAX_TYPED);
            add.stage = AddStage::Typing;
        }
    }
}

fn look(app: &mut App) {
    let Some(add) = app.add_file.as_mut() else {
        return;
    };
    add.stage = match typed_path(&add.typed, std::env::home_dir().as_deref()) {
        Ok(path) => {
            app.look_ids += 1;
            add.look = app.look_ids;
            app.file_request = Some(FileRequest::Look(add.look, path.clone()));
            AddStage::Reading(path)
        }
        Err(why) => AddStage::Refused(why),
    };
}

fn save(app: &mut App, path: PathBuf) {
    if let Some(add) = app.add_file.as_mut() {
        app.file_request = Some(FileRequest::Add(path.clone()));
        add.stage = AddStage::Saving(path);
        add.reading = Reading::default();
    }
}

// Before every draw that shows it: how many rows the question has, and room for how many.
pub fn fit_question(app: &mut App, total: usize, room: usize) {
    if let Some(add) = app.add_file.as_mut() {
        (add.reading.total, add.reading.room) = (total, room);
        add.reading.top = add.reading.top.min(add.reading.last_top());
    }
}

// After every draw. In a window that is too small nobody could read it.
pub fn saw_question(app: &mut App, drawn: bool) {
    let now = app.now;
    if let Some(add) = app.add_file.as_mut() {
        let is_shown = drawn && matches!(add.stage, AddStage::Programs(..));
        if is_shown {
            add.reading.seen = add.reading.reach();
        }
        let is_asked = is_shown && add.is_read();
        add.quiet_since = is_asked.then(|| add.quiet_since.unwrap_or(now));
    }
}

// What is not seen stays: without it the path would be the one of another file.
pub fn paste_path(app: &mut App, text: &str) {
    let Some(add) = app.add_file.as_mut() else {
        return;
    };
    if matches!(add.stage, AddStage::Typing | AddStage::Refused(_)) {
        let room = MAX_TYPED.saturating_sub(add.typed.chars().count());
        let text = text.chars().filter(|c| !c.is_control());
        add.typed.extend(text.take(room));
        add.stage = AddStage::Typing;
    }
}

// The answer to a `Look`. One that the box does not wait for changes nothing.
pub fn apply_looked(app: &mut App, look: u64, path: &Path, result: Result<Logins, String>) {
    let waits = |add: &&mut AddFile| {
        add.look == look && matches!(&add.stage, AddStage::Reading(p) if p == path)
    };
    let Some(add) = app.add_file.as_mut().filter(waits) else {
        return;
    };
    match result {
        Ok(logins) if logins == Logins::default() => save(app, path.to_owned()),
        Ok(logins) => {
            add.stage = AddStage::Programs(path.to_owned(), logins);
            add.quiet_since = None;
        }
        Err(why) => add.stage = AddStage::Refused(why),
    }
}

// The answer to an `Add`. A context switch may have closed the box, so the reason of a failure then
// waits for the next picker.
pub fn apply_file_added(app: &mut App, path: &Path, marks: Marks, error: Option<String>) {
    apply_marks(app, marks);
    let waits = |add: &&mut AddFile| matches!(&add.stage, AddStage::Saving(p) if p == path);
    let add = app.add_file.as_mut().filter(waits);
    match (add, error) {
        (Some(add), Some(why)) => add.stage = AddStage::Refused(why),
        (Some(_), None) => {
            (app.add_file, app.file_error) = (None, None);
            app.file_added_at = Some(app.now);
            if let Some(p) = app.contexts.as_mut() {
                p.wanted = Some(path.to_owned());
            }
        }
        (None, error) => app.file_error = error,
    }
}
// --- END FEATURE: add-file ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{contexts, handle_key, handle_paste, open_contexts, reset_for_context};
    use crate::k8s::{AddedContexts, Clashes, ContextId};
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers};

    const PATH: &str = "/c/new.yaml";

    fn press(a: &mut App, code: KeyCode) {
        handle_key(a, KeyEvent::from(code));
    }

    fn type_text(a: &mut App, text: &str) {
        text.chars().for_each(|c| press(a, KeyCode::Char(c)));
    }

    fn listed(files: &[&str]) -> contexts::Listed {
        let file = |path: &&str| AddedContexts {
            path: path.into(),
            names: Ok(vec!["dev".into(), "prod".into()]),
            open_to_others: false,
        };
        (files.iter().map(file).collect(), None)
    }

    fn read_again(a: &mut App, files: &[&str]) {
        let own = Ok((vec!["own".into()], Clashes::new()));
        open_contexts(a, own, listed(files), "own");
    }

    fn picker() -> App {
        let mut a = App::default();
        read_again(&mut a, &["/c/a.yaml"]);
        a
    }

    fn asking() -> App {
        let mut a = picker();
        press(&mut a, KeyCode::Char('A'));
        assert!(a.add_file.is_some(), "`A` opens the box");
        a
    }

    // The path is typed and `Enter` was pressed.
    fn reading() -> App {
        let mut a = asking();
        handle_paste(&mut a, PATH);
        press(&mut a, KeyCode::Enter);
        assert!(is_look(a.file_request.take()));
        assert_eq!(stage(&a), &AddStage::Reading(PATH.into()));
        a
    }

    fn is_look(request: Option<FileRequest>) -> bool {
        matches!(request, Some(FileRequest::Look(_, path)) if path == Path::new(PATH))
    }

    // To the latest look.
    fn answer(a: &mut App, path: &str, result: Result<Logins, String>) {
        let look = a.look_ids;
        apply_looked(a, look, Path::new(path), result);
    }

    fn wait(a: &mut App, millis: i64) {
        a.now += SignedDuration::from_millis(millis);
    }

    fn logins() -> Logins {
        Logins {
            programs: vec!["aws".into()],
            ..Logins::default()
        }
    }

    fn stage(a: &App) -> &AddStage {
        &a.add_file.as_ref().expect("the box is open").stage
    }

    fn typed(a: &App) -> &str {
        &a.add_file.as_ref().expect("the box is open").typed
    }

    fn is_back_in_picker(a: &App) -> bool {
        a.add_file.is_none() && a.contexts.is_some() && a.file_request.is_none()
    }

    #[test]
    fn every_letter_is_text_and_only_ctrl_c_quits() {
        let mut a = asking();
        type_text(&mut a, "/q?CxYAD:p");
        press(&mut a, KeyCode::Backspace);
        assert_eq!(typed(&a), "/q?CxYAD:");
        assert!(!a.quit && !a.help && a.copy_request.is_none() && !a.contexts_request);
        assert!(a.file_request.is_none() && a.name_prompt.is_none() && a.forgetting.is_none());
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        handle_key(&mut a, ctrl_c);
        assert!(a.quit);
    }

    #[test]
    fn a_paste_is_text_without_its_line_breaks_and_adds_nothing_by_itself() {
        let mut a = asking();
        handle_paste(&mut a, "/c/new\x1b.yaml\r\n");
        assert_eq!(typed(&a), "/c/new.yaml");
        assert_eq!(stage(&a), &AddStage::Typing);
        assert!(a.file_request.is_none());
        // Not dropped: without it the path would be the one of another file.
        handle_paste(&mut a, "\u{200b}");
        assert_eq!(typed(&a), "/c/new.yaml\u{200b}");
        // Only typing takes a paste, and no filter behind the box does.
        let mut a = reading();
        handle_paste(&mut a, "x");
        assert_eq!(typed(&a), PATH);
        assert!(a.filter.is_empty());
    }

    #[test]
    fn a_bad_path_is_refused_with_its_text_and_stays_for_editing() {
        let whole = "Type the whole path, starting with / or ~/.";
        for (path, why) in [
            ("", whole),
            ("clusters/a.yaml", whole),
            ("~me/a.yaml", whole),
            (
                "/c/a\u{200b}.yaml",
                "The path has a character that cannot be seen.",
            ),
        ] {
            let mut a = asking();
            handle_paste(&mut a, path);
            press(&mut a, KeyCode::Enter);
            assert_eq!(stage(&a), &AddStage::Refused(why.into()), "{path:?}");
            assert_eq!(typed(&a), path);
            assert!(a.file_request.is_none());
            press(&mut a, KeyCode::Char('x'));
            assert_eq!(stage(&a), &AddStage::Typing);
        }
    }

    // A path that was cut without a word could be the one of another file.
    #[test]
    fn a_path_over_400_characters_is_refused_however_it_came_in() {
        let longest = format!("/{}", "x".repeat(399));
        let mut a = asking();
        type_text(&mut a, &longest);
        press(&mut a, KeyCode::Enter);
        assert_eq!(stage(&a), &AddStage::Reading(longest.clone().into()));

        let too_long = AddStage::Refused("The path is longer than 400 characters.".into());
        let mut a = asking();
        type_text(&mut a, &format!("{longest}x"));
        press(&mut a, KeyCode::Enter);
        assert_eq!(stage(&a), &too_long);
        let mut a = asking();
        handle_paste(&mut a, &format!("{longest}x"));
        press(&mut a, KeyCode::Enter);
        assert_eq!(stage(&a), &too_long);
    }

    #[test]
    fn esc_goes_back_to_the_picker_from_every_stage_but_saving() {
        let mut asked = reading();
        answer(&mut asked, PATH, Ok(logins()));
        assert_eq!(stage(&asked), &AddStage::Programs(PATH.into(), logins()));
        for mut a in [asking(), reading(), asked] {
            press(&mut a, KeyCode::Esc);
            assert!(is_back_in_picker(&a));
        }
    }

    #[test]
    fn a_file_that_logs_in_by_a_program_needs_a_second_enter() {
        let mut a = reading();
        // The first one again, held down.
        press(&mut a, KeyCode::Enter);
        assert!(a.file_request.is_none());
        answer(&mut a, PATH, Ok(logins()));
        assert!(a.file_request.is_none(), "it is asked about first");
        for code in [KeyCode::Char('y'), KeyCode::Char('q'), KeyCode::Tab] {
            press(&mut a, code);
            assert_eq!(stage(&a), &AddStage::Programs(PATH.into(), logins()));
        }
        saw_question(&mut a, true);
        wait(&mut a, 1000);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.file_request, Some(FileRequest::Add(PATH.into())));
        assert_eq!(stage(&a), &AddStage::Saving(PATH.into()));

        let mut a = reading();
        answer(&mut a, PATH, Ok(Logins::default()));
        assert_eq!(a.file_request, Some(FileRequest::Add(PATH.into())));
    }

    // `Enter` held down, pressed twice, or sent twice by a paste without brackets.
    #[test]
    fn an_enter_from_before_the_question_was_read_does_not_answer_it() {
        let mut a = reading();
        answer(&mut a, PATH, Ok(logins()));
        wait(&mut a, 5000);
        press(&mut a, KeyCode::Enter);
        assert!(a.file_request.is_none(), "it was never on the screen");
        saw_question(&mut a, false);
        wait(&mut a, 5000);
        press(&mut a, KeyCode::Enter);
        assert!(a.file_request.is_none(), "the window is too small for it");
        saw_question(&mut a, true);
        for millis in [660, 30, 30, 900, 999] {
            wait(&mut a, millis);
            press(&mut a, KeyCode::Enter);
            saw_question(&mut a, true);
            assert!(a.file_request.is_none(), "{millis}");
        }
        wait(&mut a, 1000);
        press(&mut a, KeyCode::Enter);
        assert_eq!(a.file_request, Some(FileRequest::Add(PATH.into())));
    }

    // `Enter` was pressed, the list could not be written, and the file has other logins now.
    #[test]
    fn a_second_question_in_the_same_box_is_read_from_its_start() {
        let ask = |a: &mut App| {
            answer(a, PATH, Ok(logins()));
            fit_question(a, 20, 10);
            saw_question(a, true);
        };
        let mut a = reading();
        ask(&mut a);
        for _ in 0..10 {
            press(&mut a, KeyCode::Char('j'));
            saw_question(&mut a, true);
        }
        assert_eq!(a.add_file.as_ref().unwrap().top(), 10);
        wait(&mut a, 1000);
        press(&mut a, KeyCode::Enter);
        assert_eq!(stage(&a), &AddStage::Saving(PATH.into()));
        let why = Some("full".into());
        apply_file_added(&mut a, Path::new(PATH), Marks::default(), why);
        press(&mut a, KeyCode::Enter);
        a.file_request = None;
        ask(&mut a);
        let add = a.add_file.as_ref().unwrap();
        assert!(add.top() == 0 && !add.is_read());
        wait(&mut a, 5000);
        press(&mut a, KeyCode::Enter);
        assert!(a.file_request.is_none());
    }

    // The file may have changed since: its new program must not go unasked.
    #[test]
    fn the_answer_to_an_older_look_at_the_same_path_does_not_count() {
        let mut a = reading();
        let older = a.look_ids;
        press(&mut a, KeyCode::Esc);
        press(&mut a, KeyCode::Char('A'));
        handle_paste(&mut a, PATH);
        press(&mut a, KeyCode::Enter);
        a.file_request = None;
        apply_looked(&mut a, older, Path::new(PATH), Ok(Logins::default()));
        assert_eq!(stage(&a), &AddStage::Reading(PATH.into()));
        assert!(a.file_request.is_none());
        reset_for_context(&mut a, "other".into());
        assert!(a.look_ids > older, "a reset would make it look current");
    }

    fn saving() -> App {
        let mut a = reading();
        answer(&mut a, PATH, Ok(Logins::default()));
        a.file_request = None;
        a
    }

    #[test]
    fn while_it_is_saved_only_ctrl_c_works() {
        let mut a = saving();
        for code in [KeyCode::Esc, KeyCode::Enter, KeyCode::Char('q')] {
            press(&mut a, code);
            assert_eq!(stage(&a), &AddStage::Saving(PATH.into()), "{code:?}");
        }
        assert!(!a.quit && a.file_request.is_none());
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        handle_key(&mut a, ctrl_c);
        assert!(a.quit);
    }

    #[test]
    fn an_answer_counts_only_while_the_box_waits_for_that_path() {
        let look = |a: &mut App, path: &str| {
            answer(a, path, Ok(Logins::default()));
        };
        let mut a = reading();
        look(&mut a, "/c/other.yaml");
        assert_eq!(stage(&a), &AddStage::Reading(PATH.into()));
        assert!(a.file_request.is_none());
        press(&mut a, KeyCode::Esc);
        look(&mut a, PATH);
        assert!(is_back_in_picker(&a));
        press(&mut a, KeyCode::Char('A'));
        answer(&mut a, PATH, Err("late".into()));
        assert_eq!(stage(&a), &AddStage::Typing);
        assert_eq!(typed(&a), "", "a new box is empty");
    }

    #[test]
    fn a_letter_with_ctrl_is_no_text() {
        let mut a = asking();
        type_text(&mut a, "/a");
        for c in ['u', 'w', 'a', 'h'] {
            handle_key(
                &mut a,
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL),
            );
        }
        // AltGr on some terminals.
        let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        handle_key(&mut a, KeyEvent::new(KeyCode::Char('@'), alt_gr));
        assert_eq!(typed(&a), "/a@");
    }

    #[test]
    fn a_refused_file_leaves_the_path_and_can_be_tried_again() {
        let mut a = reading();
        answer(&mut a, PATH, Err("why".into()));
        assert_eq!(stage(&a), &AddStage::Refused("why".into()));
        assert_eq!(typed(&a), PATH);
        press(&mut a, KeyCode::Enter);
        assert!(is_look(a.file_request.take()));
    }

    #[test]
    fn after_adding_the_picker_goes_to_the_first_context_of_the_file() {
        let mut a = saving();
        apply_file_added(&mut a, Path::new(PATH), Marks::default(), None);
        assert!(is_back_in_picker(&a));
        let at = |a: &App| {
            let p = a.contexts.as_ref().unwrap();
            p.names[p.at].id.clone()
        };
        let first = ContextId {
            file: Some(PATH.into()),
            name: "dev".into(),
        };
        // A read from before the change comes first.
        read_again(&mut a, &["/c/a.yaml"]);
        assert_eq!(at(&a), "own".into());
        read_again(&mut a, &["/c/a.yaml", PATH]);
        assert_eq!(at(&a), first);
        press(&mut a, KeyCode::Char('g'));
        read_again(&mut a, &["/c/a.yaml", PATH]);
        assert_eq!(at(&a), "own".into(), "only once");

        // The key of the user counts more than the file.
        let mut a = saving();
        apply_file_added(&mut a, Path::new(PATH), Marks::default(), None);
        press(&mut a, KeyCode::Char('j'));
        read_again(&mut a, &["/c/a.yaml", PATH]);
        assert_eq!(at(&a).file, Some("/c/a.yaml".into()));
    }

    // Held down, it would leave the current context for the new one.
    #[test]
    fn the_enter_that_added_the_file_does_not_pick_a_context_too() {
        let mut a = saving();
        apply_file_added(&mut a, Path::new(PATH), Marks::default(), None);
        read_again(&mut a, &["/c/a.yaml", PATH]);
        for millis in [660, 30, 999] {
            wait(&mut a, millis);
            press(&mut a, KeyCode::Enter);
            assert!(
                a.switch_request.is_none() && a.contexts.is_some(),
                "{millis}"
            );
        }
        wait(&mut a, 1000);
        press(&mut a, KeyCode::Enter);
        let asked = a.switch_request.expect("a new Enter picks");
        assert_eq!(asked.file, Some(PATH.into()));
    }

    #[test]
    fn a_file_that_was_not_added_says_why_in_the_box_or_in_the_next_picker() {
        let mut a = saving();
        apply_file_added(
            &mut a,
            Path::new(PATH),
            Marks::default(),
            Some("full".into()),
        );
        assert_eq!(stage(&a), &AddStage::Refused("full".into()));
        assert_eq!((typed(&a), &a.file_error), (PATH, &None));

        let mut a = saving();
        reset_for_context(&mut a, "other".into());
        assert!(a.add_file.is_none(), "a context switch closes the box");
        let path = Path::new(PATH);
        apply_file_added(&mut a, path, Marks::default(), Some("full".into()));
        assert_eq!(a.file_error.as_deref(), Some("full"));
        assert!(a.add_file.is_none());
        apply_file_added(&mut a, path, Marks::default(), None);
        assert_eq!(a.file_error, None);
    }

    #[test]
    fn a_is_not_offered_while_the_list_cannot_be_read_or_under_the_help() {
        let mut a = App::default();
        let unread = (vec![], Some("X could not be read.".to_owned()));
        open_contexts(&mut a, Ok((vec!["own".into()], Clashes::new())), unread, "");
        press(&mut a, KeyCode::Char('A'));
        assert!(a.add_file.is_none());
        let mut a = picker();
        press(&mut a, KeyCode::Char('?'));
        press(&mut a, KeyCode::Char('A'));
        assert!(a.add_file.is_none());
        // Also without any row.
        let mut a = App::default();
        open_contexts(&mut a, Err("none".into()), Default::default(), "");
        press(&mut a, KeyCode::Char('A'));
        assert!(a.add_file.is_some());
    }
}
