use k8s_openapi::jiff::Timestamp;
use k8s_openapi::serde_json::{Value, json};
use kube::api::DynamicObject;

use crate::k8s::bounded;
use crate::ops::object_label;

// --- START FEATURE: cronjob-text ---
// What suspending or resuming this CronJob does, for the dialog that asks; the error is why it
// would do nothing. `cronjob` is the object without its metadata.
pub fn suspending(name: &str, suspend: bool, cronjob: &Value) -> Result<String, String> {
    let suspended = cronjob.pointer("/spec/suspend") == Some(&Value::Bool(true));
    match (suspend, suspended) {
        (true, true) => Err(format!("{name} is already suspended.")),
        (false, false) => Err(format!("{name} is not suspended.")),
        (true, false) => Ok(format!(
            "{name} starts no new Jobs until it is resumed. Jobs that are running go on."
        )),
        (false, true) => Ok(format!(
            "{name} starts Jobs by its schedule again: {}.",
            schedule(cronjob)
        )),
    }
}

fn schedule(cronjob: &Value) -> String {
    let text = |path| cronjob.pointer(path).and_then(Value::as_str).map(bounded);
    let schedule = text("/spec/schedule").unwrap_or_default();
    match text("/spec/timeZone") {
        Some(zone) => format!("{schedule}, in {zone}"),
        None => schedule,
    }
}
// --- END FEATURE: cronjob-text ---

// --- START FEATURE: cronjob-run ---
// The Job that `kubectl create job --from=cronjob/…` makes. The template can hold secret values:
// they go into the body only, never into what is told, logged or printed.
#[derive(Clone, Debug, PartialEq)]
pub struct JobRun {
    pub name: String,
    // Of the CronJob when it was read: another one may have another template.
    pub generation: Option<i64>,
    pub warnings: Vec<String>,
}

// The longest name Kubernetes takes for a Job.
const JOB_NAME_MAX: usize = 63;
const INSTANTIATE: &str = "cronjob.kubernetes.io/instantiate";

pub fn job_name(cronjob: &str, now: Timestamp) -> String {
    let end = format!("-manual-{}", now.strftime("%H%M%S"));
    let start: String = cronjob.chars().take(JOB_NAME_MAX - end.len()).collect();
    format!("{}{end}", start.trim_end_matches(['-', '.']))
}

// From the raw object, so a field k8rs does not know stays.
pub fn job_body(cronjob: &DynamicObject, name: &str) -> Result<Value, String> {
    let template = cronjob.data.pointer("/spec/jobTemplate");
    let spec = template.and_then(|t| t.get("spec"));
    let Some(spec) = spec.filter(|spec| spec.is_object()) else {
        return Err(format!(
            "{} has no template for a Job, so nothing was started.",
            label(cronjob)
        ));
    };
    let of_template = |key| template.and_then(|t| t.get("metadata")?.get(key)?.as_object());
    let mut annotations = of_template("annotations").cloned().unwrap_or_default();
    annotations.insert(INSTANTIATE.into(), "manual".into());
    let owner = &cronjob.metadata;
    let mut body = json!({
        "apiVersion": "batch/v1",
        "kind": "Job",
        "metadata": {
            "name": name,
            "namespace": owner.namespace,
            "annotations": annotations,
            "ownerReferences": [{
                "apiVersion": "batch/v1",
                "kind": "CronJob",
                "name": owner.name,
                "uid": owner.uid,
                "controller": true,
            }],
        },
        "spec": spec,
    });
    if let Some(labels) = of_template("labels") {
        body["metadata"]["labels"] = labels.clone().into();
    }
    Ok(body)
}

pub fn running_now(cronjob: &DynamicObject, now: Timestamp) -> JobRun {
    let name = label(cronjob);
    let no_pods = template_suspended(cronjob);
    let active = cronjob.data.pointer("/status/active");
    let active = active.and_then(Value::as_array).map_or(0, Vec::len);
    // Not that only this Job runs: `status.active` has none of those that were started by hand.
    let suspended = is_true(cronjob, "/spec/suspend")
        .then(|| format!("{name} is suspended and stays so: its schedule starts no Jobs."));
    let beside = match active {
        _ if no_pods => None,
        0 => None,
        1 => Some(format!(
            "A Job of {name} is running now. This one runs beside it."
        )),
        n => Some(format!(
            "{n} Jobs of {name} are running now. This one runs beside them."
        )),
    };
    let no_pods = no_pods.then(|| {
        "The template says suspend, so the Job starts no pods until it is resumed.".to_owned()
    });
    JobRun {
        name: job_name(cronjob.metadata.name.as_deref().unwrap_or_default(), now),
        generation: cronjob.metadata.generation,
        warnings: suspended.into_iter().chain(beside).chain(no_pods).collect(),
    }
}

pub fn creating(name: &str, job: &str, cronjob: &DynamicObject) -> String {
    let creates = format!("Kubernetes creates the Job {job} from the template of {name}.");
    match template_suspended(cronjob) {
        true => creates,
        false => format!("{creates} It starts right away."),
    }
}

fn template_suspended(cronjob: &DynamicObject) -> bool {
    is_true(cronjob, "/spec/jobTemplate/spec/suspend")
}

fn is_true(cronjob: &DynamicObject, path: &str) -> bool {
    cronjob.data.pointer(path) == Some(&Value::Bool(true))
}

fn label(cronjob: &DynamicObject) -> String {
    let meta = &cronjob.metadata;
    object_label(
        meta.namespace.as_deref().unwrap_or_default(),
        meta.name.as_deref().unwrap_or_default(),
    )
}
// --- END FEATURE: cronjob-run ---

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde_json::{from_str, from_value};

    fn cronjob(suspend: Value, zone: Value) -> Value {
        json!({"spec": {"schedule": "* * * * *", "suspend": suspend, "timeZone": zone}})
    }

    #[test]
    fn a_suspension_says_that_no_new_job_starts_and_running_ones_go_on() {
        let says = "lab/tick starts no new Jobs until it is resumed. Jobs that are running go on.";
        for now in [json!(false), Value::Null] {
            let told = suspending("lab/tick", true, &cronjob(now, Value::Null));
            assert_eq!(told.as_deref(), Ok(says));
        }
        assert_eq!(
            suspending("lab/tick", true, &json!({})).as_deref(),
            Ok(says)
        );
    }

    #[test]
    fn a_resumption_names_the_schedule_and_its_time_zone() {
        for (zone, says) in [
            (
                Value::Null,
                "lab/tick starts Jobs by its schedule again: * * * * *.",
            ),
            (
                json!("Europe/Berlin"),
                "lab/tick starts Jobs by its schedule again: * * * * *, in Europe/Berlin.",
            ),
        ] {
            let told = suspending("lab/tick", false, &cronjob(json!(true), zone));
            assert_eq!(told.as_deref(), Ok(says));
        }
    }

    #[test]
    fn what_is_so_already_is_refused() {
        let already = suspending("lab/tick", true, &cronjob(json!(true), Value::Null));
        assert_eq!(already, Err("lab/tick is already suspended.".into()));
        for now in [json!(false), Value::Null] {
            let running = suspending("lab/tick", false, &cronjob(now, Value::Null));
            assert_eq!(running, Err("lab/tick is not suspended.".into()));
        }
    }

    #[test]
    fn a_schedule_and_a_zone_are_cleaned_and_cut() {
        let long = "z".repeat(10_000);
        let object = json!({"spec": {"schedule": "*\u{1b}[2J * * * *", "suspend": true,
            "timeZone": long}});
        let told = suspending("lab/tick", false, &object).unwrap();
        assert!(told.contains("again: *[2J * * * *, in zzz"), "{told}");
        assert!(told.chars().count() < 500, "{}", told.len());
    }

    fn read(object: Value) -> DynamicObject {
        from_value(object).unwrap()
    }

    // A CronJob lab/tick with these fields beside its template.
    fn tick(suspend: bool, template: Value, status: Value) -> DynamicObject {
        read(json!({
            "apiVersion": "batch/v1", "kind": "CronJob",
            "metadata": {"name": "tick", "namespace": "lab", "uid": "u-1", "generation": 4},
            "spec": {"schedule": "* * * * *", "suspend": suspend, "jobTemplate": template},
            "status": status}))
    }

    fn at(time: &str) -> Timestamp {
        format!("2026-12-30T{time}Z").parse().unwrap()
    }

    #[test]
    fn a_job_is_named_after_its_cronjob_and_the_second() {
        let long = "a".repeat(52);
        let cut_at_a_dash = format!("{}-bcd", "a".repeat(48));
        let cut_at_a_dot = format!("{}.-bcd", "a".repeat(47));
        for (cronjob, time, wanted) in [
            ("tick", "10:15:03", "tick-manual-101503".to_owned()),
            ("tick", "10:15:04", "tick-manual-101504".to_owned()),
            ("tick", "00:00:00", "tick-manual-000000".to_owned()),
            (
                &long,
                "10:15:03",
                format!("{}-manual-101503", "a".repeat(49)),
            ),
            (
                &cut_at_a_dash,
                "10:15:03",
                format!("{}-manual-101503", "a".repeat(48)),
            ),
            (
                &cut_at_a_dot,
                "10:15:03",
                format!("{}-manual-101503", "a".repeat(47)),
            ),
        ] {
            let name = job_name(cronjob, at(time));
            assert_eq!(name, wanted);
            assert!(name.len() <= 63, "{name}");
        }
    }

    // `kubectl create job tick-manual-101503 --from=cronjob/tick -n lab --dry-run=client -o yaml`.
    #[test]
    fn the_job_is_the_one_kubectl_makes() {
        let cronjob = include_str!("../tests/fixtures/cronjobs/tick.json");
        let mut cronjob: DynamicObject = from_str(cronjob).unwrap();
        let wanted = include_str!("../tests/fixtures/cronjobs/tick-job.yaml");
        let mut wanted: Value = serde_saphyr::from_str(wanted).unwrap();
        // The CronJob was made anew between the two captures.
        let uid = &wanted["metadata"]["ownerReferences"][0]["uid"];
        cronjob.metadata.uid = uid.as_str().map(Into::into);
        // The one field kubectl prints empty.
        assert_eq!(
            wanted.as_object_mut().unwrap().remove("status"),
            Some(json!({}))
        );
        assert_eq!(job_body(&cronjob, "tick-manual-101503"), Ok(wanted));
    }

    #[test]
    fn labels_annotations_and_unknown_fields_of_the_template_are_in_the_job() {
        let template = json!({
            "metadata": {"labels": {"app": "tick"}, "annotations": {"team": "ops"}},
            "spec": {"notKnownYet": {"a": [1, null]}, "template": {}}});
        let job = job_body(&tick(false, template, json!({})), "j").unwrap();
        assert_eq!(job["metadata"]["labels"], json!({"app": "tick"}));
        let annotations = json!({"team": "ops", "cronjob.kubernetes.io/instantiate": "manual"});
        assert_eq!(job["metadata"]["annotations"], annotations);
        assert_eq!(job["spec"]["notKnownYet"], json!({"a": [1, null]}));
    }

    #[test]
    fn a_cronjob_without_a_template_gives_no_job() {
        let says = "lab/tick has no template for a Job, so nothing was started.";
        for template in [json!({}), Value::Null, json!({"spec": "x"})] {
            let job = job_body(&tick(false, template, json!({})), "j");
            assert_eq!(job, Err(says.to_owned()));
        }
    }

    #[test]
    fn a_run_says_what_the_user_has_to_know_before_it() {
        let template = json!({"spec": {}});
        let stopped = json!({"spec": {"suspend": true}});
        let active = |n: usize| json!({"active": vec![json!({"name": "tick-1"}); n]});
        let stays = "lab/tick is suspended and stays so: its schedule starts no Jobs.";
        let beside = "A Job of lab/tick is running now. This one runs beside it.";
        let three = "3 Jobs of lab/tick are running now. This one runs beside them.";
        let no_pods = "The template says suspend, so the Job starts no pods until it is resumed.";
        for (cronjob, wanted) in [
            (tick(false, template.clone(), json!({})), vec![]),
            (tick(false, template.clone(), active(0)), vec![]),
            (tick(true, template.clone(), json!({})), vec![stays]),
            (tick(false, template.clone(), active(1)), vec![beside]),
            (tick(true, template, active(3)), vec![stays, three]),
            (tick(false, stopped.clone(), active(1)), vec![no_pods]),
            (tick(true, stopped, active(1)), vec![stays, no_pods]),
        ] {
            let run = running_now(&cronjob, at("10:15:03"));
            assert_eq!(run.warnings, wanted);
            assert_eq!(
                (run.name.as_str(), run.generation),
                ("tick-manual-101503", Some(4))
            );
        }
    }

    #[test]
    fn a_job_starts_right_away_unless_its_template_is_suspended() {
        let says = "Kubernetes creates the Job lab/j from the template of lab/tick.";
        for (template, wanted) in [
            (json!({"spec": {}}), format!("{says} It starts right away.")),
            (
                json!({"spec": {"suspend": false}}),
                format!("{says} It starts right away."),
            ),
            (json!({"spec": {"suspend": true}}), says.to_owned()),
        ] {
            let cronjob = tick(false, template, json!({}));
            assert_eq!(creating("lab/tick", "lab/j", &cronjob), wanted);
        }
    }
}
