use std::io::Cursor;

use anyhow::{Context, Result, anyhow};
use k8s_openapi::jiff::Timestamp;
use kube::Config;
use x509_parser::parse_x509_certificate;
use x509_parser::pem::Pem;
use x509_parser::time::ASN1Time;

use crate::k8s::error_text;

const SECONDS_PER_DAY: i64 = 86_400;
const WARN_DAYS: i64 = 30;
const ERROR_DAYS: i64 = 7;
const PEM_HEADER: &[u8] = b"-----BEGIN";

#[derive(Clone, Debug, PartialEq)]
pub struct CertInfo {
    pub not_before: Timestamp,
    pub not_after: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Ok,
    Warn,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CertKind {
    ClusterCa,
    Client,
}

#[derive(Clone)]
pub struct KubeCert {
    pub kind: CertKind,
    pub info: Result<CertInfo, String>,
}

pub fn level(days_left: i64) -> Level {
    match days_left {
        d if d > WARN_DAYS => Level::Ok,
        d if d > ERROR_DAYS => Level::Warn,
        _ => Level::Error,
    }
}

// Floor, so a certificate that expired a second ago is -1, not 0.
pub fn days_left(not_after: Timestamp, now: Timestamp) -> i64 {
    (not_after.as_second() - now.as_second()).div_euclid(SECONDS_PER_DAY)
}

pub fn days_text(days_left: i64) -> String {
    match days_left {
        d if d < 0 => "expired".into(),
        1 => "1 day left".into(),
        _ => format!("{days_left} days left"),
    }
}

pub fn date_text(at: Timestamp) -> String {
    at.strftime("%Y-%m-%d").to_string()
}

// Share of the whole validity still ahead, for the gauge; 0 once expired.
pub fn share_left(info: &CertInfo, now: Timestamp) -> f64 {
    let whole = info.not_after.as_second() - info.not_before.as_second();
    let left = info.not_after.as_second() - now.as_second();
    if whole <= 0 {
        return 0.0;
    }
    (left as f64 / whole as f64).clamp(0.0, 1.0)
}

fn pem_contents(pem: &[u8]) -> Result<Vec<u8>> {
    Ok(Pem::read(Cursor::new(pem))
        .context("could not read the PEM block")?
        .0
        .contents)
}

fn timestamp(time: &ASN1Time) -> Result<Timestamp> {
    Timestamp::from_second(time.timestamp()).context("certificate date out of range")
}

pub fn cert_info(pem_or_der: &[u8]) -> Result<CertInfo> {
    let pem = pem_or_der.trim_ascii_start().starts_with(PEM_HEADER);
    let der = if pem {
        pem_contents(pem_or_der)?
    } else {
        pem_or_der.to_vec()
    };
    let (_, cert) =
        parse_x509_certificate(&der).map_err(|e| anyhow!("not an X.509 certificate: {e}"))?;
    let validity = cert.validity();
    let not_after = timestamp(&validity.not_after)?;
    Ok(CertInfo {
        not_before: timestamp(&validity.not_before)?,
        not_after,
    })
}

// kube's base64 loader is pub(crate); x509-parser's PEM reader decodes the same base64 once wrapped.
fn decode_base64(data: &str) -> Result<Vec<u8>> {
    let wrapped = format!(
        "-----BEGIN DATA-----\n{}\n-----END DATA-----\n",
        data.trim()
    );
    pem_contents(wrapped.as_bytes()).context("client-certificate-data is not valid base64")
}

fn client_cert_bytes(config: &Config) -> Option<Result<Vec<u8>>> {
    let auth = &config.auth_info;
    match (&auth.client_certificate_data, &auth.client_certificate) {
        (Some(data), _) => Some(decode_base64(data)),
        (None, Some(path)) => {
            Some(std::fs::read(path).context("could not read client-certificate"))
        }
        (None, None) => None,
    }
}

fn kube_cert(kind: CertKind, info: Result<CertInfo>) -> KubeCert {
    KubeCert {
        kind,
        info: info.map_err(|e| error_text(&e)),
    }
}

// --- START FEATURE: kubeconfig-certs ---
// Reads only certificate bytes from the config: never the client key, token or exec output.
// ponytail: the first CA of a bundle only; list each when a multi-CA kubeconfig needs it.
pub fn kubeconfig_certs(config: &Config) -> Vec<KubeCert> {
    let ca = config.root_cert.as_ref().and_then(|bundle| bundle.first());
    let ca = ca.map(|der| kube_cert(CertKind::ClusterCa, cert_info(der)));
    let client = client_cert_bytes(config)
        .map(|bytes| kube_cert(CertKind::Client, bytes.and_then(|b| cert_info(&b))));
    ca.into_iter().chain(client).collect()
}
// --- END FEATURE: kubeconfig-certs ---

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/cert.pem");
    // `openssl x509 -noout -startdate -enddate` of the fixture.
    const NOT_BEFORE: i64 = 1_797_196_927;
    const NOT_AFTER: i64 = 1_828_732_927;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    #[test]
    fn reads_the_fixture_dates() {
        let info = cert_info(FIXTURE).unwrap();
        assert_eq!(
            info,
            CertInfo {
                not_before: at(NOT_BEFORE),
                not_after: at(NOT_AFTER),
            }
        );
    }

    #[test]
    fn days_left_is_exact_and_negative_once_expired() {
        let not_after = cert_info(FIXTURE).unwrap().not_after;
        let days = |now| days_left(not_after, at(now));
        assert_eq!(days(NOT_BEFORE), 365);
        assert_eq!(days(NOT_AFTER - 31 * SECONDS_PER_DAY), 31);
        assert_eq!(days(NOT_AFTER - SECONDS_PER_DAY - 1), 1);
        assert_eq!(days(NOT_AFTER - 1), 0);
        assert_eq!(days(NOT_AFTER), 0);
        assert_eq!(days(NOT_AFTER + 1), -1);
        assert_eq!(days(NOT_AFTER + 10 * SECONDS_PER_DAY), -10);
    }

    #[test]
    fn reads_der_the_same_as_pem() {
        let der = pem_contents(FIXTURE).unwrap();
        assert_eq!(cert_info(&der).unwrap(), cert_info(FIXTURE).unwrap());
    }

    #[test]
    fn rejects_bytes_that_are_not_a_certificate() {
        assert!(cert_info(b"not a cert").is_err());
        assert!(cert_info(b"-----BEGIN CERTIFICATE-----\n!!\n").is_err());
    }

    #[test]
    fn thresholds_match_the_palette() {
        let cases = [
            (31, Level::Ok),
            (30, Level::Warn),
            (8, Level::Warn),
            (7, Level::Error),
            (0, Level::Error),
            (-1, Level::Error),
        ];
        for (days, expected) in cases {
            assert_eq!(level(days), expected, "{days} days");
        }
    }

    #[test]
    fn share_left_runs_from_one_to_zero() {
        let info = cert_info(FIXTURE).unwrap();
        let share = |now| share_left(&info, at(now));
        assert_eq!(share(NOT_BEFORE), 1.0);
        assert_eq!(share((NOT_BEFORE + NOT_AFTER) / 2), 0.5);
        assert_eq!(share(NOT_AFTER), 0.0);
        assert_eq!(share(NOT_AFTER + SECONDS_PER_DAY), 0.0);
        assert_eq!(share(NOT_BEFORE - SECONDS_PER_DAY), 1.0);
        let empty = CertInfo {
            not_after: info.not_before,
            ..info
        };
        assert_eq!(share_left(&empty, at(NOT_BEFORE)), 0.0);
    }

    #[test]
    fn decodes_base64_and_rejects_garbage() {
        assert_eq!(decode_base64(" aGk=\n").unwrap(), b"hi");
        assert!(decode_base64("not base64!").is_err());
    }
}
