use std::collections::BTreeSet;

use k8s_openapi::api::core::v1::{
    ConfigMapVolumeSource, EnvFromSource, EnvVar, PersistentVolumeClaimVolumeSource, Pod, PodSpec,
    Volume,
};

// The longest name an object can have; the API server takes a longer one in a pod, which then
// names nothing.
const MAX_NAME: usize = 253;

#[derive(Clone, Copy)]
pub enum Used<'a> {
    ConfigMap(&'a str),
    Claim(&'a str),
}

// --- START FEATURE: used-by ---
// The ConfigMaps and claims a pod uses, each once, as volumes that hold that name and nothing
// else: no value, key, path, volume name or Secret name may reach the store.
pub fn used_volumes(pod: &Pod) -> Vec<Volume> {
    let Some(spec) = pod.spec.as_ref() else {
        return Vec::new();
    };
    let pod_name = pod.metadata.name.as_deref().unwrap_or_default();
    let config_maps = config_maps(spec).into_iter().map(|name| Volume {
        config_map: Some(ConfigMapVolumeSource {
            name: name.to_owned(),
            ..ConfigMapVolumeSource::default()
        }),
        ..Volume::default()
    });
    let claims = claims(spec, pod_name).into_iter().map(|name| Volume {
        persistent_volume_claim: Some(PersistentVolumeClaimVolumeSource {
            claim_name: name,
            ..PersistentVolumeClaimVolumeSource::default()
        }),
        ..Volume::default()
    });
    config_maps.chain(claims).collect()
}

fn is_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len())
}

fn config_maps(spec: &PodSpec) -> BTreeSet<&str> {
    let volumes = spec.volumes.iter().flatten();
    let mounted = volumes.flat_map(|v| {
        let whole = v.config_map.as_ref().map(|c| c.name.as_str());
        let sources = v.projected.iter().flat_map(|p| p.sources.iter().flatten());
        whole
            .into_iter()
            .chain(sources.filter_map(|s| Some(s.config_map.as_ref()?.name.as_str())))
    });
    let inits = spec.init_containers.iter().flatten();
    let containers = spec.containers.iter().chain(inits);
    let debuggers = spec.ephemeral_containers.iter().flatten();
    let read = containers
        .flat_map(|c| env_config_maps(c.env.as_deref(), c.env_from.as_deref()))
        .chain(debuggers.flat_map(|c| env_config_maps(c.env.as_deref(), c.env_from.as_deref())));
    mounted.chain(read).filter(|n| is_name(n)).collect()
}

fn env_config_maps<'a>(
    env: Option<&'a [EnvVar]>,
    from: Option<&'a [EnvFromSource]>,
) -> impl Iterator<Item = &'a str> {
    let one = |e: &'a EnvVar| {
        let key = e.value_from.as_ref()?.config_map_key_ref.as_ref()?;
        Some(key.name.as_str())
    };
    let all = |f: &'a EnvFromSource| Some(f.config_map_ref.as_ref()?.name.as_str());
    let env = env.unwrap_or_default().iter().filter_map(one);
    env.chain(from.unwrap_or_default().iter().filter_map(all))
}

// Kubernetes names the claim it makes for a generic ephemeral volume `<pod>-<volume>`.
fn claims(spec: &PodSpec, pod_name: &str) -> BTreeSet<String> {
    let name = |v: &Volume| match &v.persistent_volume_claim {
        Some(claim) => Some(claim.claim_name.clone()),
        None => v
            .ephemeral
            .as_ref()
            .map(|_| format!("{pod_name}-{}", v.name)),
    };
    let volumes = spec.volumes.iter().flatten();
    volumes.filter_map(name).filter(|n| is_name(n)).collect()
}

// `pods` come from the store, so their volumes are those of `used_volumes`.
pub fn pods_using<'a>(used: Used, namespace: &str, pods: &'a [Pod]) -> Vec<&'a Pod> {
    let is_it = |v: &Volume| match used {
        Used::ConfigMap(name) => v.config_map.as_ref().is_some_and(|c| c.name == name),
        Used::Claim(name) => {
            let claim = v.persistent_volume_claim.as_ref();
            claim.is_some_and(|c| c.claim_name == name)
        }
    };
    let uses = |p: &&Pod| {
        let spec = p.spec.as_ref();
        p.metadata.namespace.as_deref() == Some(namespace)
            && spec.is_some_and(|s| s.volumes.iter().flatten().any(is_it))
    };
    pods.iter().filter(uses).collect()
}
// --- END FEATURE: used-by ---

#[cfg(test)]
mod tests {
    use k8s_openapi::serde_json::{Value, from_value, json, to_string, to_value};

    use super::super::slim;
    use super::*;

    fn pod(spec: &Value) -> Pod {
        from_value(json!({"metadata": {"name": "web-0", "namespace": "lab"}, "spec": spec}))
            .unwrap()
    }

    // The volumes the store keeps of a pod with this spec.
    fn kept(spec: &Value) -> Value {
        to_value(slim(&pod(spec)).spec.unwrap().volumes).unwrap()
    }

    fn volumes(list: &Value) -> Value {
        json!({"containers": [{"name": "c"}], "volumes": list})
    }

    fn uses(spec: &Value, used: Used, namespace: &str) -> bool {
        !pods_using(used, namespace, &[slim(&pod(spec))]).is_empty()
    }

    #[test]
    fn each_way_to_use_a_config_map_is_found_by_name_and_namespace() {
        let from =
            json!([{"secretRef": {"name": "s"}}, {"prefix": "P", "configMapRef": {"name": "app"}}]);
        let key = json!([{"name": "A", "value": "x"},
            {"name": "B", "valueFrom": {"configMapKeyRef": {"name": "app", "key": "k"}}}]);
        let mut ways = vec![
            (
                "volume",
                volumes(&json!([{"name": "v", "configMap": {"name": "app"}}])),
            ),
            (
                "projected",
                volumes(&json!([{"name": "v", "projected": {"sources": [
                    {"secret": {"name": "s"}}, {"configMap": {"name": "app"}}]}}])),
            ),
        ];
        for (field, list) in [("envFrom", &from), ("env", &key)] {
            let user = json!([{"name": "c", field: list}]);
            let plain = json!([{"name": "c"}]);
            ways.extend([
                (field, json!({"containers": user})),
                (field, json!({"containers": plain, "initContainers": user})),
                (
                    field,
                    json!({"containers": plain, "ephemeralContainers": user}),
                ),
            ]);
        }
        for (way, spec) in &ways {
            assert!(uses(spec, Used::ConfigMap("app"), "lab"), "{way}: {spec}");
            assert!(!uses(spec, Used::ConfigMap("app"), "shop"), "{way}");
            assert!(!uses(spec, Used::ConfigMap("ap"), "lab"), "{way}");
            assert!(!uses(spec, Used::ConfigMap("s"), "lab"), "{way}: a Secret");
            assert!(!uses(spec, Used::Claim("app"), "lab"), "{way}: a claim");
        }
    }

    #[test]
    fn a_claim_is_found_by_its_name_and_a_generic_ephemeral_one_by_pod_and_volume() {
        let spec = volumes(&json!([
            {"name": "v", "persistentVolumeClaim": {"claimName": "data", "readOnly": true}},
            {"name": "tmp", "ephemeral": {"volumeClaimTemplate": {"spec": {}}}}]));
        for name in ["data", "web-0-tmp"] {
            assert!(uses(&spec, Used::Claim(name), "lab"), "{name}");
            assert!(!uses(&spec, Used::Claim(name), "shop"), "{name}");
            assert!(!uses(&spec, Used::ConfigMap(name), "lab"), "{name}");
        }
        assert!(!uses(&spec, Used::Claim("tmp"), "lab"));
        assert!(!uses(&spec, Used::Claim("v"), "lab"));
    }

    #[test]
    fn each_name_is_kept_once_and_nothing_that_cannot_be_a_name() {
        let long = "x".repeat(254);
        let spec = json!({
            "containers": [{"name": "c", "envFrom": [{"configMapRef": {"name": "app"}},
                {"configMapRef": {"name": long}}, {"configMapRef": {}}]}],
            "volumes": [
                {"name": "a", "configMap": {"name": "app", "items": [{"key": "k", "path": "p"}]}},
                {"name": "b", "persistentVolumeClaim": {"claimName": "data"}},
                {"name": "c", "persistentVolumeClaim": {"claimName": "data"}},
                {"name": "d", "emptyDir": {}}]
        });
        let want = json!([{"name": "", "emptyDir": {}},
            {"name": "", "configMap": {"name": "app"}},
            {"name": "", "persistentVolumeClaim": {"claimName": "data"}}]);
        assert_eq!(kept(&spec), want);
        assert_eq!(kept(&json!({"containers": []})), Value::Null);
    }

    #[test]
    fn the_store_holds_no_value_key_path_volume_name_or_secret_name() {
        const SECRET: &str = "dummy-value-k8rs";
        let container = json!([{"name": "c",
            "env": [{"name": "A", "value": SECRET},
                {"name": SECRET, "valueFrom": {"configMapKeyRef": {"name": "app", "key": SECRET}}},
                {"name": "C", "valueFrom": {"secretKeyRef": {"name": SECRET, "key": SECRET}}}],
            "envFrom": [{"prefix": SECRET, "configMapRef": {"name": "app"}},
                {"secretRef": {"name": SECRET}}],
            "volumeMounts": [{"name": SECRET, "mountPath": SECRET, "subPath": SECRET}]}]);
        let items = json!([{"key": SECRET, "path": SECRET}]);
        let spec = json!({
            "containers": container, "initContainers": container, "ephemeralContainers": container,
            "volumes": [
                {"name": SECRET, "configMap": {"name": "app", "items": items}},
                {"name": SECRET, "secret": {"secretName": SECRET, "items": items}},
                {"name": SECRET, "persistentVolumeClaim": {"claimName": "data"}},
                {"name": SECRET, "emptyDir": {}},
                {"name": SECRET, "projected": {"sources": [{"secret": {"name": SECRET}},
                    {"configMap": {"name": "app", "items": items}}]}},
                {"name": SECRET, "csi": {"driver": "d", "volumeAttributes": {"password": SECRET}}}]
        });
        let kept = to_string(&slim(&pod(&spec))).unwrap();
        assert!(
            kept.contains("\"app\"") && kept.contains("\"data\""),
            "{kept}"
        );
        assert!(!kept.contains(SECRET), "{kept}");
    }
}
