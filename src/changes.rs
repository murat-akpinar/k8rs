use std::fmt;

use anyhow::{Context, Result};
use k8s_openapi::api::apps::v1::{DaemonSet, Deployment, StatefulSet};
use k8s_openapi::serde::de::DeserializeOwned;
use k8s_openapi::serde_json::{Value, to_value};

use crate::k8s::bounded;
use crate::ops::{Target, Workload};
use crate::restart::{self, consequence, number, paused, pods};
use crate::scale::scale_consequence;
use crate::yaml::{HIDDEN, Shown, YamlLine, shown, to_yaml};

const CONTEXT: usize = 3;
// ponytail: above this the changed part is shown as all removed, then all added; an algorithm that
// needs no table if a real object ever gets there.
const CELLS_MAX: usize = 4_000_000;
const HIDDEN_CHANGED: &str = "<hidden, changed · v reveals>";
// What the server counts or sets by itself.
const COUNTERS: [&str; 3] = ["managedFields", "resourceVersion", "generation"];

// --- START FEATURE: line-diff ---
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign {
    Same,
    Added,
    Removed,
    // Stands for the unchanged lines that are left out.
    Gap,
}

// No `Debug`: a line may hold a value that is hidden on the screen.
#[derive(PartialEq)]
pub struct DiffLine {
    pub sign: Sign,
    pub text: String,
}

// The longest common subsequence of the lines, between what both begin and end with.
pub fn line_diff(old: &str, new: &str) -> Vec<DiffLine> {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let pairs = old.iter().zip(&new);
    let start = pairs.take_while(|(a, b)| a == b).count();
    let pairs = old[start..].iter().rev().zip(new[start..].iter().rev());
    let end = pairs.take_while(|(a, b)| a == b).count();
    let (was, now) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let lines = |sign, lines: &[&str]| -> Vec<DiffLine> {
        let line = |text: &&str| DiffLine {
            sign,
            text: (*text).to_owned(),
        };
        lines.iter().map(line).collect()
    };
    let changed = match was.len().saturating_mul(now.len()) {
        ..=CELLS_MAX => common(was, now),
        _ => [(Sign::Removed, was), (Sign::Added, now)].to_vec(),
    };
    [(Sign::Same, &old[..start])]
        .into_iter()
        .chain(changed)
        .chain([(Sign::Same, &old[old.len() - end..])])
        .flat_map(|(sign, part)| lines(sign, part))
        .collect()
}

fn common<'a>(old: &'a [&'a str], new: &'a [&'a str]) -> Vec<(Sign, &'a [&'a str])> {
    let width = new.len() + 1;
    // How many lines the rests from `i` and `j` on have in common.
    let mut most = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            most[i * width + j] = if old[i] == new[j] {
                most[(i + 1) * width + j + 1] + 1
            } else {
                most[(i + 1) * width + j].max(most[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut parts = Vec::new();
    while i < old.len() || j < new.len() {
        let removes = j == new.len()
            || (i < old.len() && most[(i + 1) * width + j] >= most[i * width + j + 1]);
        if i < old.len() && j < new.len() && old[i] == new[j] {
            parts.push((Sign::Same, &old[i..=i]));
            (i, j) = (i + 1, j + 1);
        } else if removes {
            parts.push((Sign::Removed, &old[i..=i]));
            i += 1;
        } else {
            parts.push((Sign::Added, &new[j..=j]));
            j += 1;
        }
    }
    parts
}

fn near_changes(all: Vec<DiffLine>) -> Vec<DiffLine> {
    let mut near = vec![false; all.len()];
    for (i, _) in all.iter().enumerate().filter(|(_, l)| l.sign != Sign::Same) {
        let end = (i + CONTEXT + 1).min(all.len());
        near[i.saturating_sub(CONTEXT)..end].fill(true);
    }
    let mut kept: Vec<DiffLine> = Vec::new();
    for (line, near) in all.into_iter().zip(near) {
        if near {
            kept.push(line);
        } else if kept.last().is_none_or(|l| l.sign != Sign::Gap) {
            kept.push(DiffLine {
                sign: Sign::Gap,
                text: String::new(),
            });
        }
    }
    kept
}
// --- END FEATURE: line-diff ---

// --- START FEATURE: edit-changes ---
// What an edit changes, as the user may see it: the values the YAML view hides stay hidden until `v`
// (decision 021), and one that changed says so. No Debug that prints a line.
#[derive(PartialEq)]
pub struct Changes {
    hidden: Vec<ShownLine>,
    revealed: Vec<ShownLine>,
}

#[derive(PartialEq)]
pub struct ShownLine {
    pub sign: Sign,
    pub line: YamlLine,
}

impl fmt::Debug for Changes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Changes")
    }
}

impl Changes {
    // Nothing when nothing changed.
    pub fn of(kind: Workload, old: &Value, new: &Value) -> Result<Option<Self>> {
        let (old, new) = (settings(old), settings(new));
        if old == new {
            return Ok(None);
        }
        let (was, now) = (masked(kind, &old)?, masked(kind, &new)?);
        let (mut marked_was, mut marked_now) = (was.clone(), now.clone());
        mark_changed((&old, &new), &was, &mut marked_now, HIDDEN_CHANGED);
        mark_changed((&new, &old), &now, &mut marked_was, HIDDEN);
        Ok(Some(Self {
            hidden: shown_lines(&marked_was, &marked_now)?,
            revealed: shown_lines(&old, &new)?,
        }))
    }

    pub fn lines(&self, reveal: bool) -> &[ShownLine] {
        if reveal { &self.revealed } else { &self.hidden }
    }

    // Whether a reveal shows more.
    pub fn hides(&self) -> bool {
        self.hidden != self.revealed
    }

    pub fn count(&self, reveal: bool, sign: Sign) -> usize {
        let lines = self.lines(reveal).iter();
        lines.filter(|line| line.sign == sign).count()
    }
}

// The object without what the server and the controllers write into it all the time.
pub fn settings(object: &Value) -> Value {
    let mut object = object.clone();
    object.as_object_mut().map(|fields| fields.remove("status"));
    if let Some(meta) = object.get_mut("metadata").and_then(Value::as_object_mut) {
        meta.retain(|key, _| !COUNTERS.contains(&key.as_str()));
    }
    object
}

fn masked(kind: Workload, object: &Value) -> Result<Value> {
    fn hide<K: Shown + DeserializeOwned>(object: &Value) -> Result<Value> {
        // The reason may repeat a value.
        let typed = K::deserialize(object).ok();
        let typed = typed.context("its hidden values cannot be told from the others")?;
        to_value(shown(&typed, false)).context("could not write the object as JSON")
    }
    match kind {
        Workload::Deployment => hide::<Deployment>(object),
        Workload::StatefulSet => hide::<StatefulSet>(object),
        Workload::DaemonSet => hide::<DaemonSet>(object),
    }
}

// Goes through `new` and what is `shown` of it. `was` is what is shown of `old`: where both look the
// same although they are not, a hidden value changed. A field that is left out, hidden or not known
// to this k8rs, is named with its value hidden.
fn mark_changed((old, new): (&Value, &Value), was: &Value, shown: &mut Value, changed: &str) {
    match (new, shown) {
        (Value::Object(fields), Value::Object(shown)) => {
            for (key, new) in fields {
                let old = old.get(key).unwrap_or(&Value::Null);
                let is_new = old.is_null();
                match shown.get_mut(key) {
                    _ if old == new => {}
                    Some(shown) => {
                        let was = was.get(key).unwrap_or(&Value::Null);
                        mark_changed((old, new), was, shown, changed);
                    }
                    None => {
                        let text = if is_new { HIDDEN } else { changed };
                        shown.insert(key.clone(), text.into());
                    }
                }
            }
        }
        (Value::Array(items), Value::Array(shown)) => {
            for (i, (new, shown)) in items.iter().zip(shown).enumerate() {
                let at = same_item(old, items, i);
                let item = |list: &Value| at.and_then(|at| list.get(at).cloned());
                let (old, was) = (item(old).unwrap_or_default(), item(was).unwrap_or_default());
                if old != *new {
                    mark_changed((&old, new), &was, shown, changed);
                }
            }
        }
        (_, Value::String(text)) if !old.is_null() && was.as_str() == Some(text) => {
            *text = text.replace(HIDDEN, changed);
        }
        _ => {}
    }
}

// Containers, variables and volumes go by their name, whatever stands before them.
// A name may stand there twice; then the second goes with the second.
fn same_item(old: &Value, new: &[Value], at: usize) -> Option<usize> {
    let Some(name) = new[at].get("name") else {
        return Some(at);
    };
    let has_name = |item: &Value| item.get("name") == Some(name);
    let before = new[..at].iter().filter(|item| has_name(item)).count();
    let old = old.as_array()?.iter().enumerate();
    let mut same = old.filter(|(_, item)| has_name(item));
    same.nth(before).map(|(i, _)| i)
}

fn shown_lines(old: &Value, new: &Value) -> Result<Vec<ShownLine>> {
    let lines = near_changes(line_diff(&to_yaml(old)?, &to_yaml(new)?));
    let lines = lines.into_iter().map(|line| ShownLine {
        sign: line.sign,
        line: YamlLine::of(&line.text),
    });
    Ok(lines.collect())
}
// --- END FEATURE: edit-changes ---

// What Kubernetes does with the pods, for the changes that touch them. `new` is the answer to the
// dry-run.
pub fn told(target: &Target, old: &Value, new: &Value) -> Option<String> {
    let (from, to) = (pods(old), pods(new));
    let template = |object: &Value| object.pointer("/spec/template").cloned();
    let name = target.label();
    let mut all = Vec::new();
    // The pods that stop for good are not replaced.
    if template(old) != template(new) && (from == to || to > 0) {
        let how = replaced(target, from, new);
        all.push(format!("The pod template changes. {how}"));
    } else if paused(old) && !paused(new) {
        all.push(format!(
            "The rollout of {name} goes on: what was changed while it was paused reaches the pods now."
        ));
    }
    if template(old) == template(new) && lets_go(target, old, new) {
        all.push(format!(
            "The update strategy changes: pods of {name} that still have an older template are replaced now."
        ));
    }
    let (first, now_first) = (first_pod(old), first_pod(new));
    if first != now_first && from > 0 && to > 0 {
        all.push(format!(
            "The first pod of {name} gets the number {now_first} instead of {first}: pods stop and others start."
        ));
    }
    if from != to {
        let count = |n: i64| i32::try_from(n).unwrap_or(i32::MAX);
        all.push(scale_consequence(
            &bounded(&target.name),
            count(from),
            count(to),
        ));
    }
    (!all.is_empty()).then(|| all.join(" "))
}

// The number of the first pod of a StatefulSet.
pub fn first_pod(object: &Value) -> i64 {
    number(object, "/spec/ordinals/start", 0)
}

fn with_pods(target: &Target, running: i64, new: &Value) -> Value {
    let mut object = new.clone();
    if target.kind.can_scale() {
        object["spec"]["replicas"] = running.into();
    }
    object
}

// Whether Kubernetes replaces pods by itself that it had left alone, other than by a resume.
fn lets_go(target: &Target, old: &Value, new: &Value) -> bool {
    let by_itself = |object: &Value| restart::replaced(target.kind, object);
    !paused(old) && by_itself(&with_pods(target, pods(old), new)) > by_itself(old)
}

fn replaced(target: &Target, running: i64, new: &Value) -> String {
    let name = target.label();
    let object = with_pods(target, running, new);
    match consequence(target, &object) {
        Ok(text) => text
            .trim_end_matches(&format!(" Nothing else about {name} changes."))
            .to_owned(),
        Err(_) => format!(
            "The rollout of {name} is paused, so its pods stay as they are until it is resumed."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::serde_json::{from_str, json};

    const WEB: &str = include_str!("../tests/fixtures/deployments/web.json");

    fn diff(old: &str, new: &str) -> String {
        let lines = line_diff(old, new);
        text_of(lines.iter().map(|l| (l.sign, l.text.as_str())))
    }

    fn text_of<'a>(lines: impl Iterator<Item = (Sign, &'a str)>) -> String {
        let sign = |sign| match sign {
            Sign::Same => " ",
            Sign::Added => "+",
            Sign::Removed => "-",
            Sign::Gap => "~",
        };
        let lines: Vec<String> = lines
            .map(|(s, text)| format!("{}{text}", sign(s)))
            .collect();
        lines.join("|")
    }

    #[test]
    fn a_diff_keeps_what_is_the_same_and_removes_before_it_adds() {
        for (old, new, want) in [
            ("", "", ""),
            ("a\nb", "a\nb", " a| b"),
            ("a\nb\nc", "a\nx\nc", " a|-b|+x| c"),
            ("a\nb", "x\ny", "-a|-b|+x|+y"),
            ("a", "a\nb", " a|+b"),
            ("b", "a\nb", "+a| b"),
            ("a\nb\nc", "c", "-a|-b| c"),
            ("", "a", "+a"),
            ("a", "", "-a"),
            // Both keep `b`, `c` and `d`: the most lines that can stay.
            ("a\nb\nc\nd\nx", "b\nq\nc\nd\ny", "-a| b|+q| c| d|-x|+y"),
            ("a\na\na", "a\na", " a| a|-a"),
        ] {
            assert_eq!(diff(old, new), want, "{old:?} {new:?}");
        }
    }

    #[test]
    fn a_diff_too_large_for_the_table_is_still_right() {
        let old: Vec<String> = (0..3000).map(|i| format!("old {i}")).collect();
        let new: Vec<String> = (0..3000).map(|i| format!("new {i}")).collect();
        let of = |lines: &[String]| format!("same\n{}\nend", lines.join("\n"));
        let lines = line_diff(&of(&old), &of(&new));
        let count = |sign| lines.iter().filter(|l| l.sign == sign).count();
        assert_eq!((count(Sign::Removed), count(Sign::Added)), (3000, 3000));
        assert_eq!(count(Sign::Same), 2);
    }

    #[test]
    fn three_unchanged_lines_stay_around_a_change() {
        let near = |old: &str, new: &str| {
            let lines = near_changes(line_diff(old, new));
            text_of(lines.iter().map(|l| (l.sign, l.text.as_str())))
        };
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13";
        let new = old.replace("\n5\n", "\nX\n").replace("13", "Y");
        assert_eq!(
            near(old, &new),
            "~| 2| 3| 4|-5|+X| 6| 7| 8|~| 10| 11| 12|-13|+Y"
        );
        let new = old.replacen('1', "X", 1);
        assert_eq!(near(old, &new), "-1|+X| 2| 3| 4|~");
    }

    fn web() -> Value {
        let mut web: Value = from_str(WEB).unwrap();
        let spec = &mut web["spec"]["template"]["spec"];
        spec["containers"][0]["command"] = json!(["sh", "-c", "made-up-1"]);
        spec["containers"][0]["env"] = json!([
            { "name": "A", "value": "made-up-a" }, { "name": "B", "value": "made-up-b" }
        ]);
        web
    }

    fn changed(new: &Value, reveal: bool) -> String {
        let changes = Changes::of(Workload::Deployment, &web(), new).unwrap();
        let changes = changes.expect("it changed");
        let lines = changes.lines(reveal).iter();
        let lines = lines.filter(|l| l.sign != Sign::Same && l.sign != Sign::Gap);
        text_of(lines.map(|l| (l.sign, l.line.text.trim_start())))
    }

    #[test]
    fn a_number_is_shown_and_what_the_server_counts_is_not() {
        let mut new = web();
        new["spec"]["replicas"] = json!(3);
        new["metadata"]["generation"] = json!(77);
        new["metadata"]["resourceVersion"] = json!("77");
        new["metadata"]["managedFields"] = json!([{ "manager": "k8rs" }]);
        new["status"]["replicas"] = json!(9);
        assert_eq!(changed(&new, false), "-replicas: 2|+replicas: 3");
        new["spec"]["replicas"] = json!(2);
        let changes = Changes::of(Workload::Deployment, &web(), &new).unwrap();
        assert!(changes.is_none());
    }

    #[test]
    fn a_hidden_value_that_changed_says_so_and_only_v_shows_it() {
        let mut new = web();
        new["spec"]["template"]["spec"]["containers"][0]["env"][1]["value"] = json!("made-up-x");
        assert_eq!(
            changed(&new, false),
            "-value: <hidden · v reveals>|+value: <hidden, changed · v reveals>"
        );
        assert_eq!(changed(&new, true), "-value: made-up-b|+value: made-up-x");

        // A new one before it moves the others, which did not change.
        let mut new = web();
        new["spec"]["template"]["spec"]["containers"][0]["env"] = json!([
            { "name": "NEW", "value": "made-up-n" },
            { "name": "A", "value": "made-up-a" }, { "name": "B", "value": "made-up-b" }
        ]);
        assert_eq!(
            changed(&new, false),
            "+- name: NEW|+value: <hidden · v reveals>"
        );

        let mut new = web();
        new["spec"]["template"]["spec"]["containers"][0]["command"][2] = json!("made-up-2");
        assert_eq!(
            changed(&new, false),
            "-- <hidden · v reveals>|+- <hidden, changed · v reveals>"
        );
    }

    #[test]
    fn of_two_values_with_one_name_the_one_that_changed_is_marked() {
        let env = |a: &str, b: &str| {
            let mut web = web();
            web["spec"]["template"]["spec"]["containers"][0]["env"] =
                json!([{ "name": "A", "value": a }, { "name": "A", "value": b }]);
            web
        };
        let changes = Changes::of(Workload::Deployment, &env("1", "2"), &env("1", "1"));
        let changes = changes.unwrap().unwrap();
        assert_eq!(changes.count(false, Sign::Added), 1);
        let marked = changes.lines(false).iter();
        let marked = marked.filter(|l| l.line.text.contains("<hidden, changed"));
        assert_eq!(marked.count(), 1);
    }

    #[test]
    fn what_the_hidden_view_leaves_out_is_named_when_it_changed() {
        const COPY: &str = "kubectl.kubernetes.io/last-applied-configuration";
        let mut old = web();
        old["metadata"]["annotations"][COPY] = json!("{\"made-up\":1}");
        old["spec"]["template"]["spec"]["notKnownYet"] = json!({ "a": "made-up" });
        let mut new = old.clone();
        new["metadata"]["annotations"][COPY] = json!("{\"made-up\":2}");
        new["spec"]["template"]["spec"]["notKnownYet"] = json!({ "a": "made-up-too" });
        new["spec"]["template"]["spec"]["another"] = json!("made-up");
        let changes = Changes::of(Workload::Deployment, &old, &new)
            .unwrap()
            .unwrap();
        let lines = changes.lines(false).iter();
        let text = text_of(lines.map(|l| (l.sign, l.line.text.trim_start())));
        assert!(!text.contains("made-up"), "{text}");
        for line in [
            format!("-{COPY}: <hidden · v reveals>"),
            format!("+{COPY}: <hidden, changed · v reveals>"),
            "+notKnownYet: <hidden, changed · v reveals>".into(),
            "+another: <hidden · v reveals>".into(),
        ] {
            assert!(text.contains(&line), "no {line} in {text}");
        }
        assert!(changes.hides());
    }

    #[test]
    fn an_object_that_cannot_be_hidden_is_not_shown() {
        let mut new = web();
        new["spec"]["template"]["spec"]["containers"] = json!("made-up");
        let err = Changes::of(Workload::Deployment, &web(), &new).unwrap_err();
        assert!(!format!("{err:#}").contains("made-up"), "{err:#}");
    }

    fn target() -> Target {
        Target {
            kind: Workload::Deployment,
            namespace: "lab".into(),
            name: "web".into(),
            uid: "u".into(),
        }
    }

    #[test]
    fn what_happens_to_the_pods_is_said() {
        let told = |change: &dyn Fn(&mut Value)| {
            let mut new = web();
            change(&mut new);
            told(&target(), &web(), &new)
        };
        assert_eq!(
            told(&|w| w["metadata"]["labels"] = json!({ "a": "b" })),
            None
        );
        let image = |w: &mut Value| {
            w["spec"]["template"]["spec"]["containers"][0]["image"] = json!("busybox:1.37.0");
        };
        let replaced = "The pod template changes. Kubernetes replaces the 2 pods of lab/web with \
                        new ones, a few at a time.";
        assert_eq!(told(&image).as_deref(), Some(replaced));
        let scaled = |to: i64| move |w: &mut Value| w["spec"]["replicas"] = json!(to);
        assert_eq!(
            told(&scaled(3)).as_deref(),
            Some("2 → 3: one more pod is started.")
        );
        let both = |w: &mut Value| {
            image(w);
            scaled(3)(w);
        };
        let want = format!("{replaced} 2 → 3: one more pod is started.");
        assert_eq!(told(&both), Some(want));
        let none = |w: &mut Value| {
            image(w);
            scaled(0)(w);
        };
        assert_eq!(told(&none).as_deref(), Some("2 → 0: every web pod stops."));
        let held = |w: &mut Value| {
            image(w);
            w["spec"]["paused"] = json!(true);
        };
        assert_eq!(
            told(&held).as_deref(),
            Some(
                "The pod template changes. The rollout of lab/web is paused, so its pods stay as they are until it is resumed."
            )
        );
    }

    #[test]
    fn pods_that_an_edit_lets_go_are_said() {
        let target = Target {
            kind: Workload::StatefulSet,
            ..target()
        };
        let held = |spec: Value| {
            let mut spec = spec;
            spec["replicas"] = json!(3);
            json!({ "spec": spec })
        };
        let part =
            |n: i64| held(json!({ "updateStrategy": { "rollingUpdate": { "partition": n } } }));
        let by_hand = held(json!({ "updateStrategy": { "type": "OnDelete" } }));
        let says = "The update strategy changes: pods of lab/web that still have an older template \
                    are replaced now.";
        assert_eq!(told(&target, &part(3), &part(0)).as_deref(), Some(says));
        assert_eq!(told(&target, &by_hand, &part(0)).as_deref(), Some(says));
        assert_eq!(told(&target, &part(0), &part(3)), None);
        let from = |n: i64| held(json!({ "ordinals": { "start": n } }));
        assert_eq!(
            told(&target, &from(0), &from(1)).as_deref(),
            Some(
                "The first pod of lab/web gets the number 1 instead of 0: pods stop and others start."
            )
        );
    }

    #[test]
    fn a_rollout_that_is_resumed_says_so() {
        let mut old = web();
        old["spec"]["paused"] = json!(true);
        assert_eq!(
            told(&target(), &old, &web()).as_deref(),
            Some(
                "The rollout of lab/web goes on: what was changed while it was paused reaches the pods now."
            )
        );
    }
}
