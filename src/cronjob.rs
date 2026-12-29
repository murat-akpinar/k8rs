use k8s_openapi::serde_json::Value;

use crate::k8s::bounded;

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

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde_json::json;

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
}
