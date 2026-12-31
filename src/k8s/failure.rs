use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::iter::successors;

use kube::client::AuthError;

use super::{
    ClientPanic, NOT_UNDERSTOOD, bounded_message, broken_credential, error_text, unsupported_proxy,
};

#[derive(Clone, Debug, PartialEq)]
pub enum ApiFailure {
    LoginExpired,
    // The login program of the kubeconfig gave no login.
    LoginNeeded,
    // It gave one, and the API server answered 401.
    LoginRefused,
    // The client could not be built, after a login program ran or most likely because of the token.
    NoClient,
    Denied,
    // Of the pods, first in all namespaces and then in this one.
    DeniedIn(String),
    NotFound,
    Unreachable,
    // One object the open watch could not read; the watch itself goes on.
    Unreadable,
    Other(String),
}

impl ApiFailure {
    // A 403 or 404 does not fix itself, and each try of a login program may open a browser, so only
    // `r` asks again; the rest are tried every 30 s.
    pub fn retries_on_its_own(&self) -> bool {
        !matches!(
            self,
            Self::Denied
                | Self::DeniedIn(_)
                | Self::NotFound
                | Self::LoginNeeded
                | Self::LoginRefused
                | Self::NoClient
        )
    }
}

// On the error of a pod list: the namespace it was read in after all of them were denied.
#[derive(Debug)]
pub struct TriedIn(pub String);

impl Display for TriedIn {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "list pods in namespace {}", self.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: ApiFailure,
    pub text: String,
}

// --- START FEATURE: classify-failure ---
// Every error screen and the watcher's stop-on-403 go through here. Auth errors can carry an
// exec plugin's output (tokens), so they never reach `Other`; the text is already stripped.
pub fn classify(err: &kube::Error) -> ApiFailure {
    use kube::Error::{
        Api, Auth, HyperError, InferKubeconfig, ReadEvents, RustlsTls, SerdeError, Service,
    };
    let auth = successors(Some(err as &(dyn Error + 'static)), |e| (*e).source())
        .find_map(|e| e.downcast_ref::<AuthError>());
    let has_auth = auth.is_some();
    match err {
        _ if auth.is_some_and(is_login_program) => ApiFailure::LoginNeeded,
        _ if has_auth => ApiFailure::LoginExpired,
        Api(status) => match status.code {
            401 => ApiFailure::LoginExpired,
            403 => ApiFailure::Denied,
            404 => ApiFailure::NotFound,
            _ => ApiFailure::Other(bounded_message(Some(&status.message))),
        },
        Auth(_) => ApiFailure::LoginExpired,
        HyperError(_) | Service(_) | ReadEvents(_) => ApiFailure::Unreachable,
        SerdeError(_) => ApiFailure::Other(NOT_UNDERSTOOD.into()),
        RustlsTls(tls) if let Some(text) = broken_credential(tls) => ApiFailure::Other(text),
        InferKubeconfig(err) if let Some(text) = broken_credential(err) => ApiFailure::Other(text),
        other => ApiFailure::Other(
            unsupported_proxy(other).unwrap_or_else(|| bounded_message(Some(&other.to_string()))),
        ),
    }
}

// It ran and gave nothing that can be used. Not `AuthExecStart`: what kube starts is k8rs itself
// (`login.rs`).
fn is_login_program(err: &AuthError) -> bool {
    use AuthError::{
        AuthExecParse, AuthExecRun, ExecPluginFailed, InvalidBearerToken,
        MalformedTokenExpirationDate, UnrefreshableTokenResponse,
    };
    matches!(
        err,
        AuthExecRun { .. }
            | AuthExecParse(_)
            | ExecPluginFailed
            | InvalidBearerToken(_)
            | MalformedTokenExpirationDate(_)
            | UnrefreshableTokenResponse
    )
}
// --- END FEATURE: classify-failure ---

// --- START FEATURE: loaded-state ---
// One list or watch result per kind, so a denied or missing kind shows its own state
// instead of failing the screen. Never used for a `get` of one object: its 404 means "deleted".
#[derive(Clone, Debug, PartialEq)]
pub enum Loaded<T> {
    Ready(T),
    Denied { verb: String, resource: String },
    NotInstalled,
    LoginExpired,
    Failed(String),
}

pub fn loaded_failure<T>(failure: &Failure, verb: &str, resource: &str) -> Loaded<T> {
    match failure.kind {
        ApiFailure::Denied | ApiFailure::DeniedIn(_) => Loaded::Denied {
            verb: verb.into(),
            resource: resource.into(),
        },
        ApiFailure::NotFound => Loaded::NotInstalled,
        ApiFailure::LoginExpired | ApiFailure::LoginNeeded | ApiFailure::LoginRefused => {
            Loaded::LoginExpired
        }
        ApiFailure::Unreachable
        | ApiFailure::Unreadable
        | ApiFailure::NoClient
        | ApiFailure::Other(_) => Loaded::Failed(failure.text.clone()),
    }
}

impl<T> Loaded<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Loaded<U> {
        match self {
            Self::Ready(value) => Loaded::Ready(f(value)),
            Self::Denied { verb, resource } => Loaded::Denied { verb, resource },
            Self::NotInstalled => Loaded::NotInstalled,
            Self::LoginExpired => Loaded::LoginExpired,
            Self::Failed(text) => Loaded::Failed(text),
        }
    }
}
// --- END FEATURE: loaded-state ---

impl Failure {
    pub fn is_unreadable(&self) -> bool {
        self.kind == ApiFailure::Unreadable
    }

    // The server refused, or there was no login to ask with; not a connection that failed or broke.
    pub fn is_refusal(err: &anyhow::Error) -> bool {
        let kube = err.chain().find_map(|e| e.downcast_ref::<kube::Error>());
        kube.is_some_and(|e| classify(e) != ApiFailure::Unreachable)
    }

    // Of a client that was built after a login program ran: a new try would run it again.
    pub fn after_login(err: &anyhow::Error) -> Self {
        let mut failure = Self::from_error(err);
        if failure.kind.retries_on_its_own() {
            failure.kind = ApiFailure::NoClient;
        }
        failure
    }

    // Only `r` lets the login program run again.
    pub fn waits_for_login(&self) -> bool {
        matches!(
            self.kind,
            ApiFailure::LoginNeeded | ApiFailure::LoginRefused
        )
    }

    // Of a log: the API server took the login, and the kubelet refused the API server. The words are
    // those of `NewGenericServerResponse` (k8s.io/apimachinery); its own 401 says `Unauthorized`.
    pub fn is_of_the_node(&self) -> bool {
        self.text
            .starts_with("the server has asked for the client to provide credentials")
    }

    // In a context with a login program kube may run it again for every request.
    pub fn of_login(mut self, has_program: bool) -> Self {
        if has_program && self.kind == ApiFailure::LoginExpired {
            self.kind = ApiFailure::LoginRefused;
        }
        self
    }

    pub fn from_error(err: &anyhow::Error) -> Self {
        let Some(kube) = err.chain().find_map(|e| e.downcast_ref::<kube::Error>()) else {
            let text = error_text(err);
            let kind = if err.is::<ClientPanic>() {
                ApiFailure::NoClient
            } else {
                ApiFailure::Other(text.clone())
            };
            return Self { kind, text };
        };
        let kind = match (classify(kube), err.downcast_ref::<TriedIn>()) {
            (ApiFailure::Denied, Some(tried)) => ApiFailure::DeniedIn(tried.0.clone()),
            (kind, _) => kind,
        };
        let text = match kube {
            kube::Error::Api(status) if !status.message.is_empty() => {
                bounded_message(Some(&status.message))
            }
            _ if kind == ApiFailure::Unreachable => {
                bounded_message(Some(&err.root_cause().to_string()))
            }
            _ => error_text(err),
        };
        Self { kind, text }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error as IoError, ErrorKind};

    fn api(code: u16, message: &str) -> kube::Error {
        let status = kube::core::Status::failure(message, "Reason").with_code(code);
        kube::Error::Api(Box::new(status))
    }

    fn transport(kind: ErrorKind) -> kube::Error {
        kube::Error::Service(Box::new(IoError::from(kind)))
    }

    #[test]
    fn classifies_http_statuses() {
        assert_eq!(classify(&api(401, "x")), ApiFailure::LoginExpired);
        assert_eq!(classify(&api(403, "x")), ApiFailure::Denied);
        assert_eq!(classify(&api(404, "x")), ApiFailure::NotFound);
        assert_eq!(
            classify(&api(500, "boom\x1b[2J")),
            ApiFailure::Other("boom[2J".into())
        );
    }

    #[test]
    fn loaded_failure_maps_each_api_failure() {
        let of = |kind, text: &str| {
            let failure = Failure {
                kind,
                text: text.into(),
            };
            loaded_failure::<u8>(&failure, "list", "deployments")
        };
        assert_eq!(of(ApiFailure::LoginExpired, "x"), Loaded::LoginExpired);
        assert_eq!(of(ApiFailure::NotFound, "x"), Loaded::NotInstalled);
        assert_eq!(
            of(ApiFailure::Denied, "x"),
            Loaded::Denied {
                verb: "list".into(),
                resource: "deployments".into()
            }
        );
        assert_eq!(
            of(ApiFailure::Unreachable, "refused"),
            Loaded::Failed("refused".into())
        );
        assert_eq!(
            of(ApiFailure::Other("boom".into()), "boom"),
            Loaded::Failed("boom".into())
        );
    }

    #[test]
    fn a_kube_error_becomes_the_state_of_its_list() {
        let load = |r: Result<u8, kube::Error>| match r {
            Ok(value) => Loaded::Ready(value).map(|n| n + 1),
            Err(e) => {
                let failure = Failure::from_error(&e.into());
                loaded_failure::<u8>(&failure, "list", "deployments").map(|n| n + 1)
            }
        };
        assert_eq!(load(Ok(1)), Loaded::Ready(2));
        assert_eq!(load(Err(api(401, "x"))), Loaded::LoginExpired);
        assert_eq!(
            load(Err(api(403, "x"))),
            Loaded::Denied {
                verb: "list".into(),
                resource: "deployments".into()
            }
        );
        assert_eq!(load(Err(api(404, "x"))), Loaded::NotInstalled);
        assert_eq!(
            load(Err(api(500, "boom\x1b[2J"))),
            Loaded::Failed("boom[2J".into())
        );
        let Loaded::Failed(text) = load(Err(transport(ErrorKind::TimedOut))) else {
            panic!("a timeout is Failed");
        };
        assert!(!text.is_empty() && !text.chars().any(char::is_control));
    }

    #[test]
    fn classifies_connection_refused_and_timeouts_as_unreachable() {
        for kind in [ErrorKind::ConnectionRefused, ErrorKind::TimedOut] {
            assert_eq!(classify(&transport(kind)), ApiFailure::Unreachable);
        }
    }

    #[test]
    fn auth_errors_are_a_login_problem_and_never_show_their_text() {
        let auth = || AuthError::AuthExecStart(IoError::other("token=secret"));
        for err in [
            kube::Error::Auth(auth()),
            kube::Error::Service(Box::new(auth())),
        ] {
            assert_eq!(classify(&err), ApiFailure::LoginExpired);
            let failure = Failure::from_error(&anyhow::Error::new(err).context("get /version"));
            assert!(!failure.text.contains("secret"), "{}", failure.text);
        }
    }

    #[test]
    fn a_login_program_that_gave_no_login_is_told_apart_and_not_run_again_by_itself() {
        for err in [
            kube::Error::Auth(AuthError::ExecPluginFailed),
            kube::Error::Service(Box::new(AuthError::ExecPluginFailed)),
            kube::Error::Service(Box::new(AuthError::UnrefreshableTokenResponse)),
            kube::Error::Auth(AuthError::MalformedTokenExpirationDate(
                "soon".parse::<k8s_openapi::jiff::Timestamp>().unwrap_err(),
            )),
        ] {
            assert_eq!(classify(&err), ApiFailure::LoginNeeded);
        }
        assert!(!ApiFailure::LoginNeeded.retries_on_its_own());
        let of = loaded_failure::<()>(
            &Failure {
                kind: ApiFailure::LoginNeeded,
                text: "x".into(),
            },
            "list",
            "pods",
        );
        assert_eq!(of, Loaded::LoginExpired);
    }

    // kube runs the program several times for one client, so an earlier run may have opened a browser.
    #[test]
    fn no_failure_after_a_login_program_ran_is_tried_again_by_itself() {
        let start = || AuthError::AuthExecStart(IoError::other("token=secret"));
        for (err, text) in [
            (anyhow::anyhow!("no luck"), "no luck"),
            (
                kube::Error::Auth(start()).into(),
                "authentication with the kubeconfig's credentials failed",
            ),
        ] {
            let failure = Failure::after_login(&err);
            assert!(!failure.kind.retries_on_its_own(), "{failure:?}");
            assert_eq!(failure.text, text);
        }
        let needed = kube::Error::Auth(AuthError::ExecPluginFailed).into();
        let failure = Failure::after_login(&needed);
        assert_eq!(failure.kind, ApiFailure::LoginNeeded);
    }

    #[test]
    fn a_login_program_changes_only_what_a_401_does() {
        let of = |code| Failure::from_error(&api(code, "x").into()).of_login(true);
        let refused = of(401);
        assert_eq!(refused.kind, ApiFailure::LoginRefused);
        assert!(!refused.kind.retries_on_its_own() && refused.text == "x");
        assert_eq!(
            loaded_failure::<()>(&refused, "list", "pods"),
            Loaded::LoginExpired
        );
        let token = Failure::from_error(&api(401, "x").into()).of_login(false);
        assert_eq!(token.kind, ApiFailure::LoginExpired);
        assert_eq!(of(403).kind, ApiFailure::Denied);
        assert_eq!(of(500).kind, ApiFailure::Other("x".into()));
    }

    #[test]
    fn a_parse_error_never_shows_a_value_of_the_object() {
        let parse = || {
            let quoted = "invalid type: string \"s3cret\", expected i32";
            kube::Error::SerdeError(k8s_openapi::serde::de::Error::custom(quoted))
        };
        let failure = Failure::from_error(&anyhow::Error::new(parse()).context("list pods"));
        for text in [
            format!("{:?}", classify(&parse())),
            format!("{failure:?}"),
            error_text(&anyhow::Error::new(parse()).context("list namespaces")),
        ] {
            assert!(!text.contains("s3cret"), "{text}");
        }
    }

    #[test]
    fn failure_text_is_the_server_message_the_root_cause_or_the_whole_chain() {
        let denied = anyhow::Error::new(api(403, "pods is forbidden")).context("list pods");
        let failure = Failure::from_error(&denied);
        assert_eq!(failure.kind, ApiFailure::Denied);
        assert_eq!(failure.text, "pods is forbidden");
        let refused =
            anyhow::Error::new(transport(ErrorKind::ConnectionRefused)).context("get /version");
        let failure = Failure::from_error(&refused);
        assert_eq!(failure.kind, ApiFailure::Unreachable);
        assert_eq!(failure.text, "connection refused");
        let plain = Failure::from_error(&anyhow::anyhow!("no luck"));
        assert_eq!(plain.kind, ApiFailure::Other("no luck".into()));
    }

    #[test]
    fn a_servers_message_hides_what_an_event_hides() {
        let denial = "admission webhook \"v.example\" denied the request: mount failed\n\
            Mounting arguments: -t cifs -o password=made-up //nas/share /mnt\nOutput: denied";
        let shown = "admission webhook \"v.example\" denied the request: mount failed\
            Mounting arguments: …Output: denied";
        for code in [403, 500] {
            let failure = Failure::from_error(&api(code, denial).into());
            assert_eq!(failure.text, shown);
        }
        assert_eq!(classify(&api(500, denial)), ApiFailure::Other(shown.into()));
        let address = "https://admin:made-up@nas.example/share";
        for err in [
            anyhow::anyhow!("no answer from {address}"),
            transport_text(address).into(),
        ] {
            let failure = Failure::from_error(&err);
            assert!(
                failure.text.ends_with("https://…@nas.example/share"),
                "{failure:?}"
            );
        }
    }

    fn transport_text(text: &str) -> kube::Error {
        kube::Error::Service(Box::new(IoError::other(text.to_owned())))
    }

    #[test]
    fn only_unreachable_login_and_other_failures_retry_on_their_own() {
        assert!(ApiFailure::Unreachable.retries_on_its_own());
        assert!(ApiFailure::LoginExpired.retries_on_its_own());
        assert!(ApiFailure::Other(String::new()).retries_on_its_own());
        assert!(!ApiFailure::Denied.retries_on_its_own());
        assert!(!ApiFailure::NotFound.retries_on_its_own());
    }
}
