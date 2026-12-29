use std::collections::BTreeMap;

use anyhow::{Context, Result};
use k8s_openapi::ByteString;
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    ConfigMap, ContainerStatus, Node, PersistentVolume, PersistentVolumeClaim, Pod, PodSpec,
    Service, VolumeHealthCondition,
};
use k8s_openapi::api::networking::v1::{Ingress, IngressClass, NetworkPolicy};
use k8s_openapi::api::storage::v1::StorageClass;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::serde::Serialize;
use k8s_openapi::serde_json::Value;
use kube::Resource;
use kube::core::DynamicObject;

use crate::describe::{is_hidden_annotation, is_made_from_gateway, mask_env_with, mask_list};
use crate::k8s::{LOG_LINE_MAX, cut_line, hide_in_message, strip_control};

const TAB: &str = "    ";
pub const HIDDEN: &str = "<hidden · v reveals>";
// A binary value is written as base64, so these bytes are the ones that read `hidden+v+reveals`.
const HIDDEN_BYTES: &[u8] = b"\x86\x27\x5d\x7a\x7f\xaf\xfa\xb7\xaf\x79\xa9\x6c";

fn hide(map: Option<&mut BTreeMap<String, String>>) {
    let values = map.into_iter().flat_map(BTreeMap::values_mut);
    values.for_each(|v| *v = HIDDEN.into());
}

fn hide_volume_settings(spec: &mut PodSpec) {
    for volume in spec.volumes.iter_mut().flatten() {
        let claim = volume.ephemeral.as_mut();
        let claim = claim.and_then(|e| e.volume_claim_template.as_mut());
        if let Some(meta) = claim.and_then(|c| c.metadata.as_mut()) {
            hide_annotations(meta, false);
        }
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

// The messages under `status.conditions` of any typed object.
macro_rules! condition_messages {
    ($obj:expr) => {{
        let conditions = $obj.status.iter_mut().flat_map(|s| &mut s.conditions);
        conditions.flatten().filter_map(|c| c.message.as_mut())
    }};
}

fn container_messages(
    lists: [&mut Option<Vec<ContainerStatus>>; 3],
) -> impl Iterator<Item = &mut String> {
    lists.into_iter().flatten().flatten().flat_map(|c| {
        let states = [&mut c.state, &mut c.last_state].into_iter().flatten();
        let states = states.flat_map(|s| {
            let waiting = s.waiting.as_mut().and_then(|w| w.message.as_mut());
            let ended = s.terminated.as_mut().and_then(|t| t.message.as_mut());
            waiting.into_iter().chain(ended)
        });
        let devices = c.allocated_resources_status.iter_mut().flatten();
        let devices = devices.flat_map(|d| d.resources.iter_mut().flatten());
        states.chain(devices.filter_map(|r| r.message.as_mut()))
    })
}

fn health_messages(
    conditions: &mut Option<Vec<VolumeHealthCondition>>,
) -> impl Iterator<Item = &mut String> {
    let all = conditions.iter_mut().flatten();
    all.filter_map(|c| c.message.as_mut())
}

// `all`: also the values of those that repeat nothing.
fn hide_annotations(meta: &mut ObjectMeta, all: bool) {
    if let Some(notes) = meta.annotations.as_mut() {
        notes.retain(|k, v| !is_hidden_annotation(k, v));
        if notes.is_empty() {
            meta.annotations = None;
        }
    }
    if all || is_made_from_gateway(meta) {
        hide(meta.annotations.as_mut());
    }
}

pub trait Shown: Resource + Serialize + Clone + PartialEq {
    // Whether an annotation of this kind can hold a password as a setting: an ingress controller's
    // snippet, a load balancer's options. Then the keys are shown and the values need `v`.
    const HIDES_ANNOTATIONS: bool = false;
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
    // What controllers and drivers wrote under `status`; an address or a command in it can hold a token. Apart from
    // `mask_values`, because the describe view keeps an object masked by that and draws `…` itself.
    fn messages_mut(&mut self) -> Vec<&mut String> {
        Vec::new()
    }
}

impl Shown for Pod {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.as_mut()
    }
    fn messages_mut(&mut self) -> Vec<&mut String> {
        let Some(status) = self.status.as_mut() else {
            return Vec::new();
        };
        let conditions = status.conditions.iter_mut().flatten();
        let mut all: Vec<_> = conditions.filter_map(|c| c.message.as_mut()).collect();
        all.extend(status.message.as_mut());
        all.extend(container_messages([
            &mut status.init_container_statuses,
            &mut status.container_statuses,
            &mut status.ephemeral_container_statuses,
        ]));
        let volumes = status.volume_health.iter_mut().flatten();
        all.extend(volumes.flat_map(|v| health_messages(&mut v.health_conditions)));
        all
    }
}

impl Shown for Node {
    fn messages_mut(&mut self) -> Vec<&mut String> {
        condition_messages!(self).collect()
    }
}

impl Shown for Service {
    const HIDES_ANNOTATIONS: bool = true;
    fn messages_mut(&mut self) -> Vec<&mut String> {
        let conditions = self.status.iter_mut().flat_map(|s| &mut s.conditions);
        conditions.flatten().map(|c| &mut c.message).collect()
    }
}

impl Shown for HorizontalPodAutoscaler {
    fn messages_mut(&mut self) -> Vec<&mut String> {
        condition_messages!(self).collect()
    }
}

impl Shown for PersistentVolumeClaim {
    fn messages_mut(&mut self) -> Vec<&mut String> {
        let Some(status) = self.status.as_mut() else {
            return Vec::new();
        };
        let conditions = status.conditions.iter_mut().flatten();
        let conditions = conditions.filter_map(|c| c.message.as_mut());
        let health = status.health_status.iter_mut();
        let health = health.flat_map(|h| health_messages(&mut h.health_conditions));
        conditions.chain(health).collect()
    }
}

impl Shown for Ingress {
    const HIDES_ANNOTATIONS: bool = true;
}
impl Shown for IngressClass {}
impl Shown for NetworkPolicy {}

// --- START FEATURE: hide-route-values ---
// An HTTPRoute's header values, matched on or set by a filter, can be a token (security.md), so
// they, the query values and a listener's free-form TLS options stay hidden until `v`. Found by
// path, whatever the object says it is.
fn each<'a>(holder: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    let found = holder.get_mut(key).and_then(Value::as_array_mut);
    found.into_iter().flatten()
}

fn hide_named_values(holder: &mut Value, keys: [&str; 2]) {
    for key in keys {
        for value in each(holder, key).filter_map(|pair| pair.get_mut("value")) {
            *value = HIDDEN.into();
        }
    }
}

fn hide_new_path_query(path: &mut Value) {
    for key in ["replaceFullPath", "replacePrefixMatch"] {
        if let Some(value) = path.get_mut(key) {
            let start = value.as_str().and_then(|p| p.split_once('?'));
            if let Some((start, _)) = start {
                *value = format!("{start}?{HIDDEN}").into();
            }
        }
    }
}

fn hide_filter_values(holder: &mut Value) {
    for filter in each(holder, "filters") {
        for key in ["requestHeaderModifier", "responseHeaderModifier"] {
            if let Some(headers) = filter.get_mut(key) {
                hide_named_values(headers, ["set", "add"]);
            }
        }
        for key in ["requestRedirect", "urlRewrite"] {
            if let Some(path) = filter.get_mut(key).and_then(|f| f.get_mut("path")) {
                hide_new_path_query(path);
            }
        }
    }
}

// A Gateway's annotations for the objects made from it are a plain map, not an `ObjectMeta`. They
// end up on its Service, whose values are hidden too.
fn hide_infrastructure_annotations(spec: &mut Value) {
    let Some(infrastructure) = spec.get_mut("infrastructure") else {
        return;
    };
    let notes = infrastructure.get_mut("annotations");
    let Some(notes) = notes.and_then(Value::as_object_mut) else {
        return;
    };
    let before = notes.len();
    notes.retain(|k, v| !is_hidden_annotation(k, v.as_str().unwrap_or_default()));
    if notes.is_empty() && before > 0 {
        infrastructure
            .as_object_mut()
            .map(|i| i.remove("annotations"));
    } else {
        notes.values_mut().for_each(|v| *v = HIDDEN.into());
    }
}

// A Gateway controller may copy the annotations of a Gateway to the Service it makes (Istio does).
impl Shown for DynamicObject {
    const HIDES_ANNOTATIONS: bool = true;
    fn mask_values(&mut self) {
        let Some(spec) = self.data.get_mut("spec") else {
            return;
        };
        hide_infrastructure_annotations(spec);
        for listener in each(spec, "listeners") {
            let options = listener.pointer_mut("/tls/options");
            let options = options.and_then(Value::as_object_mut);
            let values = options.into_iter().flat_map(|o| o.values_mut());
            values.for_each(|v| *v = HIDDEN.into());
        }
        for rule in each(spec, "rules") {
            each(rule, "matches").for_each(|m| hide_named_values(m, ["headers", "queryParams"]));
            hide_filter_values(rule);
            each(rule, "backendRefs").for_each(hide_filter_values);
        }
    }
    fn messages_mut(&mut self) -> Vec<&mut String> {
        let Some(status) = self.data.get_mut("status").and_then(Value::as_object_mut) else {
            return Vec::new();
        };
        let lists = status.iter_mut().flat_map(|(key, list)| {
            let list = list.as_array_mut().into_iter().flatten();
            let nested = key != "conditions";
            list.flat_map(move |item| match nested {
                true => each(item, "conditions").collect(),
                false => vec![item],
            })
        });
        let messages = lists.filter_map(|c| match c.get_mut("message") {
            Some(Value::String(message)) => Some(message),
            _ => None,
        });
        messages.collect()
    }
}
// --- END FEATURE: hide-route-values ---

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
        mask_list(self.mount_options.as_mut(), HIDDEN);
    }
}

impl Shown for PersistentVolume {
    fn mask_values(&mut self) {
        let Some(spec) = self.spec.as_mut() else {
            return;
        };
        hide(spec.csi.as_mut().and_then(|c| c.volume_attributes.as_mut()));
        hide(spec.flex_volume.as_mut().and_then(|f| f.options.as_mut()));
        mask_list(spec.mount_options.as_mut(), HIDDEN);
    }
    fn messages_mut(&mut self) -> Vec<&mut String> {
        let status = self.status.iter_mut();
        status.filter_map(|s| s.message.as_mut()).collect()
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
    fn messages_mut(&mut self) -> Vec<&mut String> {
        condition_messages!(self).collect()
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
    fn messages_mut(&mut self) -> Vec<&mut String> {
        condition_messages!(self).collect()
    }
}

impl Shown for DaemonSet {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        self.spec.template.spec.as_mut()
    }
    fn inner_metas_mut(&mut self) -> Vec<&mut ObjectMeta> {
        self.spec.template.metadata.iter_mut().collect()
    }
    fn messages_mut(&mut self) -> Vec<&mut String> {
        condition_messages!(self).collect()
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
    fn messages_mut(&mut self) -> Vec<&mut String> {
        condition_messages!(self).collect()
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
// What the YAML view may show of an object. Unless `reveal`, the values `mask_values` hides, the
// address queries and commands in `messages_mut` and the hidden annotations never reach the text (security.md).
pub fn shown<K: Shown>(obj: &K, reveal: bool) -> K {
    let mut obj = obj.clone();
    obj.meta_mut().managed_fields = None;
    if !reveal {
        let all = K::HIDES_ANNOTATIONS || is_made_from_gateway(obj.meta());
        hide_annotations(obj.meta_mut(), all);
        let inner = obj.inner_metas_mut().into_iter();
        inner.for_each(|m| hide_annotations(m, all));
        obj.mask_values();
        for message in obj.messages_mut() {
            *message = hide_in_message(message, HIDDEN);
        }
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

#[derive(PartialEq)]
pub struct YamlLine {
    pub text: String,
    // The whole line's size in bytes, when `text` is only its start.
    pub cut_from: Option<usize>,
}

impl YamlLine {
    pub fn of(raw: &str) -> Self {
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
