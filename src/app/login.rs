use super::describe::EventsState;
use super::{App, aim, list_failures};
use crate::describe::wrap;
use crate::k8s::{ApiFailure, Failure, ShellCommand};
use crate::ui::command_rows;

// The notice has a space on each side, inside the screen's own.
const NOTICE_MARGIN: u16 = 4;
pub const LOGIN_WAIT: &str = "Waiting for the login program…";
const LOGIN_NEEDED: &str = "Login needed. Run this in another terminal, then press r:";
const TOKEN_REFUSED: &str =
    "Your login has expired. Log in again the way you normally do for this cluster, then press r.";

// A watch needed a new login and its program gave none.
pub fn lose_login(app: &mut App) {
    app.login_lost = true;
    app.login_wait = false;
}

// The server refuses a login that no program gave, such as a token of the kubeconfig. The watches go
// on trying, so this is over once their failures are.
pub fn is_token_refused(app: &App) -> bool {
    let refused = |f: &Failure| f.kind == ApiFailure::LoginExpired;
    app.overview.is_some() && list_failures(app).chain(view_failures(app)).any(refused)
}

// Not of a log: nothing reads it again by itself, so its failure would outlive the refusal.
fn view_failures(app: &App) -> impl Iterator<Item = &Failure> {
    let describe = app.describe.iter().flat_map(|v| {
        let events = match &v.events_state {
            EventsState::Failed(failure) => Some(failure),
            _ => None,
        };
        [v.object_error.as_ref(), events, v.policies.failure()]
    });
    let yaml = app.yaml.iter().map(|v| v.error.as_ref());
    describe.chain(yaml).flatten()
}

pub fn can_log_in(app: &App) -> bool {
    app.login_lost || is_token_refused(app)
}

pub(super) fn login_again(app: &mut App) {
    app.login_lost = false;
    app.login_wait = true;
    app.login_request = true;
}

// The command has rows of its own, without quotes around it: in a pasted `"…"` a shell runs the
// `$(…)` of a name.
pub fn login_rows(app: &App, room: usize) -> Vec<String> {
    if app.login_wait {
        return vec![LOGIN_WAIT.into()];
    }
    // `App.context` is the label, which is a name only without a file.
    let command = match app.kubeconfig {
        Some(_) => aim(app, "kubectl get ns".into()),
        None => ShellCommand::from("kubectl get ns --context").word(&app.context),
    };
    let mut rows = vec![LOGIN_NEEDED.into()];
    rows.extend(command_rows("", &command, room));
    rows
}

// The rows above the tab's body; never cut, because all of it says what to do.
pub fn login_notice(app: &App) -> Vec<String> {
    let room = usize::from(app.width.saturating_sub(NOTICE_MARGIN));
    match app.overview {
        Some(_) if app.login_lost || app.login_wait => login_rows(app, room),
        _ if is_token_refused(app) => wrap(TOKEN_REFUSED, "", "", room),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Tab, apply_load_failure, handle_key, log_rows, reset_for_context, wants_retry,
    };
    use crate::k8s::{ApiFailure, Failure};
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    fn failure(kind: ApiFailure) -> Failure {
        Failure {
            kind,
            text: "x".into(),
        }
    }

    // Connected, and then the login ran out while the Pods tab was open.
    fn ran_out() -> App {
        App {
            overview: Some(crate::k8s::Overview {
                context: "dev".into(),
                server: String::new(),
                k8s_version: String::new(),
                counts: Default::default(),
                namespaces: Ok(Vec::new()),
                created: None,
                certs: Vec::new(),
            }),
            context: "dev".into(),
            tab: Tab::Pods,
            login_lost: true,
            width: 120,
            height: 36,
            ..App::default()
        }
    }

    fn press(app: &mut App, c: char) {
        handle_key(app, KeyEvent::from(KeyCode::Char(c)));
    }

    #[test]
    fn r_asks_for_the_login_again_once_and_only_after_one_that_failed() {
        let mut a = ran_out();
        press(&mut a, 'r');
        assert!(std::mem::take(&mut a.login_request) && a.login_wait && !a.login_lost);
        assert_eq!(login_notice(&a), ["Waiting for the login program…"]);
        press(&mut a, 'r');
        assert!(!a.login_request, "asked again while the program runs");
        lose_login(&mut a);
        assert!(login_notice(&a)[0].starts_with("Login needed."));
        a.login_lost = false;
        press(&mut a, 'r');
        assert!(!a.login_request && login_notice(&a).is_empty());
    }

    #[test]
    fn r_works_over_an_open_view_and_a_detail_but_is_a_letter_in_a_prompt() {
        let mut a = ran_out();
        a.detail = true;
        press(&mut a, 'r');
        assert!(a.login_request);
        for set in [(|a| a.typing = true) as fn(&mut App), |a| a.help = true] {
            let mut a = ran_out();
            set(&mut a);
            press(&mut a, 'r');
            assert!(!a.login_request && a.login_lost);
        }
    }

    #[test]
    fn an_open_view_is_read_again_under_a_new_id_and_keeps_what_it_shows() {
        let mut a = ran_out();
        let subject = || crate::app::Subject::Pod {
            namespace: "lab".into(),
            name: "api".into(),
        };
        a.describe = Some(crate::app::DescribeView {
            id: 0,
            subject: subject(),
            uid: "u1".into(),
            object: None,
            object_error: None,
            events: Vec::new(),
            events_state: crate::app::describe::EventsState::Reading,
            policies: Default::default(),
            deleted: false,
            top: 3,
            search: Default::default(),
        });
        crate::app::renew_view(&mut a);
        let request = a.describe_request.as_ref().unwrap();
        let view = a.describe.as_ref().unwrap();
        assert!(request.id == view.id && view.id > 0 && request.uid == "u1");
        assert!(a.yaml_request.is_none(), "no YAML view is open");
    }

    #[test]
    fn the_notice_is_never_cut_and_takes_its_rows_from_a_view() {
        let mut a = ran_out();
        for width in [120, 80] {
            a.width = width;
            let command = "kubectl get ns --context dev";
            assert_eq!(login_notice(&a), [LOGIN_NEEDED, command]);
        }
        a.context = "c".repeat(100);
        let long = login_notice(&a);
        assert!(long.len() == 3 && long[2].ends_with("c'"), "{long:?}");
        let with = log_rows(&a);
        a.login_lost = false;
        assert_eq!(log_rows(&a), with + 3);
    }

    #[test]
    fn an_old_timer_does_not_ask_for_a_login() {
        let mut a = App::default();
        assert!(apply_load_failure(&mut a, failure(ApiFailure::Unreachable)));
        apply_load_failure(&mut a, failure(ApiFailure::LoginNeeded));
        assert!(!wants_retry(&mut a, true) && !a.timer_pending);
        a.retry_now = true;
        assert!(wants_retry(&mut a, false), "r does");
    }

    #[test]
    fn a_new_login_keeps_the_rows_and_the_cursor_of_the_lists() {
        let mut a = ran_out();
        a.tab = Tab::Resources;
        a.resources.listed = true;
        a.resources.rows = vec![Default::default(), Default::default()];
        a.selected = 1;
        a.detail = true;
        let id = a.resources.id;
        crate::app::renew_view(&mut a);
        assert!((a.resources.rows.len(), a.selected, a.detail) == (2, 1, true));
        assert!(a.resources.id > id && a.kind_request.is_some());
        a.tab = Tab::Analysis;
        a.reports
            .pvcs
            .apply(crate::k8s::KindUpdate::Listed(Vec::new()));
        let id = a.reports.id;
        crate::app::renew_view(&mut a);
        assert!(a.reports.pvcs.state("persistentvolumeclaims").is_some());
        assert!(a.reports.id > id && a.report_request.is_some());
    }

    const TOLD: &str = "Your login has expired. Log in again the way you normally do for this cluster, then press r.";

    fn connected() -> App {
        let mut a = ran_out();
        a.login_lost = false;
        a
    }

    #[test]
    fn a_refused_token_says_what_to_do_until_the_server_takes_it_again() {
        use crate::k8s::KindUpdate;
        let mut a = connected();
        let refused = || KindUpdate::Failed(failure(ApiFailure::LoginExpired));
        crate::app::apply_jobs(&mut a, refused());
        assert_eq!(login_notice(&a), [TOLD]);
        a.width = 80;
        let narrow = login_notice(&a);
        assert!(narrow.len() == 2 && narrow[1].ends_with("press r."));
        crate::app::apply_jobs(&mut a, KindUpdate::Listed(Vec::new()));
        assert!(login_notice(&a).is_empty());
        press(&mut a, 'r');
        assert!(!a.login_request, "nothing is refused any more");
        for other in [ApiFailure::Unreachable, ApiFailure::Denied] {
            crate::app::apply_jobs(&mut a, KindUpdate::Failed(failure(other)));
            assert!(login_notice(&a).is_empty());
        }
    }

    #[test]
    fn a_token_refused_for_a_list_or_a_report_counts_and_r_asks_for_a_new_login() {
        use crate::k8s::{KindUpdate, ReportUpdate};
        let report: fn(&mut App) = |a| {
            let refused = KindUpdate::Failed(failure(ApiFailure::LoginExpired));
            a.reports.apply(ReportUpdate::Csrs(Box::new(refused)));
        };
        let kind: fn(&mut App) = |a| {
            a.tab = Tab::Resources;
            a.resources.error = Some(failure(ApiFailure::LoginExpired));
        };
        for refuse in [report, kind] {
            let mut a = connected();
            refuse(&mut a);
            assert_eq!(login_notice(&a), [TOLD]);
            press(&mut a, 'r');
            assert!(a.login_request);
        }
    }

    #[test]
    fn a_context_name_is_quoted_for_the_shell() {
        let mut a = ran_out();
        a.context = "a; rm b".into();
        assert!(login_rows(&a, 80)[1].ends_with("--context 'a; rm b'"));
    }

    #[test]
    fn the_login_of_an_added_file_names_the_file_and_the_raw_name() {
        let mut a = ran_out();
        let id = crate::k8s::ContextId {
            file: Some("/srv/a b/izmir.yaml".into()),
            name: "a; rm b".into(),
        };
        (a.context, a.raw_context, a.kubeconfig) = (id.label(), id.name, id.file);
        assert_eq!(
            login_rows(&a, 80)[1..],
            ["kubectl --kubeconfig '/srv/a b/izmir.yaml' --context 'a; rm b' get ns"]
        );
    }

    #[test]
    fn a_failed_login_is_asked_for_again_only_with_r_and_the_wait_ends_with_the_answer() {
        let mut a = App::default();
        let needed = || failure(ApiFailure::LoginNeeded);
        assert!(!apply_load_failure(&mut a, needed()), "no timer");
        assert!(!a.login_wait);
        a.retry_now = true;
        assert!(wants_retry(&mut a, false) && a.login_wait);
        apply_load_failure(&mut a, needed());
        assert!(!a.login_wait);
        a.login_wait = true;
        a.login_lost = true;
        a.login_request = true;
        reset_for_context(&mut a, "other".into());
        assert!(!a.login_wait && !a.login_lost && !a.login_request);
    }
}
