use k8s_openapi::api::core::v1::ConfigMap;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;

use super::kinds::KindRow;
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};
use crate::describe::trim_meta;

#[derive(Clone, Debug, PartialEq)]
pub struct KeySize {
    pub name: String,
    pub bytes: usize,
    pub binary: bool,
}

// `data` first, then `binaryData`, each in key order, as kubectl describe lists them.
pub fn key_sizes(cm: &ConfigMap) -> Vec<KeySize> {
    let size = |name: &String, bytes: usize, binary: bool| KeySize {
        name: name.clone(),
        bytes,
        binary,
    };
    let text = cm.data.iter().flatten();
    let binary = cm.binary_data.iter().flatten();
    text.map(|(k, v)| size(k, v.len(), false))
        .chain(binary.map(|(k, v)| size(k, v.0.len(), true)))
        .collect()
}

pub fn bytes_text(bytes: usize) -> String {
    format!("{bytes} {}", if bytes == 1 { "byte" } else { "bytes" })
}

// What the describe view keeps of a ConfigMap: there is no field a value could sit in.
pub struct ConfigMapKeys {
    pub metadata: ObjectMeta,
    pub immutable: bool,
    pub keys: Vec<KeySize>,
}

impl ConfigMapKeys {
    pub fn of(cm: &ConfigMap) -> Self {
        let mut metadata = cm.metadata.clone();
        trim_meta(&mut metadata);
        Self {
            metadata,
            immutable: cm.immutable.unwrap_or(false),
            keys: key_sizes(cm),
        }
    }
}

// --- START FEATURE: configmap-row ---
#[derive(Debug, PartialEq)]
pub struct ConfigMapRow {
    id: Identity,
    pub data: usize,
}

impl KindRow for ConfigMapRow {
    type Obj = ConfigMap;
    const COLUMNS: &'static [&'static str] = &["NAMESPACE", "NAME", "DATA", "AGE"];

    fn from_obj(obj: &ConfigMap) -> Self {
        let text = obj.data.as_ref().map_or(0, |d| d.len());
        let binary = obj.binary_data.as_ref().map_or(0, |d| d.len());
        Self {
            id: identity(&obj.metadata),
            data: text + binary,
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
        vec![self.data.to_string()]
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::config_map(obj)
    }
}
// --- END FEATURE: configmap-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::row_of;
    use k8s_openapi::serde_json::{self, from_value, json};

    #[test]
    fn the_captured_configmap_equals_the_kubectl_line_and_its_row_holds_no_value() {
        let base = format!(
            "{}/tests/fixtures/configmaps/app-settings",
            env!("CARGO_MANIFEST_DIR")
        );
        let read = |ext: &str| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        let row = row_of::<ConfigMapRow>(&serde_json::from_str(&read("json")).unwrap());
        let line = read("txt");
        let words: Vec<_> = line.split_whitespace().collect();
        assert_eq!([&row.name, &row.cells[0]], words[..words.len() - 1]);
        assert_eq!(row.namespace.as_deref(), Some("lab"));
        assert!(!format!("{row:?}").contains("dummy-value-k8rs"));
    }

    #[test]
    fn text_and_binary_keys_are_counted_and_binary_is_measured_decoded() {
        let cm: ConfigMap = from_value(json!({
            "data": {"b": "é", "a": ""}, "binaryData": {"logo": "AAEC"}
        }))
        .unwrap();
        assert_eq!(row_of::<ConfigMapRow>(&cm).cells, ["3"]);
        let sizes: Vec<_> = key_sizes(&cm)
            .into_iter()
            .map(|k| (k.name, k.bytes, k.binary))
            .collect();
        let want = [("a", 0, false), ("b", 2, false), ("logo", 3, true)];
        assert_eq!(sizes, want.map(|(n, b, bin)| (n.to_owned(), b, bin)));
        assert_eq!(row_of::<ConfigMapRow>(&ConfigMap::default()).cells, ["0"]);
    }

    #[test]
    fn hostile_configmap_text_reaches_the_row_stripped_and_cut() {
        let bad = format!("x\x1b[2J{}", "n".repeat(10_000));
        let cm: ConfigMap = from_value(json!({
            "metadata": {"name": bad, "namespace": bad}, "data": {bad.clone(): "v"}
        }))
        .unwrap();
        let row = row_of::<ConfigMapRow>(&cm);
        for text in [&row.name, row.namespace.as_ref().unwrap()] {
            assert!(!text.contains('\x1b') && text.chars().count() < 1000);
        }
        let summary = format!("{:?}", row.summary);
        assert!(!summary.contains("\\u{1b}") && summary.len() < 3000);
    }
}
