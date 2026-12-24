use std::collections::BTreeMap;

use anyhow::{Context, Result};
use k8s_openapi::ByteString;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    ConfigMap, Node, PersistentVolume, PersistentVolumeClaim, Pod, PodSpec, Service,
};
use k8s_openapi::api::networking::v1::{Ingress, IngressClass, NetworkPolicy};
use k8s_openapi::api::storage::v1::StorageClass;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::serde::Serialize;
use kube::Resource;

use crate::describe::{is_object_copy, mask_env_with};
use crate::k8s::{LOG_LINE_MAX, cut_line, strip_control};

const TAB: &str = "    ";
pub const HIDDEN: &str = "<hidden · v reveals>";
// A binary value is written as base64, so these bytes are the ones that read `hidden+v+reveals`.
const HIDDEN_BYTES: &[u8] = b"\x86\x27\x5d\x7a\x7f\xaf\xfa\xb7\xaf\x79\xa9\x6c";

fn hide_list(list: Option<&mut Vec<String>>) {
    list.into_iter().flatten().for_each(|v| *v = HIDDEN.into());
}

fn hide(map: Option<&mut BTreeMap<String, String>>) {
    let values = map.into_iter().flat_map(BTreeMap::values_mut);
    values.for_each(|v| *v = HIDDEN.into());
}

pub trait Shown: Resource + Serialize + Clone + PartialEq {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        None
    }
    // Replaces every value that needs `v` to be seen; a kind that holds others than env overrides it.
    fn mask_values(&mut self) {
        self.pod_spec_mut()
            .into_iter()
            .for_each(|spec| mask_env_with(spec, HIDDEN));
    }
    // The metadata of a workload's pod template, which holds annotations of its own.
    fn template_meta_mut(&mut self) -> Option<&mut ObjectMeta> {
        None
    }
}

impl Shown for Pod {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.as_mut()
    }
}

impl Shown for Node {}
impl Shown for Service {}
impl Shown for HorizontalPodAutoscaler {}
impl Shown for Ingress {}
impl Shown for IngressClass {}
impl Shown for NetworkPolicy {}
impl Shown for PersistentVolumeClaim {}

// --- START FEATURE: hide-config-values ---
// A ConfigMap's values, and the free-form volume settings an admin can put a password in, stay
// hidden until `v` (security.md). The keys stay visible.
impl Shown for ConfigMap {
    fn mask_values(&mut self) {
        hide(self.data.as_mut());
        let binary = self.binary_data.iter_mut().flat_map(BTreeMap::values_mut);
        binary.for_each(|v| *v = ByteString(HIDDEN_BYTES.to_vec()));
    }
}

impl Shown for StorageClass {
    fn mask_values(&mut self) {
        hide(self.parameters.as_mut());
        hide_list(self.mount_options.as_mut());
    }
}

impl Shown for PersistentVolume {
    fn mask_values(&mut self) {
        let Some(spec) = self.spec.as_mut() else {
            return;
        };
        hide(spec.csi.as_mut().and_then(|c| c.volume_attributes.as_mut()));
        hide(spec.flex_volume.as_mut().and_then(|f| f.options.as_mut()));
        hide_list(spec.mount_options.as_mut());
    }
}
// --- END FEATURE: hide-config-values ---

// A workload's env lives in its pod template, which the view masks like a pod's.
impl Shown for Deployment {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.template.spec.as_mut()
    }
    fn template_meta_mut(&mut self) -> Option<&mut ObjectMeta> {
        self.spec.template.metadata.as_mut()
    }
}

impl Shown for StatefulSet {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.template.spec.as_mut()
    }
    fn template_meta_mut(&mut self) -> Option<&mut ObjectMeta> {
        self.spec.template.metadata.as_mut()
    }
}

impl Shown for DaemonSet {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.template.spec.as_mut()
    }
    fn template_meta_mut(&mut self) -> Option<&mut ObjectMeta> {
        self.spec.template.metadata.as_mut()
    }
}

impl Shown for Job {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.as_mut()?.template.spec.as_mut()
    }
    fn template_meta_mut(&mut self) -> Option<&mut ObjectMeta> {
        self.spec.as_mut()?.template.metadata.as_mut()
    }
}

impl Shown for CronJob {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.job_template.spec.as_mut()?.template.spec.as_mut()
    }
    fn template_meta_mut(&mut self) -> Option<&mut ObjectMeta> {
        self.spec
            .job_template
            .spec
            .as_mut()?
            .template
            .metadata
            .as_mut()
    }
}

// --- START FEATURE: yaml-shown ---
// What the YAML view may show of an object. Unless `reveal`, the values `mask_values`
// hides and any annotation that repeats the object never reach the text (security.md).
pub fn shown<K: Shown>(obj: &K, reveal: bool) -> K {
    let mut obj = obj.clone();
    let meta = obj.meta_mut();
    meta.managed_fields = None;
    if !reveal {
        if let Some(notes) = meta.annotations.as_mut() {
            notes.retain(|k, v| !is_object_copy(k, v));
            if notes.is_empty() {
                meta.annotations = None;
            }
        }
        obj.mask_values();
    }
    obj
}
// --- END FEATURE: yaml-shown ---

pub fn to_yaml<K: Serialize>(obj: &K) -> Result<String> {
    serde_saphyr::to_string(obj).context("could not write the object as YAML")
}

// The finished text of the view and whether a reveal would change it. It is built where the
// watch delivers the object, so a hidden view never holds a value it hides.
// No Debug: revealed, the lines hold the values.
pub struct YamlDoc {
    pub lines: Vec<YamlLine>,
    pub hidden: bool,
}

pub struct YamlLine {
    pub text: String,
    // The whole line's size in bytes, when `text` is only its start.
    pub cut_from: Option<usize>,
}

impl YamlLine {
    fn of(raw: &str) -> Self {
        // A tab is a control character that would be dropped, and a config file's words would run together.
        let whole = strip_control(&raw.replace('\t', TAB));
        let mut text = cut_line(&whole);
        let cut_from = (whole.len() > LOG_LINE_MAX && text.ends_with('…')).then_some(whole.len());
        if cut_from.is_some() {
            text.pop();
        }
        Self { text, cut_from }
    }
}

pub fn yaml_doc<K: Shown, const REVEAL: bool>(obj: &K) -> YamlDoc {
    let hidden = shown(obj, false) != shown(obj, true);
    let text = to_yaml(&shown(obj, REVEAL)).unwrap_or_else(|e| format!("× {e}"));
    YamlDoc {
        lines: text.lines().map(YamlLine::of).collect(),
        hidden,
    }
}

#[cfg(test)]
mod tests;
