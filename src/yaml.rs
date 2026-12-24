use std::collections::BTreeMap;

use anyhow::{Context, Result};
use k8s_openapi::ByteString;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    ConfigMap, ContainerState, Node, PersistentVolume, PersistentVolumeClaim, Pod, PodSpec,
    PodStatus, Service,
};
use k8s_openapi::api::networking::v1::{Ingress, IngressClass, NetworkPolicy};
use k8s_openapi::api::storage::v1::StorageClass;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::serde::Serialize;
use kube::Resource;

use crate::describe::{is_object_copy, mask_env_with};
use crate::k8s::{LOG_LINE_MAX, cut_line, hide_queries, strip_control};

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

fn hide_volume_settings(spec: &mut PodSpec) {
    for volume in spec.volumes.iter_mut().flatten() {
        let claim = volume.ephemeral.as_mut();
        let claim = claim.and_then(|e| e.volume_claim_template.as_mut());
        claim.and_then(|c| c.metadata.as_mut()).map(drop_copies);
        hide(
            volume
                .csi
                .as_mut()
                .and_then(|c| c.volume_attributes.as_mut()),
        );
        hide(volume.flex_volume.as_mut().and_then(|f| f.options.as_mut()));
        if let Some(git) = volume.git_repo.as_mut() {
            git.repository = HIDDEN.into();
        }
    }
}

fn hide_pod_spec(spec: &mut PodSpec) {
    mask_env_with(spec, HIDDEN);
    hide_volume_settings(spec);
}

fn hide_status_queries(status: &mut PodStatus) {
    let all = [
        &mut status.init_container_statuses,
        &mut status.container_statuses,
        &mut status.ephemeral_container_statuses,
    ];
    let containers = all.into_iter().flatten().flatten();
    let states = containers.flat_map(|c| [&mut c.state, &mut c.last_state]);
    for ContainerState {
        waiting,
        terminated,
        ..
    } in states.flatten()
    {
        let waiting = waiting.as_mut().and_then(|w| w.message.as_mut());
        let ended = terminated.as_mut().and_then(|t| t.message.as_mut());
        for message in waiting.into_iter().chain(ended) {
            *message = hide_queries(message, HIDDEN);
        }
    }
}

fn drop_copies(meta: &mut ObjectMeta) {
    if let Some(notes) = meta.annotations.as_mut() {
        notes.retain(|k, v| !is_object_copy(k, v));
        if notes.is_empty() {
            meta.annotations = None;
        }
    }
}

pub trait Shown: Resource + Serialize + Clone + PartialEq {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        None
    }
    // Replaces every value that needs `v` to be seen; a kind that holds others than a pod spec's overrides it.
    fn mask_values(&mut self) {
        if let Some(spec) = self.pod_spec_mut() {
            hide_pod_spec(spec);
        }
    }
    // The metadata of the templates inside a workload, which hold annotations of their own.
    fn inner_metas_mut(&mut self) -> Vec<&mut ObjectMeta> {
        Vec::new()
    }
}

impl Shown for Pod {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.as_mut()
    }
    fn mask_values(&mut self) {
        self.pod_spec_mut().map(hide_pod_spec);
        self.status.iter_mut().for_each(hide_status_queries);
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
    fn inner_metas_mut(&mut self) -> Vec<&mut ObjectMeta> {
        self.spec.template.metadata.iter_mut().collect()
    }
}

impl Shown for StatefulSet {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.template.spec.as_mut()
    }
    fn inner_metas_mut(&mut self) -> Vec<&mut ObjectMeta> {
        let claims = self.spec.volume_claim_templates.iter_mut().flatten();
        let template = self.spec.template.metadata.iter_mut();
        template.chain(claims.map(|c| &mut c.metadata)).collect()
    }
}

impl Shown for DaemonSet {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.template.spec.as_mut()
    }
    fn inner_metas_mut(&mut self) -> Vec<&mut ObjectMeta> {
        self.spec.template.metadata.iter_mut().collect()
    }
}

impl Shown for Job {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.as_mut()?.template.spec.as_mut()
    }
    fn inner_metas_mut(&mut self) -> Vec<&mut ObjectMeta> {
        let spec = self.spec.iter_mut();
        spec.flat_map(|s| s.template.metadata.as_mut()).collect()
    }
}

impl Shown for CronJob {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.job_template.spec.as_mut()?.template.spec.as_mut()
    }
    fn inner_metas_mut(&mut self) -> Vec<&mut ObjectMeta> {
        let job = &mut self.spec.job_template;
        let pod = job
            .spec
            .iter_mut()
            .flat_map(|s| s.template.metadata.as_mut());
        job.metadata.iter_mut().chain(pod).collect()
    }
}

// --- START FEATURE: yaml-shown ---
// What the YAML view may show of an object. Unless `reveal`, the values `mask_values`
// hides and any annotation that repeats the object never reach the text (security.md).
pub fn shown<K: Shown>(obj: &K, reveal: bool) -> K {
    let mut obj = obj.clone();
    obj.meta_mut().managed_fields = None;
    if !reveal {
        drop_copies(obj.meta_mut());
        obj.inner_metas_mut().into_iter().for_each(drop_copies);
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
