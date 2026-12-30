use k8s_openapi::api::certificates::v1::CertificateSigningRequest;
use k8s_openapi::jiff::Timestamp;
use kube::api::DynamicObject;

use crate::audit::told_name;
use crate::certs::{CertKind, KubeCert, Level, date_text, days_left, days_text, level};
use crate::drain::rank;
use crate::k8s::{
    Mark, ShellCommand, Summary, bounded, cut_text, items, named_command, plain, row_key, text_at,
};
use crate::ui::format_age;

const NOT_KNOWN: &str = "–";
pub const CLIENT_SIGNER: &str = "kubernetes.io/kube-apiserver-client";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CsrState {
    Pending,
    Approved,
    Denied,
    Issued,
    Failed,
}

// Every text of a row is ready for the screen: stripped and cut.
#[derive(Clone, Debug, PartialEq)]
pub struct CsrRow {
    pub name: String,
    // For the title of the box; the table has the cleaned name.
    told: String,
    // As `TableRow.name_changed`: it could be the name of another request.
    pub name_changed: bool,
    pub uid: Option<String>,
    pub requester: String,
    pub signer: String,
    pub created: Option<Timestamp>,
    pub state: CsrState,
    // What kubectl prints under CONDITION.
    pub condition: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CertManagerRow {
    pub namespace: String,
    pub name: String,
    pub created: Option<Timestamp>,
    pub not_after: Option<Timestamp>,
    pub ready: Option<bool>,
}

pub enum CertRow {
    Csr(CsrRow),
    Kubeconfig(KubeCert),
    CertManager(CertManagerRow),
}

struct Verdict {
    mark: Mark,
    state: String,
    sentence: String,
}

// --- START FEATURE: certificate-report ---
// Signing requests, the kubeconfig's certificates and those of cert-manager. No Secret is read.
pub fn csr_state(csr: &CertificateSigningRequest) -> (CsrState, String) {
    let status = csr.status.as_ref();
    let conditions = status.and_then(|s| s.conditions.as_deref());
    let has = |kind: &str| {
        conditions
            .unwrap_or_default()
            .iter()
            .any(|c| c.type_ == kind)
    };
    let (denied, approved, failed) = (has("Denied"), has("Approved"), has("Failed"));
    let issued = status.is_some_and(|s| s.certificate.is_some());
    let (state, mut text) = match (denied, approved) {
        (true, _) => (CsrState::Denied, String::from("Denied")),
        (_, true) => (CsrState::Approved, "Approved".into()),
        _ => (CsrState::Pending, "Pending".into()),
    };
    if failed {
        text.push_str(",Failed");
    }
    if issued {
        text.push_str(",Issued");
    }
    let state = match state {
        CsrState::Denied => state,
        _ if failed => CsrState::Failed,
        _ if issued => CsrState::Issued,
        _ => state,
    };
    (state, text)
}

fn csr_row(csr: &CertificateSigningRequest) -> CsrRow {
    let (state, condition) = csr_state(csr);
    let own_name = csr.metadata.name.as_deref().unwrap_or_default();
    let told = told_name(own_name);
    CsrRow {
        name_changed: told != own_name,
        name: bounded(own_name),
        told,
        uid: csr.metadata.uid.clone(),
        requester: cut_text(csr.spec.username.as_deref().unwrap_or(NOT_KNOWN)),
        signer: cut_text(&csr.spec.signer_name),
        created: csr.metadata.creation_timestamp.as_ref().map(|t| t.0),
        state,
        condition,
    }
}

pub fn csr_rows(csrs: &[CertificateSigningRequest]) -> Vec<CsrRow> {
    csrs.iter().map(csr_row).collect()
}

fn cert_manager_row(cert: &DynamicObject) -> CertManagerRow {
    let mut conditions = items(&cert.data, "/status/conditions").iter();
    let ready = conditions.find(|c| text_at(c, "/type") == Some("Ready"));
    let text = |s: &Option<String>| bounded(s.as_deref().unwrap_or_default());
    CertManagerRow {
        namespace: text(&cert.metadata.namespace),
        name: text(&cert.metadata.name),
        created: cert.metadata.creation_timestamp.as_ref().map(|t| t.0),
        not_after: text_at(&cert.data, "/status/notAfter").and_then(|t| t.parse().ok()),
        ready: match ready.and_then(|c| text_at(c, "/status")) {
            Some("True") => Some(true),
            Some("False") => Some(false),
            _ => None,
        },
    }
}

pub fn cert_manager_rows(certs: &[DynamicObject]) -> Vec<CertManagerRow> {
    certs.iter().map(cert_manager_row).collect()
}

pub fn cert_rows(
    csrs: &[CertificateSigningRequest],
    kubeconfig: &[KubeCert],
    cert_manager: &[DynamicObject],
    now: Timestamp,
) -> Vec<CertRow> {
    let mut rows: Vec<CertRow> = csr_rows(csrs)
        .into_iter()
        .map(CertRow::Csr)
        .chain(kubeconfig.iter().cloned().map(CertRow::Kubeconfig))
        .chain(
            cert_manager_rows(cert_manager)
                .into_iter()
                .map(CertRow::CertManager),
        )
        .collect();
    rows.sort_by_cached_key(|r| {
        let (namespace, name) = r.place();
        (rank(r.mark(now)), namespace.to_owned(), name.to_owned())
    });
    rows
}

fn dated(not_after: Timestamp, now: Timestamp) -> Verdict {
    let days = days_left(not_after, now);
    let (state, date) = (days_text(days), date_text(not_after));
    let sentence = if days < 0 {
        format!("Expired on {date}.")
    } else {
        format!("{state}; it expires on {date}.")
    };
    let mark = match level(days) {
        Level::Ok => Mark::Ok,
        Level::Warn => Mark::Warn,
        Level::Error => Mark::Error,
    };
    Verdict {
        mark,
        state,
        sentence,
    }
}

impl CsrRow {
    fn verdict(&self) -> Verdict {
        let (mark, sentence) = match self.state {
            CsrState::Pending if self.signer == CLIENT_SIGNER => (
                Mark::Warn,
                format!(
                    "Waiting for approval: {} asks for a client certificate.",
                    self.requester
                ),
            ),
            CsrState::Pending => (
                Mark::Warn,
                format!(
                    "Waiting for approval: {} asks {} for a certificate.",
                    self.requester, self.signer
                ),
            ),
            CsrState::Approved => (
                Mark::Warn,
                "Approved, but no certificate was issued yet.".into(),
            ),
            CsrState::Issued => (Mark::Ok, "Approved, and the certificate was issued.".into()),
            CsrState::Denied => (Mark::Error, "Denied.".into()),
            CsrState::Failed => (
                Mark::Error,
                "The signer could not issue the certificate.".into(),
            ),
        };
        Verdict {
            mark,
            state: self.condition.clone(),
            sentence,
        }
    }
}

impl CertManagerRow {
    // Never `✓` unless cert-manager itself says that the certificate is ready.
    fn verdict(&self, now: Timestamp) -> Verdict {
        let dated = self
            .not_after
            .map(|at| (days_left(at, now), dated(at, now)));
        let days = dated.as_ref().map(|(_, v)| v.state.clone());
        let unknown = |sentence: &str| Verdict {
            mark: Mark::None,
            state: days.unwrap_or_else(|| NOT_KNOWN.into()),
            sentence: sentence.into(),
        };
        match (self.ready, dated) {
            (_, Some((days, expired))) if days < 0 => expired,
            (Some(false), _) => Verdict {
                mark: Mark::Error,
                state: "not ready".into(),
                sentence: "Not ready: cert-manager has no valid certificate for it right now."
                    .into(),
            },
            (Some(true), Some((_, verdict))) => verdict,
            (None, Some((_, verdict))) if verdict.mark != Mark::Ok => verdict,
            (Some(true), None) => unknown("cert-manager says it is ready, but not until when."),
            (None, _) => unknown("cert-manager has not said yet whether it is ready."),
        }
    }
}

impl CertRow {
    fn verdict(&self, now: Timestamp) -> Verdict {
        match self {
            CertRow::Csr(csr) => csr.verdict(),
            CertRow::CertManager(cert) => cert.verdict(now),
            CertRow::Kubeconfig(cert) => match &cert.info {
                Ok(info) => dated(info.not_after, now),
                Err(why) => Verdict {
                    mark: Mark::Error,
                    state: "not readable".into(),
                    sentence: format!("Could not be read: {why}"),
                },
            },
        }
    }

    fn source(&self) -> &'static str {
        match self {
            CertRow::Csr(_) => "CSR",
            CertRow::Kubeconfig(_) => "kubeconfig",
            CertRow::CertManager(_) => "cert-manager",
        }
    }

    // Namespace and name; only a cert-manager certificate has a namespace.
    fn place(&self) -> (&str, &str) {
        match self {
            CertRow::Csr(csr) => ("", &csr.name),
            CertRow::CertManager(cert) => (&cert.namespace, &cert.name),
            CertRow::Kubeconfig(cert) => match cert.kind {
                CertKind::ClusterCa => ("", "cluster CA"),
                CertKind::Client => ("", "client certificate"),
            },
        }
    }

    fn name(&self) -> String {
        match self.place() {
            ("", name) => name.to_owned(),
            (namespace, name) => format!("{namespace}/{name}"),
        }
    }

    pub fn title(&self) -> String {
        match self {
            CertRow::Csr(csr) => format!("{} · {}", self.source(), csr.told),
            _ => format!("{} · {}", self.source(), self.name()),
        }
    }

    pub fn key(&self) -> String {
        match self {
            CertRow::Csr(csr) => row_key(self.title(), csr.name_changed, csr.uid.as_deref()),
            _ => self.title(),
        }
    }

    pub fn mark(&self, now: Timestamp) -> Mark {
        self.verdict(now).mark
    }

    pub fn cells(&self, now: Timestamp) -> Vec<String> {
        let age = |created: Option<Timestamp>| {
            created.map_or_else(|| "<unknown>".into(), |at| format_age(at, now))
        };
        let (expires, age) = match self {
            CertRow::Csr(csr) => (None, age(csr.created)),
            CertRow::Kubeconfig(cert) => {
                let info = cert.info.as_ref().ok();
                (info.map(|i| i.not_after), NOT_KNOWN.into())
            }
            CertRow::CertManager(cert) => (cert.not_after, age(cert.created)),
        };
        vec![
            self.source().into(),
            self.name(),
            self.verdict(now).state,
            expires.map_or_else(|| NOT_KNOWN.into(), date_text),
            age,
        ]
    }

    pub fn summary(&self, now: Timestamp) -> Summary {
        let facts = match self {
            CertRow::Csr(csr) => vec![
                ("Requester", csr.requester.clone()),
                ("Signer", csr.signer.clone()),
            ],
            _ => vec![],
        };
        plain(&self.verdict(now).sentence, &facts)
    }

    // `--raw` is never suggested: it prints the private key.
    pub fn command(&self) -> ShellCommand {
        match self {
            CertRow::Csr(csr) if csr.name_changed => "kubectl get csr".into(),
            CertRow::Csr(csr) => named_command(
                "kubectl describe csr",
                &[&csr.name],
                ShellCommand::default(),
            ),
            CertRow::Kubeconfig(_) => "kubectl config view --minify".into(),
            CertRow::CertManager(cert) => named_command(
                "kubectl describe certificate",
                &[&cert.name],
                ShellCommand::default().namespace(Some(&cert.namespace)),
            ),
        }
    }
}
// --- END FEATURE: certificate-report ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::certs::CertInfo;
    use crate::k8s::slim_csr;
    use k8s_openapi::serde_json::{Value, from_value, json};

    fn now() -> Timestamp {
        "2026-12-25T12:00:00Z".parse().unwrap()
    }

    fn csr(name: &str, signer: &str, status: Value) -> CertificateSigningRequest {
        from_value(json!({
            "metadata": {"name": name, "creationTimestamp": "2026-12-25T10:00:00Z"},
            "spec": {"request": "", "signerName": signer, "username": "eve"},
            "status": status}))
        .unwrap()
    }

    fn with(kinds: &[&str], certificate: bool) -> Value {
        let conditions: Vec<Value> = kinds
            .iter()
            .map(|k| json!({"type": k, "status": "True"}))
            .collect();
        let mut status = json!({"conditions": conditions});
        if certificate {
            status["certificate"] = json!("Y2VydA==");
        }
        status
    }

    fn cert(name: &str, not_after: Value, ready: &[&str]) -> DynamicObject {
        let ready: Vec<Value> = ready
            .iter()
            .map(|s| json!({"type": "Ready", "status": s}))
            .collect();
        from_value(json!({
            "apiVersion": "cert-manager.io/v1", "kind": "Certificate",
            "metadata": {"name": name, "namespace": "shop"},
            "status": {"notAfter": not_after, "conditions": ready}}))
        .unwrap()
    }

    #[test]
    fn a_csr_reads_as_kubectl_prints_it_with_a_sentence() {
        use CsrState::*;
        let cases = [
            (with(&[], false), Pending, "Pending", Mark::Warn, "Waiting"),
            (
                with(&["Approved"], false),
                Approved,
                "Approved",
                Mark::Warn,
                "Approved, but",
            ),
            (
                with(&["Approved"], true),
                Issued,
                "Approved,Issued",
                Mark::Ok,
                "Approved, and",
            ),
            (
                with(&["Denied"], false),
                Denied,
                "Denied",
                Mark::Error,
                "Denied.",
            ),
            (
                with(&["Approved", "Failed"], false),
                Failed,
                "Approved,Failed",
                Mark::Error,
                "The signer could not",
            ),
            (json!(null), Pending, "Pending", Mark::Warn, "Waiting"),
        ];
        for (status, state, condition, mark, sentence) in cases {
            let row = csr_rows(&[csr("c", CLIENT_SIGNER, status)]).remove(0);
            assert_eq!((row.state, row.condition.as_str()), (state, condition));
            let verdict = row.verdict();
            assert_eq!(verdict.mark, mark);
            assert!(verdict.sentence.starts_with(sentence), "{condition}");
        }
    }

    #[test]
    fn a_waiting_csr_names_who_asks_and_another_signer() {
        let sentence = |signer| {
            let row = csr_rows(&[csr("c", signer, json!({}))]).remove(0);
            row.verdict().sentence
        };
        assert_eq!(
            sentence(CLIENT_SIGNER),
            "Waiting for approval: eve asks for a client certificate."
        );
        assert_eq!(
            sentence("example.com/s"),
            "Waiting for approval: eve asks example.com/s for a certificate."
        );
    }

    // As the report gets it: the watch keeps only what `slim_csr` leaves.
    #[test]
    fn a_requester_with_a_hidden_character_is_not_told_as_another_account() {
        for (name, told) in [
            ("helpdesk", "helpdesk"),
            ("helpdesk\u{200b}", r"helpdesk\u{200b}"),
            ("help\u{1b}desk", r"help\u{1b}desk"),
            ("helpdesk ", r"helpdesk\u{20}"),
            // Typed like this, and with a backslash before the hidden one.
            (r"helpdesk\u{200b}", r"helpdesk\\u{200b}"),
            ("helpdesk\\\u{200b}", r"helpdesk\\\u{200b}"),
            (r"CORP\jane", r"CORP\jane"),
            ("Jörg Müller", "Jörg Müller"),
        ] {
            let mut sent = csr("c", CLIENT_SIGNER, json!({}));
            sent.spec.username = Some(name.into());
            let row = CertRow::Csr(csr_rows(&[slim_csr(&sent)]).remove(0));
            let summary = row.summary(now());
            assert_eq!(
                summary.sentence.text(now()),
                format!("Waiting for approval: {told} asks for a client certificate.")
            );
            let fact = &summary.facts[0];
            assert_eq!(
                (fact.label, fact.value.text(now())),
                ("Requester", told.into())
            );
        }
    }

    #[test]
    fn a_csr_name_cannot_add_a_command_to_the_dollar_line() {
        let command = |name| {
            let row = csr_rows(&[csr(name, CLIENT_SIGNER, json!({}))]).remove(0);
            CertRow::Csr(row).command()
        };
        assert_eq!(command("csr-a.b:c"), "kubectl describe csr csr-a.b:c");
        assert_eq!(command("--server=x"), "kubectl describe csr -- --server=x");
        assert_eq!(command("a; rm b"), "kubectl describe csr 'a; rm b'");
        // zsh replaces `=ls` with the path of `ls`.
        assert_eq!(command("=ls"), "kubectl describe csr '=ls'");
        assert_eq!(command("a'$(b)"), r"kubectl describe csr 'a'\''$(b)'");
        // fish reads `\'` and `\\` inside single quotes as escapes; bash and zsh do not.
        assert_eq!(
            command(r"a\'; b #"),
            r"kubectl describe csr 'a'\\''\''; b #'"
        );
        assert_eq!(command(r"a\"), r"kubectl describe csr 'a'\\''");
    }

    // The cleaned or cut name could be the name of another request.
    #[test]
    fn the_dollar_line_lists_the_requests_when_the_name_was_changed_for_the_screen() {
        for (name, want) in [
            ("good", "kubectl describe csr good".to_owned()),
            ("good\u{200b}", "kubectl get csr".into()),
            ("good\u{1b}", "kubectl get csr".into()),
            // Typed out by hand: it reads as the hidden one does on the screen.
            (r"good\u{200b}", "kubectl get csr".into()),
            ("good\u{3164}", "kubectl get csr".into()),
            ("good\u{a0}", "kubectl get csr".into()),
            ("good ", "kubectl get csr".into()),
            (" good", "kubectl get csr".into()),
            ("grü\u{200d}", "kubectl get csr".into()),
            ("a b", "kubectl describe csr 'a b'".into()),
            ("grün", "kubectl describe csr 'grün'".into()),
            ("\u{200b}", "kubectl get csr".into()),
            (&"n".repeat(401), "kubectl get csr".into()),
            (
                &"n".repeat(400),
                format!("kubectl describe csr {}", "n".repeat(400)),
            ),
        ] {
            let row = csr_rows(&[csr(name, CLIENT_SIGNER, json!({}))]).remove(0);
            assert_eq!(CertRow::Csr(row).command(), want, "{name:?}");
        }
    }

    #[test]
    fn of_two_requests_that_look_the_same_only_the_plain_one_is_named() {
        let named = |name| csr(name, CLIENT_SIGNER, json!({}));
        let rows = csr_rows(&[named("good"), named("good\u{3164}")]);
        let lines = rows.into_iter().map(|row| CertRow::Csr(row).command());
        let lines: Vec<String> = lines.map(|line| line.as_ref().to_owned()).collect();
        assert_eq!(lines, ["kubectl describe csr good", "kubectl get csr"]);
    }

    #[test]
    fn a_cut_requester_or_signer_never_ends_as_if_it_were_whole() {
        let mut sent = csr("c", &"s".repeat(401), json!({}));
        sent.spec.username = Some("x".repeat(378) + "\u{200b}");
        let row = CertRow::Csr(csr_rows(&[slim_csr(&sent)]).remove(0));
        let summary = row.summary(now());
        let sentence = summary.sentence.text(now());
        let want = format!("Waiting for approval: {}…", "x".repeat(377));
        assert_eq!(sentence, want);
        let signer = summary.facts.iter().find(|f| f.label == "Signer").unwrap();
        assert_eq!(signer.value.text(now()), format!("{}…", "s".repeat(399)));
    }

    #[test]
    fn a_cut_request_name_never_ends_as_if_nothing_were_hidden() {
        let name = "x".repeat(400) + "\u{200b}";
        let row = csr_rows(&[csr(&name, CLIENT_SIGNER, json!({}))]).remove(0);
        let want = format!("CSR · {}…", "x".repeat(399));
        assert_eq!(CertRow::Csr(row).title(), want);
    }

    #[test]
    fn api_text_is_stripped_and_cut() {
        let mut long = csr(&"n\u{1b}".repeat(9000), &"s\u{1b}".repeat(9000), json!({}));
        long.spec.username = Some("u\u{1b}".repeat(9000));
        let row = csr_rows(&[long]).remove(0);
        let mut object = cert(&"n\u{1b}".repeat(9000), json!("x\u{1b}"), &["\u{1b}"]);
        object.metadata.namespace = Some("s\u{1b}".repeat(9000));
        let other = cert_manager_rows(&[object]).remove(0);
        for text in [
            &row.name,
            &row.requester,
            &row.signer,
            &other.name,
            &other.namespace,
        ] {
            assert!(text.len() < 1000 && !text.contains('\u{1b}'));
        }
        assert_eq!((other.not_after, other.ready), (None, None));
    }

    #[test]
    fn a_cert_manager_certificate_is_judged_by_ready_and_by_its_days() {
        let cases = [
            ("2027-12-25T12:00:00Z", "True", Mark::Ok, "365 days left"),
            ("2027-01-24T12:00:00Z", "True", Mark::Warn, "30 days left"),
            ("2027-01-01T12:00:00Z", "True", Mark::Error, "7 days left"),
            ("2026-12-26T12:00:00Z", "True", Mark::Error, "1 day left"),
            ("2026-12-25T11:59:59Z", "True", Mark::Error, "expired"),
            ("2026-12-25T11:59:59Z", "False", Mark::Error, "expired"),
            ("2027-12-25T12:00:00Z", "False", Mark::Error, "not ready"),
            (
                "2027-12-25T12:00:00Z",
                "Unknown",
                Mark::None,
                "365 days left",
            ),
            (
                "2027-01-01T12:00:00Z",
                "Unknown",
                Mark::Error,
                "7 days left",
            ),
            ("soon", "True", Mark::None, "–"),
            ("soon", "Unknown", Mark::None, "–"),
            ("soon", "False", Mark::Error, "not ready"),
        ];
        for (not_after, ready, mark, state) in cases {
            let row = cert_manager_rows(&[cert("tls", json!(not_after), &[ready])]).remove(0);
            let verdict = row.verdict(now());
            assert_eq!(
                (verdict.mark, verdict.state.as_str()),
                (mark, state),
                "{not_after} {ready}"
            );
        }
        let new = cert_manager_rows(&[cert("tls", json!(null), &[])]).remove(0);
        assert_eq!((new.not_after, new.ready), (None, None));
    }

    #[test]
    fn the_worst_comes_first_and_every_source_has_its_command() {
        let info = |days: i64| {
            let not_after = Timestamp::from_second(now().as_second() + days * 86_400).unwrap();
            Ok(CertInfo {
                not_before: now(),
                not_after,
            })
        };
        let kube = |kind, info| KubeCert { kind, info };
        let certs = [
            kube(CertKind::ClusterCa, info(3638)),
            kube(CertKind::Client, info(352)),
            kube(CertKind::Client, Err("no such file".into())),
        ];
        let rows = cert_rows(
            &[csr("k8rs-pending", CLIENT_SIGNER, json!({}))],
            &certs,
            &[cert("tls", json!("2026-12-01T00:00:00Z"), &["True"])],
            now(),
        );
        let seen: Vec<_> = rows.iter().map(|r| r.cells(now()).join(" ")).collect();
        assert_eq!(
            seen,
            [
                "kubeconfig client certificate not readable – –",
                "cert-manager shop/tls expired 2026-12-01 <unknown>",
                "CSR k8rs-pending Pending – 120m",
                "kubeconfig client certificate 352 days left 2027-12-12 –",
                "kubeconfig cluster CA 3638 days left 2036-12-10 –",
            ]
        );
        let sentence = |i: usize| rows[i].summary(now()).sentence.text(now());
        assert_eq!(sentence(0), "Could not be read: no such file");
        assert_eq!(sentence(1), "Expired on 2026-12-01.");
        assert_eq!(sentence(3), "352 days left; it expires on 2027-12-12.");
        assert_eq!(rows[1].title(), "cert-manager · shop/tls");
        assert_eq!(rows[0].command(), "kubectl config view --minify");
        assert_eq!(
            rows[1].command(),
            "kubectl describe certificate tls -n shop"
        );
        assert_eq!(rows[2].command(), "kubectl describe csr k8rs-pending");
    }
}
