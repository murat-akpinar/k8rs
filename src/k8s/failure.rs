use std::error::Error;
use std::iter::successors;

use kube::client::AuthError;

use super::{NOT_UNDERSTOOD, bounded, error_text, unsupported_proxy};

#[derive(Clone, Debug, PartialEq)]
pub enum ApiFailure {
    LoginExpired,
    Denied,
    NotFound,
    Unreachable,
    // One object the open watch could not read; the watch itself goes on.
    Unreadable,
    Other(String),
}

impl ApiFailure {
    // A 403 or 404 does not fix itself, so only `r` asks again; the rest are tried every 30 s.
    pub fn retries_on_its_own(&self) -> bool {
        !matches!(self, Self::Denied | Self::NotFound)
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
    use kube::Error::{Api, Auth, HyperError, ReadEvents, SerdeError, Service};
    let has_auth = successors(Some(err as &(dyn Error + 'static)), |e| (*e).source())
        .any(|e| e.is::<AuthError>());
    match err {
        _ if has_auth => ApiFailure::LoginExpired,
        Api(status) => match status.code {
            401 => ApiFailure::LoginExpired,
            403 => ApiFailure::Denied,
            404 => ApiFailure::NotFound,
            _ => ApiFailure::Other(bounded(&status.message)),
        },
        Auth(_) => ApiFailure::LoginExpired,
        HyperError(_) | Service(_) | ReadEvents(_) => ApiFailure::Unreachable,
        SerdeError(_) => ApiFailure::Other(NOT_UNDERSTOOD.into()),
        other => ApiFailure::Other(
            unsupported_proxy(other).unwrap_or_else(|| bounded(&other.to_string())),
        ),
    }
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
        ApiFailure::Denied => Loaded::Denied {
            verb: verb.into(),
            resource: resource.into(),
        },
        ApiFailure::NotFound => Loaded::NotInstalled,
        ApiFailure::LoginExpired => Loaded::LoginExpired,
        ApiFailure::Unreachable | ApiFailure::Unreadable | ApiFailure::Other(_) => {
            Loaded::Failed(failure.text.clone())
        }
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

    pub fn from_error(err: &anyhow::Error) -> Self {
        let Some(kube) = err.chain().find_map(|e| e.downcast_ref::<kube::Error>()) else {
            let text = error_text(err);
            return Self {
                kind: ApiFailure::Other(text.clone()),
                text,
            };
        };
        let kind = classify(kube);
        let text = match kube {
            kube::Error::Api(status) if !status.message.is_empty() => bounded(&status.message),
            _ if kind == ApiFailure::Unreachable => bounded(&err.root_cause().to_string()),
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
    fn only_unreachable_login_and_other_failures_retry_on_their_own() {
        assert!(ApiFailure::Unreachable.retries_on_its_own());
        assert!(ApiFailure::LoginExpired.retries_on_its_own());
        assert!(ApiFailure::Other(String::new()).retries_on_its_own());
        assert!(!ApiFailure::Denied.retries_on_its_own());
        assert!(!ApiFailure::NotFound.retries_on_its_own());
    }
}
