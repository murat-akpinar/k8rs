use std::io::Cursor;
use std::net::IpAddr;

use k8s_openapi::api::certificates::v1::{
    CertificateSigningRequest, CertificateSigningRequestSpec,
};
use ratatui::buffer::CellWidth;
use x509_parser::asn1_rs::{Any, Class, FromDer, Tag};
use x509_parser::pem::Pem;

use crate::app::hard_wrap;
use crate::cert_report::{CLIENT_SIGNER, CsrState, csr_state};
use crate::k8s::bounded;
use crate::ops::node_label;
use crate::ui::{fit_text, format_seconds};

// The room of a name in the dialog, which must also fit at 80×24.
pub const NAME_ROOM: usize = 57;
// Of the user, the groups, the names and the signer together.
pub const NAME_ROWS: usize = 5;
// The usual usages of a server need two.
const ASKS_ROWS: usize = 2;
const BETWEEN: &str = " · ";
// Keeps the sentence at three rows; the name has rows of its own.
const SENTENCE_NAME: usize = 28;
const KUBELET_CLIENT_SIGNER: &str = "kubernetes.io/kube-apiserver-client-kubelet";
const SERVING_SIGNER: &str = "kubernetes.io/kubelet-serving";
const PEM_START: &str = "-----BEGIN CERTIFICATE REQUEST-----";
const PEM_END: &str = "-----END CERTIFICATE REQUEST-----";
const DASHES: &str = "-----";
const NO_NAME: &str = "(no name)";
const NONE: &str = "none";
const UNREADABLE: &str = "The request in it could not be read.";
const NOT_WHOLE: &str = "It holds something that k8rs cannot show whole.";
// Letters that are drawn as nothing.
const BLANKS: [char; 5] = ['\u{115f}', '\u{1160}', '\u{2800}', '\u{3164}', '\u{ffa0}'];
const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ORGANIZATION: &[u8] = &[0x55, 0x04, 0x0a];
const ALT_NAMES: &[u8] = &[0x55, 0x1d, 0x11];
// 1.2.840.113549.1.9.14, the extensions a request asks for.
const EXTENSIONS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x0e];

// --- START FEATURE: approve-text ---
// Whose certificate an approval signs. `spec.username` only sent the request; who the certificate
// makes its holder stands inside it, so that is shown whole or nothing is approved.
#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    pub user: String,
    pub groups: String,
    // Hosts, addresses and the like that it would be valid for.
    pub names: Option<String>,
    pub signer: String,
    // The usages and the lifetime.
    pub asks: String,
    pub requester: String,
}

impl Approval {
    // For the audit log: Kubernetes removes the request after a while. Quoted, so that no name can
    // pass for another part.
    pub fn about(&self) -> String {
        let names = self.names.as_ref();
        let names = names.map_or(String::new(), |names| format!("names {names:?}, "));
        format!(
            "user {:?}, groups {:?}, {names}signer {:?}",
            self.user, self.groups, self.signer
        )
    }
}

// Exactly one block: with two, another reader could take the other one.
fn request_der(request: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(request).ok()?.trim();
    let whole = text.starts_with(PEM_START) && text.ends_with(PEM_END);
    let one = text.matches(DASHES).count() == 4;
    let (pem, _) = Pem::read(Cursor::new(text)).ok().filter(|_| whole && one)?;
    Some(pem.contents)
}

// Every element of `data`, or nothing when a byte is left over. x509-parser's own reader of a subject
// ends without a word at the first element it does not know, and Go goes on: what stands behind it
// would be signed unseen.
fn elements(mut data: &[u8]) -> Option<Vec<Any<'_>>> {
    let mut all = Vec::new();
    while !data.is_empty() {
        let (rest, element) = Any::from_der(data).ok()?;
        all.push(element);
        data = rest;
    }
    Some(all)
}

fn is(element: &Any, class: Class, tag: u32, constructed: bool) -> bool {
    let header = &element.header;
    (header.class(), header.tag(), header.constructed()) == (class, Tag(tag), constructed)
}

fn inside<'a>(element: &Any<'a>, tag: Tag) -> Option<Vec<Any<'a>>> {
    is(element, Class::Universal, tag.0, true).then(|| elements(element.data))?
}

// An element that starts with its object id: that, and what follows.
fn identified<'a>(element: &Any<'a>) -> Option<(&'a [u8], Vec<Any<'a>>)> {
    let mut parts = inside(element, Tag::Sequence)?;
    let id = parts.first()?;
    let id = is(id, Class::Universal, Tag::Oid.0, false).then_some(id.data)?;
    Some((id, parts.split_off(1)))
}

// As it is, or nothing when the screen would show another text than the certificate has.
fn shown(name: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(name).ok()?;
    let same = bounded(name) == name && name.trim() == name && !name.is_empty();
    let clear = !name.contains(", ") && ![NO_NAME, NONE].contains(&name);
    // A letter without a cell of its own, such as an accent or a joiner, can be there unseen.
    let no_cell = |c: char| c.encode_utf8(&mut [0; 4]).cell_width() == 0;
    let blank = |c: char| (c.is_whitespace() && c != ' ') || BLANKS.contains(&c) || no_cell(c);
    (same && clear && !name.contains(blank)).then(|| name.to_owned())
}

fn text(value: &Any) -> Option<String> {
    let kinds = [
        Tag::Utf8String,
        Tag::PrintableString,
        Tag::Ia5String,
        Tag::NumericString,
    ];
    let known = |tag: &Tag| is(value, Class::Universal, tag.0, false);
    kinds.iter().any(known).then(|| shown(value.data))?
}

// The user and the groups of the API server: the common name and the organizations. With two common
// names, or anything else in the subject, it is not said who that is.
fn subject(subject: &Any) -> Option<(Option<String>, Vec<String>)> {
    let (mut user, mut groups) = (None, Vec::new());
    for set in inside(subject, Tag::Sequence)? {
        let attributes = inside(&set, Tag::Set)?;
        if attributes.is_empty() {
            return None;
        }
        for attribute in &attributes {
            let (id, values) = identified(attribute)?;
            let [value] = values.as_slice() else {
                return None;
            };
            match id {
                COMMON_NAME if user.is_none() => user = Some(text(value)?),
                ORGANIZATION => groups.push(text(value)?),
                _ => return None,
            }
        }
    }
    Some((user, groups))
}

fn address(data: &[u8]) -> Option<String> {
    let four = <[u8; 4]>::try_from(data).map(IpAddr::from);
    let ip = four.or_else(|_| <[u8; 16]>::try_from(data).map(IpAddr::from));
    ip.ok().map(|ip| ip.to_string())
}

fn alt_name(name: &Any) -> Option<String> {
    let kind = |tag| is(name, Class::ContextSpecific, tag, false);
    match () {
        () if kind(1) => Some(format!("email {}", shown(name.data)?)),
        () if kind(2) => Some(format!("DNS {}", shown(name.data)?)),
        () if kind(6) => Some(format!("URI {}", shown(name.data)?)),
        () if kind(7) => Some(format!("IP {}", address(name.data)?)),
        () => None,
    }
}

fn alt_names(extension: &[Any]) -> Option<Vec<String>> {
    let value = match extension {
        [value] => value,
        [flag, value] if is(flag, Class::Universal, Tag::Boolean.0, false) => value,
        // Go would take the first of two values.
        _ => return None,
    };
    let value = is(value, Class::Universal, Tag::OctetString.0, false).then_some(value.data)?;
    let lists = elements(value)?;
    let [list] = lists.as_slice() else {
        return None;
    };
    inside(list, Tag::Sequence)?.iter().map(alt_name).collect()
}

// What it would be valid for. At most one list: another reader could take the other.
fn valid_for(attributes: &[Any]) -> Option<Vec<String>> {
    let mut found = None;
    for attribute in attributes {
        let (id, values) = identified(attribute)?;
        // Microsoft's tools ask for names in one of their own, and some signers read it.
        if id != EXTENSIONS {
            return None;
        }
        let [values] = values.as_slice() else {
            return None;
        };
        let asked = inside(values, Tag::Set)?;
        let [extensions] = asked.as_slice() else {
            return None;
        };
        for extension in inside(extensions, Tag::Sequence)? {
            let (id, value) = identified(&extension)?;
            if id == ALT_NAMES && found.replace(alt_names(&value)?).is_some() {
                return None;
            }
        }
    }
    Some(found.unwrap_or_default())
}

struct Names {
    user: String,
    groups: String,
    signer: String,
    asks: String,
    // Of a serving certificate also when there are none: they are what it is for.
    valid_for: Option<String>,
}

// What the signer is asked for; it may give a shorter lifetime, or choose one when none is named.
fn asks(spec: &CertificateSigningRequestSpec) -> Option<String> {
    let usages = spec.usages.iter().flatten();
    let whole = |u: &String| shown(u.as_bytes()).filter(|u| !u.contains(BETWEEN));
    let usages: Vec<String> = usages.map(whole).collect::<Option<_>>()?;
    let lifetime = spec.expiration_seconds.map_or_else(
        || "lifetime up to signer".into(),
        |seconds| format!("valid for {}", format_seconds(seconds.into())),
    );
    Some(format!("{}{BETWEEN}{lifetime}", listed(&usages)))
}

fn names(csr: &CertificateSigningRequest) -> Result<Names, &'static str> {
    let der = request_der(&csr.spec.request.0).ok_or(UNREADABLE)?;
    let whole = elements(&der).ok_or(UNREADABLE)?;
    let parts = match whole.as_slice() {
        [request] => inside(request, Tag::Sequence),
        _ => None,
    };
    let info = parts.filter(|parts| parts.len() == 3);
    let info = info.and_then(|parts| inside(&parts[0], Tag::Sequence));
    let info = info.ok_or(UNREADABLE)?;
    let (who, attributes) = match info.as_slice() {
        [_, who, _] => (who, Vec::new()),
        [_, who, _, more] if is(more, Class::ContextSpecific, 0, true) => {
            (who, elements(more.data).ok_or(UNREADABLE)?)
        }
        _ => return Err(UNREADABLE),
    };
    let (user, groups) = subject(who).ok_or(NOT_WHOLE)?;
    let hosts = valid_for(&attributes).ok_or(NOT_WHOLE)?;
    let told = !hosts.is_empty() || csr.spec.signer_name == SERVING_SIGNER;
    let names = Names {
        user: user.unwrap_or_else(|| NO_NAME.into()),
        groups: listed(&groups),
        signer: shown(csr.spec.signer_name.as_bytes()).ok_or(NOT_WHOLE)?,
        asks: asks(&csr.spec).ok_or(NOT_WHOLE)?,
        valid_for: told.then(|| listed(&hosts)),
    };
    let rows = |text: &str| hard_wrap(text, NAME_ROOM, NAME_ROOM).len();
    let hosts = names.valid_for.as_deref().map_or(0, rows);
    let used = rows(&names.user) + rows(&names.groups) + rows(&names.signer) + hosts;
    if used > NAME_ROWS || rows(&names.asks) > ASKS_ROWS {
        return Err(NOT_WHOLE);
    }
    Ok(names)
}

fn listed(names: &[String]) -> String {
    match names {
        [] => NONE.into(),
        names => names.join(", "),
    }
}

pub fn consequence(signer: &str, user: &str) -> String {
    let user = fit_text(user, SENTENCE_NAME);
    match signer {
        CLIENT_SIGNER | KUBELET_CLIENT_SIGNER => format!(
            "Signs a client certificate for {user}. Whoever holds it can use the cluster as that \
             user until it expires, and it cannot be taken back."
        ),
        SERVING_SIGNER => format!(
            "Signs a serving certificate for {user}. Whoever holds it can pose as each of the names \
             below until it expires, and it cannot be taken back."
        ),
        _ => format!(
            "Lets the signer below issue a certificate for {user}. What it can be used for is up \
             to that signer, and it cannot be taken back."
        ),
    }
}

// What approving it does, or why it is not approved here.
pub fn approval(csr: &CertificateSigningRequest) -> Result<(String, Approval), String> {
    let (state, condition) = csr_state(csr);
    if state != CsrState::Pending {
        let name = node_label(csr.metadata.name.as_deref().unwrap_or_default());
        return Err(format!(
            "{name} does not wait for an approval any more: it is {condition}."
        ));
    }
    let names = names(csr).map_err(|why| {
        format!(
            "k8rs cannot say for whom this certificate would be, so nothing was changed.\n\
             {why} kubectl describe csr shows more."
        )
    })?;
    let text = consequence(&csr.spec.signer_name, &names.user);
    let approval = Approval {
        user: names.user,
        groups: names.groups,
        names: names.valid_for,
        signer: names.signer,
        asks: names.asks,
        requester: bounded(csr.spec.username.as_deref().unwrap_or("–")),
    };
    Ok((text, approval))
}
// --- END FEATURE: approve-text ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::ByteString;
    use k8s_openapi::serde_json::{Value, from_value, json};

    const CLIENT: &str = "kubernetes.io/kube-apiserver-client";
    const JANE: &str = include_str!("../tests/fixtures/csrs/jane.pem");
    const NODE: &str = include_str!("../tests/fixtures/csrs/node.pem");

    fn csr(request: &str, signer: &str, status: Value) -> CertificateSigningRequest {
        let mut csr: CertificateSigningRequest = from_value(json!({
            "metadata": {"name": "jane-laptop"},
            "spec": {"request": "", "signerName": signer, "username": "helpdesk",
                "groups": ["system:authenticated"]},
            "status": status}))
        .unwrap();
        csr.spec.request = ByteString(request.as_bytes().to_vec());
        csr
    }

    fn refused(csr: &CertificateSigningRequest) -> String {
        approval(csr).unwrap_err()
    }

    #[test]
    fn the_certificate_is_for_who_the_request_names_and_not_for_who_sent_it() {
        let (says, seen) = approval(&csr(JANE, CLIENT, json!({}))).unwrap();
        assert_eq!(
            says,
            "Signs a client certificate for jane. Whoever holds it can use the cluster as that \
             user until it expires, and it cannot be taken back."
        );
        let expected = Approval {
            user: "jane".into(),
            groups: "devs, ops".into(),
            names: None,
            signer: CLIENT.into(),
            asks: "none · lifetime up to signer".into(),
            requester: "helpdesk".into(),
        };
        assert_eq!(seen, expected);
    }

    #[test]
    fn what_the_certificate_is_good_for_depends_on_the_signer() {
        let says = |signer| approval(&csr(NODE, signer, json!({}))).unwrap().0;
        assert!(
            says("kubernetes.io/kube-apiserver-client-kubelet")
                .starts_with("Signs a client certificate for system:node:worker-1. Whoever holds")
        );
        assert_eq!(
            says("kubernetes.io/kubelet-serving"),
            "Signs a serving certificate for system:node:worker-1. Whoever holds it can pose as \
             each of the names below until it expires, and it cannot be taken back."
        );
        assert_eq!(
            says("example.com/s"),
            "Lets the signer below issue a certificate for system:node:worker-1. What it can be \
             used for is up to that signer, and it cannot be taken back."
        );
    }

    #[test]
    fn a_request_without_a_name_or_groups_says_so() {
        let no_name = include_str!("../tests/fixtures/csrs/no-name.pem");
        let (says, seen) = approval(&csr(no_name, CLIENT, json!({}))).unwrap();
        assert!(
            says.starts_with("Signs a client certificate for (no name)."),
            "{says}"
        );
        assert_eq!(
            (seen.user.as_str(), seen.groups.as_str()),
            ("(no name)", "devs")
        );
    }

    #[test]
    fn only_a_request_that_waits_is_approved() {
        let condition = |kind: &str| json!({"conditions": [{"type": kind, "status": "True"}]});
        for (kind, state) in [
            ("Approved", "Approved"),
            ("Denied", "Denied"),
            ("Failed", "Pending,Failed"),
        ] {
            assert_eq!(
                refused(&csr(JANE, CLIENT, condition(kind))),
                format!("jane-laptop does not wait for an approval any more: it is {state}.")
            );
        }
    }

    #[test]
    fn a_request_whose_names_cannot_all_be_shown_is_not_approved() {
        let names = "It holds something that k8rs cannot show whole.";
        let unread = "The request in it could not be read.";
        let two = format!("{JANE}{NODE}");
        let other = JANE.replace("CERTIFICATE REQUEST", "NEW CERTIFICATE REQUEST");
        for (request, why) in [
            (
                include_str!("../tests/fixtures/csrs/unreadable-group.pem"),
                names,
            ),
            (
                include_str!("../tests/fixtures/csrs/hidden-character.pem"),
                names,
            ),
            (
                include_str!("../tests/fixtures/csrs/many-groups.pem"),
                names,
            ),
            (include_str!("../tests/fixtures/csrs/two-names.pem"), names),
            ("", unread),
            (
                "-----BEGIN CERTIFICATE REQUEST-----\nAAAA\n-----END CERTIFICATE REQUEST-----\n",
                unread,
            ),
            // Another reader could take the other block.
            (two.as_str(), unread),
            (other.as_str(), unread),
        ] {
            assert_eq!(
                refused(&csr(request, CLIENT, json!({}))),
                format!(
                    "k8rs cannot say for whom this certificate would be, so nothing was changed.\n\
                     {why} kubectl describe csr shows more."
                ),
                "{request}"
            );
        }
    }

    // A request built by hand, because no tool writes these. Nothing here checks its signature.
    fn der(tag: u8, parts: &[Vec<u8>]) -> Vec<u8> {
        let inner = parts.concat();
        let mut all = match inner.len() {
            short @ ..128 => vec![tag, short as u8],
            long => vec![tag, 0x82, (long >> 8) as u8, long as u8],
        };
        all.extend(inner);
        all
    }

    const CN: [u8; 3] = [0x55, 4, 3];
    const O: [u8; 3] = [0x55, 4, 10];

    fn attribute(oid: &[u8], tag: u8, value: &str) -> Vec<u8> {
        der(0x30, &[der(6, &[oid.to_vec()]), der(tag, &[value.into()])])
    }

    fn rdn(oid: &[u8], value: &str) -> Vec<u8> {
        der(0x31, &[attribute(oid, 12, value)])
    }

    fn san(names: &[Vec<u8>]) -> Vec<u8> {
        let oid = der(6, &[vec![0x55, 0x1d, 0x11]]);
        der(0x30, &[oid, der(4, &[der(0x30, names)])])
    }

    fn asks_for(extensions: &[Vec<u8>]) -> Vec<u8> {
        let oid = der(6, &[vec![0x2a, 0x86, 0x48, 0x86, 0xf7, 13, 1, 9, 14]]);
        der(0x30, &[oid, der(0x31, &[der(0x30, extensions)])])
    }

    fn built(subject: &[Vec<u8>], attributes: &[Vec<u8>]) -> CertificateSigningRequest {
        let bits = || der(3, &[vec![0, 4]]);
        let algorithm = || der(0x30, &[der(6, &[vec![0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1]])]);
        let key = der(0x30, &[algorithm(), bits()]);
        let info = [
            der(2, &[vec![0]]),
            der(0x30, subject),
            key,
            der(0xa0, attributes),
        ];
        let whole = der(0x30, &[der(0x30, &info), algorithm(), bits()]);
        let mut csr = csr("", CLIENT, json!({}));
        let base64 = json!(ByteString(whole));
        let pem = format!("{PEM_START}\n{}\n{PEM_END}\n", base64.as_str().unwrap());
        csr.spec.request = ByteString(pem.into_bytes());
        csr
    }

    #[test]
    fn nothing_that_a_request_hides_is_approved() {
        let jane = || rdn(&CN, "jane");
        let admins = || rdn(&O, "kubeadm:cluster-admins");
        let dns = |name: &str| der(0x82, &[name.into()]);
        let (_, seen) = approval(&built(&[jane(), admins()], &[])).unwrap();
        assert_eq!(seen.groups, "kubeadm:cluster-admins");
        let mut passed = Vec::new();
        let uid = [0x2b, 6, 1, 4, 1, 0x83, 0xc2, 0x41, 2];
        let subjects = [
            // Go goes on after an empty set.
            ("empty set", vec![jane(), der(0x31, &[]), admins()]),
            ("not a set", vec![jane(), der(0x30, &[]), admins()]),
            // Go does not take this one for a text, and keeps the name before it.
            (
                "tag",
                vec![
                    rdn(&CN, "admin"),
                    der(0x31, &[attribute(&CN, 0x8c, "jane")]),
                ],
            ),
            (
                "one bad tag",
                vec![der(0x31, &[attribute(&CN, 0x8c, "jane")])],
            ),
            ("two users", vec![rdn(&CN, "admin"), jane()]),
            (
                "rest in a set",
                vec![der(0x31, &[attribute(&CN, 12, "jane"), vec![0x30, 0x80]])],
            ),
            ("user id", vec![jane(), rdn(&uid, "u-1")]),
            ("space", vec![rdn(&CN, "jane ")]),
            ("empty", vec![rdn(&CN, "")]),
            ("no-break space", vec![jane(), rdn(&O, "devs,\u{a0}ops")]),
            ("blank letter", vec![rdn(&CN, "jane\u{3164}")]),
            ("mark", vec![rdn(&CN, "jane\u{301}")]),
            ("variation", vec![rdn(&CN, "jane\u{180b}")]),
            ("joiner", vec![rdn(&CN, "Mü\u{200c}ller")]),
            ("khmer", vec![rdn(&CN, "jane\u{17b4}")]),
            ("shorthand", vec![rdn(&CN, "jane\u{1bca0}")]),
            ("music", vec![rdn(&CN, "jane\u{1d173}")]),
            ("empty group", vec![jane(), rdn(&O, "")]),
            ("looks like two groups", vec![jane(), rdn(&O, "devs, ops")]),
            ("looks like no group", vec![jane(), rdn(&O, "none")]),
            ("looks like no name", vec![rdn(&CN, "(no name)")]),
        ];
        for (what, subject) in subjects {
            if let Ok((_, seen)) = approval(&built(&subject, &[])) {
                passed.push(format!("{what}: {} / {}", seen.user, seen.groups));
            }
        }
        let long: Vec<Vec<u8>> = (0..40).map(|i| dns(&format!("host-{i}"))).collect();
        let octets = |name: &str| der(4, &[der(0x30, &[dns(name)])]);
        let san_id = || der(6, &[vec![0x55, 0x1d, 0x11]]);
        let flag = || der(1, &[vec![0xff]]);
        // The one Microsoft's tools use, which OpenSSL reads too.
        let other = der(6, &[vec![0x2b, 6, 1, 4, 1, 0x82, 0x37, 2, 1, 14]]);
        let other = der(0x30, &[other, der(0x31, &[der(0x30, &[san(&[dns("a")])])])]);
        let asked = [
            // Go takes the first value.
            (
                "two values",
                vec![asks_for(&[der(
                    0x30,
                    &[san_id(), octets("a"), octets("b")],
                )])],
            ),
            (
                "a flag and two values",
                vec![asks_for(&[der(
                    0x30,
                    &[san_id(), flag(), octets("a"), octets("b")],
                )])],
            ),
            ("other attribute", vec![other]),
            (
                "other name",
                vec![asks_for(&[san(&[dns("a"), der(0xa0, &[])])])],
            ),
            (
                "address",
                vec![asks_for(&[san(&[der(0x87, &[vec![10, 0, 0]])])])],
            ),
            (
                "two lists",
                vec![asks_for(&[san(&[dns("a")]), san(&[dns("b")])])],
            ),
            (
                "two requests",
                vec![asks_for(&[san(&[dns("a")])]), asks_for(&[san(&[dns("b")])])],
            ),
            ("broken", vec![asks_for(&[vec![0x30, 0x80]])]),
            ("too many", vec![asks_for(&[san(&long)])]),
            ("not whole", vec![asks_for(&[san(&[dns("a\u{200b}")])])]),
        ];
        for (what, attributes) in asked {
            if let Ok((_, seen)) = approval(&built(&[jane()], &attributes)) {
                passed.push(format!("{what}: {:?}", seen.names));
            }
        }
        assert!(passed.is_empty(), "{passed:#?}");
    }

    #[test]
    fn every_name_the_certificate_is_valid_for_is_told() {
        let names = |csr: &CertificateSigningRequest| approval(csr).unwrap().1.names;
        let hosts = Some("DNS worker-1, IP 172.18.0.3, IP fd00::3".to_owned());
        assert_eq!(names(&csr(NODE, "example.com/s", json!({}))), hosts);
        // Without any, a serving certificate says so.
        let serving = "kubernetes.io/kubelet-serving";
        assert_eq!(names(&csr(JANE, serving, json!({}))), Some("none".into()));
        let list = [
            der(0x81, &["a@b".into()]),
            der(0x86, &["spiffe://x/y".into()]),
        ];
        let built = built(&[rdn(&CN, "jane")], &[asks_for(&[san(&list)])]);
        assert_eq!(names(&built), Some("email a@b, URI spiffe://x/y".into()));
        let value = der(4, &[der(0x30, &[der(0x82, &["a".into()])])]);
        let oid = der(6, &[vec![0x55, 0x1d, 0x11]]);
        let critical = der(0x30, &[oid, der(1, &[vec![0xff]]), value]);
        let flagged = self::built(&[rdn(&CN, "jane")], &[asks_for(&[critical])]);
        assert_eq!(names(&flagged), Some("DNS a".into()));
    }

    #[test]
    fn the_usages_and_the_lifetime_a_request_asks_for_are_told() {
        let asks = |usages: &[&str], seconds: Option<i32>| {
            let mut csr = csr(JANE, "example.com/s", json!({}));
            csr.spec.usages = Some(usages.iter().map(|u| (*u).to_owned()).collect());
            csr.spec.expiration_seconds = seconds;
            approval(&csr).map(|(_, seen)| seen.asks)
        };
        let told = |text: &str| Ok(text.to_owned());
        assert_eq!(
            asks(&["client auth"], Some(3600)),
            told("client auth · valid for 60m")
        );
        assert_eq!(
            asks(&["cert sign", "crl sign"], Some(315_360_000)),
            told("cert sign, crl sign · valid for 10y")
        );
        assert_eq!(
            asks(&["digital signature", "server auth"], None),
            told("digital signature, server auth · lifetime up to signer")
        );
        assert_eq!(asks(&[], None), told("none · lifetime up to signer"));
        for hidden in [
            "client auth\u{200b}",
            "client auth, cert sign",
            "any · valid for 60m",
            "",
        ] {
            assert!(asks(&[hidden], None).is_err(), "{hidden:?}");
        }
        assert!(asks(&["key encipherment"; 23], None).is_err(), "too long");
    }

    #[test]
    fn a_second_row_of_usages_takes_no_room_from_the_names() {
        let hosts = [der(0x82, &["h".repeat(NAME_ROOM * 2 - 4).into()])];
        let mut full = built(&[rdn(&CN, "jane")], &[asks_for(&[san(&hosts)])]);
        let usages = ["digital signature", "key encipherment", "server auth"];
        full.spec.usages = Some(usages.map(str::to_owned).to_vec());
        let (_, seen) = approval(&full).unwrap();
        assert_eq!(
            seen.asks,
            "digital signature, key encipherment, server auth · lifetime up to signer"
        );
    }

    #[test]
    fn the_audit_log_can_tell_whose_certificate_it_is() {
        let about = |csr: &CertificateSigningRequest| approval(csr).unwrap().1.about();
        assert_eq!(
            about(&csr(JANE, CLIENT, json!({}))),
            r#"user "jane", groups "devs, ops", signer "kubernetes.io/kube-apiserver-client""#
        );
        assert_eq!(
            about(&csr(NODE, SERVING_SIGNER, json!({}))),
            "user \"system:node:worker-1\", groups \"system:nodes\", \
             names \"DNS worker-1, IP 172.18.0.3, IP fd00::3\", \
             signer \"kubernetes.io/kubelet-serving\""
        );
        // The longest there is: every letter of the groups is written as an escape.
        let group = "\u{10fffd}".repeat(NAME_ROOM * 3);
        let long = about(&built(&[rdn(&CN, "jane"), rdn(&O, &group)], &[]));
        assert!(long.len() > 1000 && long.len() < crate::k8s::LOG_LINE_MAX);
        // A name cannot pass for a part of its own.
        let forged = built(&[rdn(&CN, r#"jane" signer "x"#)], &[]);
        assert_eq!(
            about(&forged),
            r#"user "jane\" signer \"x", groups "none", signer "kubernetes.io/kube-apiserver-client""#
        );
    }

    #[test]
    fn the_row_that_says_there_are_no_names_counts_too() {
        // Three rows of groups, beside one for the user and one for the signer.
        let group = "g".repeat(NAME_ROOM * 3);
        let mut full = built(&[rdn(&CN, "jane"), rdn(&O, &group)], &[]);
        assert!(approval(&full).is_ok());
        full.spec.signer_name = SERVING_SIGNER.into();
        assert!(approval(&full).is_err());
    }

    #[test]
    fn a_signer_is_whole_or_refused_and_who_asks_keeps_its_end() {
        let long = format!("example.com/{}.root", "t".repeat(60));
        let (_, seen) = approval(&csr(JANE, &long, json!({}))).unwrap();
        assert_eq!(seen.signer, long);
        for signer in ["s".repeat(400), "example.com/s\u{1b}".into()] {
            assert!(approval(&csr(JANE, &signer, json!({}))).is_err());
        }
        let mut sent = csr(JANE, CLIENT, json!({}));
        sent.spec.username = Some("u\u{1b}".repeat(9000));
        let (_, seen) = approval(&sent).unwrap();
        assert!(seen.requester.len() < 1000 && !seen.requester.contains('\u{1b}'));
        let account = format!("system:serviceaccount:{}:builder", "n".repeat(60));
        sent.spec.username = Some(account.clone());
        assert_eq!(approval(&sent).unwrap().1.requester, account);
    }
}
