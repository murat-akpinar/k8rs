use k8s_openapi::api::batch::v1::{CronJob, Job, JobCondition, JobStatus};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use k8s_openapi::jiff::Timestamp;
use kube::core::Selector;

use super::kinds::{KindRow, Mark};
use super::label_filter::usable_selector;
use super::summary::{self, Summary};
use super::workloads::{Identity, identity};
use super::{bounded, bounded_message, cut_text};
use crate::ui::format_age;

const NONE: &str = "<none>";

// kubectl v1.37.0 printers.go `printJob`: a condition counts only when its status is True.
const STATUS_ORDER: [&str; 2] = ["Complete", "Failed"];
const LATE_STATUS_ORDER: [&str; 3] = ["Suspended", "FailureTarget", "SuccessCriteriaMet"];

fn holds(conditions: &[JobCondition], kind: &str) -> bool {
    conditions
        .iter()
        .find(|c| c.type_ == kind)
        .is_some_and(|c| c.status == "True")
}

fn job_status(job: &Job) -> &'static str {
    let conditions = job
        .status
        .as_ref()
        .and_then(|s| s.conditions.as_deref())
        .unwrap_or_default();
    let first = |names: &[&'static str]| names.iter().copied().find(|n| holds(conditions, n));
    first(&STATUS_ORDER)
        .or_else(|| {
            job.metadata
                .deletion_timestamp
                .is_some()
                .then_some("Terminating")
        })
        .or_else(|| first(&LATE_STATUS_ORDER))
        .unwrap_or("Running")
}

// The Problems rule reads the identity and the conditions; the pod template and the counters stay behind.
pub fn slim_job(job: &Job) -> Job {
    let meta = &job.metadata;
    let conditions = job.status.as_ref().and_then(|s| s.conditions.clone());
    let cut = |c: JobCondition| JobCondition {
        message: c.message.as_deref().map(|m| bounded_message(Some(m))),
        reason: c.reason.as_deref().map(bounded),
        ..c
    };
    Job {
        metadata: ObjectMeta {
            name: meta.name.clone(),
            namespace: meta.namespace.clone(),
            uid: meta.uid.clone(),
            ..ObjectMeta::default()
        },
        status: Some(JobStatus {
            conditions: conditions.map(|c| c.into_iter().map(cut).collect()),
            ..JobStatus::default()
        }),
        spec: None,
    }
}

// `succeeded/completions`; without `completions`, `succeeded/1` or `succeeded/1 of <parallelism>`.
fn completions_text(job: &Job) -> String {
    let succeeded = job.status.as_ref().and_then(|s| s.succeeded).unwrap_or(0);
    let spec = job.spec.as_ref();
    match spec.and_then(|s| s.completions) {
        Some(wanted) => format!("{succeeded}/{wanted}"),
        None => match spec.and_then(|s| s.parallelism).unwrap_or(0) {
            n if n > 1 => format!("{succeeded}/1 of {n}"),
            _ => format!("{succeeded}/1"),
        },
    }
}

// --- START FEATURE: job-row ---
#[derive(Debug, PartialEq)]
pub struct JobRow {
    id: Identity,
    pub status: &'static str,
    pub completions: String,
    started: Option<Timestamp>,
    finished: Option<Timestamp>,
}

impl KindRow for JobRow {
    type Obj = Job;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "STATUS",
        "COMPLETIONS",
        "DURATION",
        "AGE",
    ];

    fn from_obj(obj: &Job) -> Self {
        let status = obj.status.as_ref();
        Self {
            id: identity(&obj.metadata),
            status: job_status(obj),
            completions: completions_text(obj),
            started: status.and_then(|s| s.start_time.as_ref()).map(|t| t.0),
            finished: status.and_then(|s| s.completion_time.as_ref()).map(|t| t.0),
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
        let duration = match (self.started, self.finished) {
            (Some(start), Some(end)) => format_age(start, end),
            _ => String::new(),
        };
        vec![self.status.into(), self.completions.clone(), duration]
    }
    // Without a completion time kubectl counts on, even for a Failed Job.
    fn ages(&self) -> Vec<(&'static str, Timestamp)> {
        match (self.started, self.finished) {
            (Some(start), None) => vec![("DURATION", start)],
            _ => Vec::new(),
        }
    }
    fn mark(&self) -> Mark {
        match self.status {
            "Complete" => Mark::Ok,
            "Failed" => Mark::Error,
            _ => Mark::Warn,
        }
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::job(obj, self)
    }
    fn pods(&self, obj: &Self::Obj) -> Option<Selector> {
        usable_selector(obj.spec.as_ref()?.selector.as_ref()?)
    }
}
// --- END FEATURE: job-row ---

// kubectl prints `True`, `False` or `<unset>` for a pointer to a bool.
fn bool_text(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "True",
        Some(false) => "False",
        None => "<unset>",
    }
}

// --- START FEATURE: cronjob-row ---
#[derive(Debug, PartialEq)]
pub struct CronJobRow {
    id: Identity,
    pub schedule: String,
    pub timezone: String,
    pub suspend: &'static str,
    pub active: usize,
    last_schedule: Option<Timestamp>,
}

impl KindRow for CronJobRow {
    type Obj = CronJob;
    const COLUMNS: &'static [&'static str] = &[
        "NAMESPACE",
        "NAME",
        "SCHEDULE",
        "TIMEZONE",
        "SUSPEND",
        "ACTIVE",
        "LAST SCHEDULE",
        "AGE",
    ];

    fn from_obj(obj: &CronJob) -> Self {
        let spec = &obj.spec;
        let status = obj.status.as_ref();
        Self {
            id: identity(&obj.metadata),
            schedule: cut_text(&spec.schedule),
            timezone: spec
                .time_zone
                .as_deref()
                .map_or_else(|| NONE.into(), bounded),
            suspend: bool_text(spec.suspend),
            active: status.and_then(|s| s.active.as_ref()).map_or(0, Vec::len),
            last_schedule: status
                .and_then(|s| s.last_schedule_time.as_ref())
                .map(|t| t.0),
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
            self.schedule.clone(),
            self.timezone.clone(),
            self.suspend.into(),
            self.active.to_string(),
            NONE.into(),
        ]
    }
    fn ages(&self) -> Vec<(&'static str, Timestamp)> {
        self.last_schedule
            .map(|t| ("LAST SCHEDULE", t))
            .into_iter()
            .collect()
    }
    fn mark(&self) -> Mark {
        match (self.suspend, self.last_schedule) {
            ("True", _) => Mark::Warn,
            (_, Some(_)) => Mark::Ok,
            _ => Mark::None,
        }
    }
    fn summary(&self, obj: &Self::Obj) -> Summary {
        summary::cronjob(obj, self)
    }
    fn suspended(&self) -> Option<bool> {
        Some(self.suspend == "True")
    }
}
// --- END FEATURE: cronjob-row ---

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k8s::kinds::{row_of, table_row};
    use k8s_openapi::serde_json::{self, from_value, json};

    fn fixture<T: k8s_openapi::serde::de::DeserializeOwned>(dir: &str, name: &str) -> (T, String) {
        let base = format!("{}/tests/fixtures/{dir}/{name}", env!("CARGO_MANIFEST_DIR"));
        let read = |ext| std::fs::read_to_string(format!("{base}.{ext}")).unwrap();
        (serde_json::from_str(&read("json")).unwrap(), read("txt"))
    }

    #[test]
    fn slim_job_bounds_the_reason_as_well_as_the_message() {
        let job: Job = from_value(json!({"metadata": {"name": "j"}, "status": {"conditions": [
            {"type": "Failed", "status": "True", "reason": "R".repeat(100_000)}]}}))
        .unwrap();
        let slim = slim_job(&job);
        let kept = slim.status.unwrap().conditions.unwrap();
        assert!(kept[0].reason.as_deref().unwrap().len() < 1000);
    }

    // The words of the captured `kubectl get --no-headers` line between NAME and AGE.
    fn kubectl_middle(line: &str) -> String {
        let words: Vec<_> = line.split_whitespace().collect();
        words[1..words.len() - 1].join(" ")
    }

    fn job(value: serde_json::Value) -> Job {
        from_value(value).unwrap()
    }

    #[test]
    fn a_complete_job_equals_the_captured_kubectl_line() {
        let (obj, line): (Job, _) = fixture("jobs", "migrate");
        let row = table_row(&JobRow::from_obj(&obj));
        assert_eq!(row.cells.join(" "), kubectl_middle(&line));
        assert_eq!(
            (row.namespace.as_deref(), row.name.as_str()),
            (Some("shop"), "migrate")
        );
        assert!(row.ages.is_empty(), "a finished Job's duration is fixed");
    }

    #[test]
    fn a_failed_job_keeps_counting_its_duration_from_the_start_time() {
        let (obj, line): (Job, _) = fixture("jobs", "broken-job");
        let row = JobRow::from_obj(&obj);
        assert_eq!(&row.cells()[..2], ["Failed", "0/1"]);
        assert_eq!(
            kubectl_middle(&line).split(' ').take(2).collect::<Vec<_>>(),
            ["Failed", "0/1"]
        );
        let start = obj.status.unwrap().start_time.unwrap().0;
        assert_eq!(row.ages(), [("DURATION", start)]);
    }

    #[test]
    fn status_follows_kubectl_order_and_ignores_conditions_that_are_not_true() {
        let with = |conds: serde_json::Value, extra: serde_json::Value| {
            let mut meta = json!({"name": "j"});
            meta.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            job(json!({"metadata": meta, "status": {"conditions": conds}}))
        };
        let c = |t: &str, s: &str| json!({"type": t, "status": s});
        let cases = [
            (
                json!([c("Failed", "True"), c("Complete", "True")]),
                json!({}),
                "Complete",
            ),
            (json!([c("Failed", "False")]), json!({}), "Running"),
            (json!([c("Suspended", "True")]), json!({}), "Suspended"),
            (
                json!([c("Suspended", "True")]),
                json!({"deletionTimestamp": "2026-12-20T10:00:00Z"}),
                "Terminating",
            ),
            (
                json!([c("FailureTarget", "True")]),
                json!({}),
                "FailureTarget",
            ),
            (
                json!([c("SuccessCriteriaMet", "True")]),
                json!({}),
                "SuccessCriteriaMet",
            ),
            (json!([]), json!({}), "Running"),
        ];
        for (conds, extra, want) in cases {
            assert_eq!(JobRow::from_obj(&with(conds, extra)).status, want);
        }
    }

    #[test]
    fn completions_without_a_wanted_count_read_one_or_one_of_parallelism() {
        let text = |spec| completions_text(&job(json!({"metadata": {}, "spec": spec})));
        assert_eq!(text(json!({"completions": 5})), "0/5");
        assert_eq!(text(json!({})), "0/1");
        assert_eq!(text(json!({"parallelism": 1})), "0/1");
        assert_eq!(text(json!({"parallelism": 3})), "0/1 of 3");
        assert_eq!(completions_text(&Job::default()), "0/1");
    }

    #[test]
    fn a_job_that_has_not_started_has_no_duration() {
        let row = JobRow::from_obj(&Job::default());
        assert_eq!(row.cells(), ["Running", "0/1", ""]);
        assert!(row.ages().is_empty());
    }

    #[test]
    fn a_suspended_cronjob_equals_the_captured_kubectl_line() {
        let (obj, line): (CronJob, _) = fixture("cronjobs", "tick");
        let row = table_row(&CronJobRow::from_obj(&obj));
        assert_eq!(row.cells.join(" "), kubectl_middle(&line));
        assert_eq!(row.cells[2], "True");
        assert!(
            row.ages.is_empty(),
            "never scheduled: LAST SCHEDULE stays <none>"
        );
    }

    #[test]
    fn a_cronjob_reads_unset_suspend_zone_actives_and_the_last_schedule() {
        let obj: CronJob = from_value(json!({
            "metadata": {"name": "c", "namespace": "lab"},
            "spec": {"schedule": "0 3 * * *", "timeZone": "Europe/Istanbul", "jobTemplate": {"spec": {"template": {"spec": {"containers": []}}}}},
            "status": {"active": [{"name": "c-1"}, {"name": "c-2"}], "lastScheduleTime": "2026-12-20T03:00:00Z"}
        }))
        .unwrap();
        let row = row_of::<CronJobRow>(&obj);
        assert_eq!(
            row.cells,
            ["0 3 * * *", "Europe/Istanbul", "<unset>", "2", "<none>"]
        );
        assert_eq!(
            row.ages,
            [("LAST SCHEDULE", "2026-12-20T03:00:00Z".parse().unwrap())]
        );
    }

    #[test]
    fn hostile_cronjob_and_job_text_reaches_the_row_stripped_and_cut() {
        let mut cj = CronJob::default();
        cj.metadata.name = Some("t\x1b[2Jick".into());
        cj.spec.schedule = "*\x07 * * * *".into();
        cj.spec.time_zone = Some("z".repeat(10_000));
        let row = row_of::<CronJobRow>(&cj);
        assert_eq!(row.name, "t[2Jick");
        assert_eq!(row.cells[0], "* * * * *");
        assert!(row.cells[1].chars().count() <= 400);
        let mut j = Job::default();
        j.metadata.namespace = Some("la\x1bb".into());
        assert_eq!(row_of::<JobRow>(&j).namespace.as_deref(), Some("lab"));
    }

    #[test]
    fn a_cronjob_row_says_whether_it_is_suspended_and_another_kind_nothing() {
        for (suspend, cell, wanted) in [
            (json!(true), "True", true),
            (json!(false), "False", false),
            (json!(null), "<unset>", false),
        ] {
            let obj: CronJob = from_value(json!({"metadata": {"name": "c"}, "spec": {
                "schedule": "* * * * *", "suspend": suspend, "jobTemplate": {}}}))
            .unwrap();
            let row = row_of::<CronJobRow>(&obj);
            assert_eq!((row.cells[2].as_str(), row.suspended), (cell, Some(wanted)));
        }
        assert_eq!(row_of::<JobRow>(&Job::default()).suspended, None);
    }
}
