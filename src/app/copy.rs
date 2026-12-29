use super::{App, say};
use crate::k8s::Mark;

// --- START FEATURE: copy-text ---
// Only the `$` line comes here, never the text of a view: that may hold a revealed value.
// A text is copied whole or not at all: a command that was cut is another command.
pub const COPY_MAX: usize = 4096;

pub fn copy_text(text: &str) -> Result<String, String> {
    // Not `strip_control`: it also redraws letters and emoji for the screen, and a typed filter with
    // other letters finds something else.
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if text.len() > COPY_MAX {
        return Err(format!(
            "Not copied: the text is longer than {COPY_MAX} bytes."
        ));
    }
    Ok(text)
}

pub(super) fn ask_copy(app: &mut App, text: &str) {
    match copy_text(text) {
        // An empty sequence would clear the clipboard.
        Ok(text) => app.copy_request = Some(text).filter(|t| !t.is_empty()),
        Err(why) => say(app, Mark::None, &why),
    }
}

// The terminal gives no answer, so this never says that the text was copied.
pub fn copy_told(app: &mut App, text: &str, sent: &std::io::Result<()>) {
    match sent {
        Ok(()) => say(
            app,
            Mark::None,
            &format!("Sent to your terminal to copy: {text}"),
        ),
        Err(err) => say(app, Mark::Error, &format!("Not copied: {err}")),
    }
}
// --- END FEATURE: copy-text ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Status, clear_status, saw_status};
    use crate::theme::{Flavour, theme};

    const TOO_LONG: &str = "Not copied: the text is longer than 4096 bytes.";

    fn app() -> App {
        App::new(theme(Flavour::Mocha, true), "kind".into(), "s".into())
    }

    fn said(a: &App) -> Option<(Option<Mark>, &str)> {
        a.status.as_ref().map(|s| (s.mark, s.text.as_str()))
    }

    #[test]
    fn only_a_whole_text_of_at_most_4096_bytes_is_copied_without_control_characters() {
        let too_long = || Err(TOO_LONG.to_owned());
        for (text, want) in [
            ("kubectl get pods".to_owned(), Ok("kubectl get pods".into())),
            (
                "a\x1b]52;c;eA==\x07b\r\nc\td".into(),
                Ok("a]52;c;eA==bcd".into()),
            ),
            (String::new(), Ok(String::new())),
            ("x".repeat(4096), Ok("x".repeat(4096))),
            ("x".repeat(4097), too_long()),
            // `é` has two bytes: the limit counts them, and no half of one is left.
            (
                format!("{}é", "x".repeat(4094)),
                Ok(format!("{}é", "x".repeat(4094))),
            ),
            (format!("{}é", "x".repeat(4095)), too_long()),
            // What is taken out does not count.
            (format!("{}\n", "x".repeat(4096)), Ok("x".repeat(4096))),
        ] {
            assert_eq!(copy_text(&text), want, "{} bytes", text.len());
        }
    }

    #[test]
    fn a_text_that_is_too_long_or_empty_is_no_request() {
        let mut a = app();
        ask_copy(&mut a, "kubectl get pods");
        assert_eq!(a.copy_request.take().as_deref(), Some("kubectl get pods"));
        assert_eq!(said(&a), None, "nothing is said before it was sent");
        ask_copy(&mut a, &"x".repeat(4097));
        assert_eq!(a.copy_request, None);
        assert_eq!(said(&a), Some((Some(Mark::None), TOO_LONG)));
        let mut a = app();
        ask_copy(&mut a, "");
        assert!(a.copy_request.is_none() && a.status.is_none());
    }

    #[test]
    fn what_became_of_it_is_said_until_the_next_key_and_never_that_it_was_copied() {
        let failed = || Err(std::io::Error::other("the pipe is broken"));
        for (sent, mark, text) in [
            (
                Ok(()),
                Mark::None,
                "Sent to your terminal to copy: kubectl get pods -A",
            ),
            (failed(), Mark::Error, "Not copied: the pipe is broken"),
        ] {
            let mut a = app();
            copy_told(&mut a, "kubectl get pods -A", &sent);
            assert_eq!(said(&a), Some((Some(mark), text)));
            assert!(!text.replace("Not copied", "").contains("copied"));
            saw_status(&mut a, true);
            clear_status(&mut a);
            assert_eq!(said(&a), None);
        }
    }

    #[test]
    fn a_failure_that_was_not_on_the_screen_yet_keeps_its_mark() {
        let mut a = app();
        a.status = Some(Status {
            mark: Some(Mark::Error),
            text: "disk full".into(),
            seen: false,
        });
        copy_told(&mut a, "x", &Ok(()));
        let text = "disk full. Sent to your terminal to copy: x";
        assert_eq!(said(&a), Some((Some(Mark::Error), text)));
    }
}
