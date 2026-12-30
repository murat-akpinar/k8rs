use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::{PersistentVolume, PersistentVolumeClaim};
use k8s_openapi::api::storage::v1::StorageClass;
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;

use super::cut_text;
use super::kinds::{KindRow, Mark};
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};

const UNSET: &str = "<unset>";
const TERMINATING: &str = "Terminating";
pub const BETA_CLASS: &str = "volume.beta.kubernetes.io/storage-class";
const DEFAULT_CLASS: [&str; 2] = [
    "storageclass.kubernetes.io/is-default-class",
    "storageclass.beta.kubernetes.io/is-default-class",
];
pub(super) const DEFAULT_MARK: &str = " (default)";
const ACCESS_MODES: [(&str, &str); 4] = [
    ("ReadWriteOnce", "RWO"),
    ("ReadOnlyMany", "ROX"),
    ("ReadWriteMany", "RWX"),
    ("ReadWriteOncePod", "RWOP"),
];

pub(super) fn text(field: Option<&String>) -> String {
    cut_text(field.map_or("", String::as_str))
}

pub(super) fn text_or(field: Option<&String>, missing: &str) -> String {
    cut_text(field.map_or(missing, String::as_str))
}

pub(super) fn annotation<'a>(meta: &'a ObjectMeta, key: &str) -> Option<&'a String> {
    meta.annotations.as_ref()?.get(key)
}

// kubectl's order, each mode once; a mode it does not know is left out.
fn access_modes(modes: Option<&Vec<String>>) -> String {
    let has = |long: &str| modes.is_some_and(|all| all.iter().any(|m| m == long));
    let short: Vec<&str> = ACCESS_MODES
        .iter()
        .filter(|(long, _)| has(long))
        .map(|(_, short)| *short)
        .collect();
    short.join(",")
}

// kubectl prints a missing quantity as `0`.
pub(super) fn storage(capacity: Option<&BTreeMap<String, Quantity>>) -> String {
    let size = capacity.and_then(|c| c.get("storage"));
    size.map_or_else(|| "0".into(), |q| cut_text(&q.0))
}

fn phase(meta: &ObjectMeta, phase: Option<&String>) -> String {
    match meta.deletion_timestamp {
        Some(_) => TERMINATING.into(),
        None => text(phase),
    }
}

// The phases of claims and volumes; an `Available` volume is free, which is neither good nor bad.
fn phase_mark(status: &str) -> Mark {
    match status {
        "Bound" => Mark::Ok,
        "Pending" | "Released" => Mark::Warn,
        "Lost" | "Failed" => Mark::Error,
        _ => Mark::None,
    }
}

// The API checks the name in the spec, but not the one in the old annotation.
pub(super) fn raw_class<'a>(meta: &'a ObjectMeta, spec: Option<&'a String>) -> &'a str {
    annotation(meta, BETA_CLASS)
        .or(spec)
        .map_or("", String::as_str)
}

fn storage_class(meta: &ObjectMeta, spec: Option<&String>) -> String {
    cut_text(raw_class(meta, spec))
}

// --- START FEATURE: pvc-row ---
#[derive(Debug, PartialEq)]
pub struct PvcRow {
    id: Identity,
    pub status: String,
    pub volume: String,
    pub capacity: String,
    pub access_modes: String,
    pub storage_class: String,
    pub volume_attributes_class: String,
}

impl KindRow for PvcRow {
    type Obj = PersistentVolumeClaim;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "STATUS",
        "VOLUME",
        "CAPACITY",
        "ACCESS MODES",
        "STORAGECLASS",
        "VOLUMEATTRIBUTESCLASS",
        "AGE",
    ];

    fn from_obj(obj: &PersistentVolumeClaim) -> Self {
        let (meta, spec, status) = (&obj.metadata, obj.spec.as_ref(), obj.status.as_ref());
        let volume = text(spec.and_then(|s| s.volume_name.as_ref()));
        let (capacity, modes) = if volume.is_empty() {
            Default::default()
        } else {
            (
                storage(status.and_then(|s| s.capacity.as_ref())),
                access_modes(status.and_then(|s| s.access_modes.as_ref())),
            )
        };
        Self {
            id: identity(meta),
            status: phase(meta, status.and_then(|s| s.phase.as_ref())),
            volume,
            capacity,
            access_modes: modes,
            storage_class: storage_class(meta, spec.and_then(|s| s.storage_class_name.as_ref())),
            volume_attributes_class: text_or(
                spec.and_then(|s| s.volume_attributes_class_name.as_ref()),
                UNSET,
            ),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        Some(&self.id.namespace)
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![
            self.status.clone(),
            self.volume.clone(),
            self.capacity.clone(),
            self.access_modes.clone(),
            self.storage_class.clone(),
            self.volume_attributes_class.clone(),
        ]
    }
    fn mark(&self) -> Mark {
        phase_mark(&self.status)
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::claim(obj, self)
    }
}
// --- END FEATURE: pvc-row ---

// --- START FEATURE: pv-row ---
#[derive(Debug, PartialEq)]
pub struct PvRow {
    id: Identity,
    pub capacity: String,
    pub access_modes: String,
    pub reclaim_policy: String,
    pub status: String,
    pub claim: String,
    pub storage_class: String,
    pub volume_attributes_class: String,
    pub reason: String,
}

impl KindRow for PvRow {
    type Obj = PersistentVolume;
    const COLUMNS: &'static [&'static str] = &[
        "NAME",
        "CAPACITY",
        "ACCESS MODES",
        "RECLAIM POLICY",
        "STATUS",
        "CLAIM",
        "STORAGECLASS",
        "VOLUMEATTRIBUTESCLASS",
        "REASON",
        "AGE",
    ];

    fn from_obj(obj: &PersistentVolume) -> Self {
        let (meta, spec, status) = (&obj.metadata, obj.spec.as_ref(), obj.status.as_ref());
        let claim = spec.and_then(|s| s.claim_ref.as_ref());
        Self {
            id: identity(meta),
            capacity: storage(spec.and_then(|s| s.capacity.as_ref())),
            access_modes: access_modes(spec.and_then(|s| s.access_modes.as_ref())),
            reclaim_policy: text(spec.and_then(|s| s.persistent_volume_reclaim_policy.as_ref())),
            status: phase(meta, status.and_then(|s| s.phase.as_ref())),
            claim: claim.map_or_else(String::new, |c| {
                format!("{}/{}", text(c.namespace.as_ref()), text(c.name.as_ref()))
            }),
            storage_class: storage_class(meta, spec.and_then(|s| s.storage_class_name.as_ref())),
            volume_attributes_class: text_or(
                spec.and_then(|s| s.volume_attributes_class_name.as_ref()),
                UNSET,
            ),
            reason: text(status.and_then(|s| s.reason.as_ref())),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        None
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![
            self.capacity.clone(),
            self.access_modes.clone(),
            self.reclaim_policy.clone(),
            self.status.clone(),
            self.claim.clone(),
            self.storage_class.clone(),
            self.volume_attributes_class.clone(),
            self.reason.clone(),
        ]
    }
    fn mark(&self) -> Mark {
        phase_mark(&self.status)
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::volume(obj, self)
    }
}
// --- END FEATURE: pv-row ---

// --- START FEATURE: storage-class-row ---
// kubectl marks only the newest default; here every annotated class is marked, so a doubled default shows.
#[derive(Debug, PartialEq)]
pub struct StorageClassRow {
    id: Identity,
    pub default: bool,
    pub provisioner: String,
    pub reclaim_policy: String,
    pub volume_binding_mode: String,
    pub allow_volume_expansion: bool,
}

impl KindRow for StorageClassRow {
    type Obj = StorageClass;
    const COLUMNS: &'static [&'static str] = &[
        "NAME",
        "PROVISIONER",
        "RECLAIMPOLICY",
        "VOLUMEBINDINGMODE",
        "ALLOWVOLUMEEXPANSION",
        "AGE",
    ];

    fn from_obj(obj: &StorageClass) -> Self {
        let meta = &obj.metadata;
        Self {
            id: identity(meta),
            default: DEFAULT_CLASS
                .iter()
                .any(|key| annotation(meta, key).is_some_and(|v| v == "true")),
            provisioner: cut_text(&obj.provisioner),
            reclaim_policy: text_or(obj.reclaim_policy.as_ref(), "Delete"),
            volume_binding_mode: text_or(obj.volume_binding_mode.as_ref(), "Immediate"),
            allow_volume_expansion: obj.allow_volume_expansion.unwrap_or(false),
        }
    }
    fn name(&self) -> &str {
        &self.id.name
    }
    fn namespace(&self) -> Option<&str> {
        None
    }
    fn created(&self) -> Option<Timestamp> {
        self.id.created
    }
    fn cells(&self) -> Vec<String> {
        vec![
            self.provisioner.clone(),
            self.reclaim_policy.clone(),
            self.volume_binding_mode.clone(),
            self.allow_volume_expansion.to_string(),
        ]
    }
    fn suffix(&self) -> &'static str {
        if self.default { DEFAULT_MARK } else { "" }
    }
    fn summary(&self, _: &Self::Obj) -> Summary {
        summary::storage_class(self)
    }
}
// --- END FEATURE: storage-class-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::TableRow;
    use crate::k8s::kinds::row_of;
    use k8s_openapi::serde::de::DeserializeOwned;
    use k8s_openapi::serde_json::{self, from_value, json};

    fn fixture<K: DeserializeOwned>(path: &str) -> (K, String) {
        let base = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
        let read = |ext: &str| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        (serde_json::from_str(&read("json")).unwrap(), read("txt"))
    }

    // Name and cells as kubectl prints them, blank cells left out, AGE dropped.
    fn same_as_kubectl(row: &TableRow, line: &str) {
        let words: Vec<_> = line.split_whitespace().collect();
        let drawn = format!("{}{} {}", row.name, row.suffix, row.cells.join(" "));
        let drawn: Vec<_> = drawn.split_whitespace().collect();
        assert_eq!(drawn, words[..words.len() - 1]);
    }

    #[test]
    fn the_captured_claims_equal_the_kubectl_lines() {
        let (bound, line) = fixture("pvcs/data");
        let row = row_of::<PvcRow>(&bound);
        same_as_kubectl(&row, &line);
        assert_eq!(row.namespace.as_deref(), Some("lab"));
        assert_eq!(
            (row.cells[0].as_str(), row.cells[3].as_str()),
            ("Bound", "RWO")
        );
        let (pending, line) = fixture("pvcs/unbound");
        let row = row_of::<PvcRow>(&pending);
        same_as_kubectl(&row, &line);
        assert_eq!(row.cells, ["Pending", "", "", "", "none-such", UNSET]);
    }

    #[test]
    fn the_captured_volume_equals_the_kubectl_line_and_has_no_namespace() {
        let (pv, line) = fixture("pvs/data");
        let row = row_of::<PvRow>(&pv);
        same_as_kubectl(&row, &line);
        assert_eq!(row.namespace, None);
        assert_eq!(
            (row.cells[4].as_str(), row.cells[7].as_str()),
            ("lab/data", "")
        );
    }

    #[test]
    fn the_captured_default_class_is_marked_beside_its_plain_name() {
        let (class, line) = fixture("storageclasses/standard");
        let row = row_of::<StorageClassRow>(&class);
        same_as_kubectl(&row, &line);
        assert_eq!((row.name.as_str(), row.suffix), ("standard", " (default)"));
        assert_eq!(row.namespace, None);
    }

    fn class(annotations: serde_json::Value) -> TableRow {
        let obj: StorageClass = from_value(json!({
            "metadata": {"name": "c", "annotations": annotations}, "provisioner": "p"
        }))
        .unwrap();
        row_of::<StorageClassRow>(&obj)
    }

    #[test]
    fn a_class_reads_kubectl_defaults_and_only_true_marks_it() {
        let ga = "storageclass.kubernetes.io/is-default-class";
        let plain = class(json!({ga: "false"}));
        assert_eq!(plain.cells, ["p", "Delete", "Immediate", "false"]);
        assert_eq!(plain.suffix, "");
        let beta = class(json!({"storageclass.beta.kubernetes.io/is-default-class": "true"}));
        assert_eq!(beta.suffix, DEFAULT_MARK);
    }

    #[test]
    fn a_deleted_claim_is_terminating_and_its_modes_come_short_ordered_and_once() {
        let pvc: PersistentVolumeClaim = from_value(json!({
            "metadata": {"name": "c", "namespace": "lab", "deletionTimestamp": "2026-12-20T09:37:49Z",
                "annotations": {BETA_CLASS: "old"}},
            "spec": {"volumeName": "v", "storageClassName": "new", "volumeAttributesClassName": "gold"},
            "status": {"phase": "Bound", "accessModes":
                ["ReadWriteOncePod", "ReadWriteMany", "ReadOnlyMany", "ReadWriteOnce", "ReadWriteMany", "Odd"]}
        }))
        .unwrap();
        assert_eq!(
            row_of::<PvcRow>(&pvc).cells,
            [TERMINATING, "v", "0", "RWO,ROX,RWX,RWOP", "old", "gold"]
        );
    }

    #[test]
    fn an_empty_volume_reads_without_a_claim_or_a_status() {
        let row = row_of::<PvRow>(&PersistentVolume::default());
        assert_eq!(row.cells, ["0", "", "", "", "", "", UNSET, ""]);
    }

    #[test]
    fn hostile_storage_text_reaches_the_rows_stripped_and_cut() {
        let bad = format!("x\x1b[2J{}", "n".repeat(10_000));
        let pv: PersistentVolume = from_value(json!({
            "metadata": {"name": bad},
            "spec": {"claimRef": {"namespace": bad, "name": bad}, "storageClassName": bad,
                "capacity": {"storage": bad}, "persistentVolumeReclaimPolicy": bad,
                "volumeAttributesClassName": bad},
            "status": {"phase": bad, "reason": bad}
        }))
        .unwrap();
        let pvc: PersistentVolumeClaim = from_value(json!({
            "metadata": {"name": bad, "namespace": bad},
            "spec": {"volumeName": bad, "storageClassName": bad, "volumeAttributesClassName": bad},
            "status": {"phase": bad, "capacity": {"storage": bad}}
        }))
        .unwrap();
        let class: StorageClass = from_value(json!({
            "metadata": {"name": bad}, "provisioner": bad, "reclaimPolicy": bad,
            "volumeBindingMode": bad
        }))
        .unwrap();
        let rows = [
            row_of::<PvRow>(&pv),
            row_of::<PvcRow>(&pvc),
            row_of::<StorageClassRow>(&class),
        ];
        for text in rows.iter().flat_map(|r| r.cells.iter().chain([&r.name])) {
            assert!(!text.contains('\x1b') && text.chars().count() < 1000);
        }
    }
}
