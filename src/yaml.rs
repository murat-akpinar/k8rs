use anyhow::{Context, Result};
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler;
use k8s_openapi::api::batch::v1::{CronJob, Job};
use k8s_openapi::api::core::v1::{
    Node, PersistentVolume, PersistentVolumeClaim, Pod, PodSpec, Service,
};
use k8s_openapi::api::networking::v1::{Ingress, IngressClass, NetworkPolicy};
use k8s_openapi::api::storage::v1::StorageClass;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::serde::Serialize;
use kube::Resource;

use crate::describe::{LAST_APPLIED, mask_env_with};
use crate::k8s::cut_line;

pub const HIDDEN: &str = "<hidden · v reveals>";

pub trait Shown: Resource + Serialize + Clone + PartialEq {
    fn pod_spec_mut(&mut self) -> Option<&mut PodSpec> {
        None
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
impl Shown for PersistentVolume {}
impl Shown for StorageClass {}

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
// What the YAML view may show of an object. Unless `reveal`, env values and the last-applied
// annotation (a copy of the whole spec, env included) never reach the text (security.md).
pub fn shown<K: Shown>(obj: &K, reveal: bool) -> K {
    let mut obj = obj.clone();
    let meta = obj.meta_mut();
    meta.managed_fields = None;
    if !reveal {
        if let Some(notes) = meta.annotations.as_mut() {
            notes.remove(LAST_APPLIED);
            if notes.is_empty() {
                meta.annotations = None;
            }
        }
        obj.pod_spec_mut()
            .into_iter()
            .for_each(|spec| mask_env_with(spec, HIDDEN));
    }
    obj
}
// --- END FEATURE: yaml-shown ---

pub fn to_yaml<K: Serialize>(obj: &K) -> Result<String> {
    serde_saphyr::to_string(obj).context("could not write the object as YAML")
}

// The finished text of the view and whether a reveal would change it. It is built where the
// watch delivers the object, so a hidden view never holds a value it hides.
// No Debug: revealed, the lines hold env values.
pub struct YamlDoc {
    pub lines: Vec<String>,
    pub hidden: bool,
}

pub fn yaml_doc<K: Shown, const REVEAL: bool>(obj: &K) -> YamlDoc {
    let hidden = shown(obj, false) != shown(obj, true);
    let text = to_yaml(&shown(obj, REVEAL)).unwrap_or_else(|e| format!("× {e}"));
    YamlDoc {
        lines: text.lines().map(cut_line).collect(),
        hidden,
    }
}

#[cfg(test)]
mod tests;
