use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{
    App, Tab, clamp_selection, filter_rows, keeping_selection, moved, open_describe, open_picker,
    open_pods_of, open_yaml, selected_key, table_key,
};
use crate::k8s::{
    Failure, KINDS, KindEntry, KindGroup, KindId, KindLoaded, KindUpdate, ServicePods, TableRow,
    apply_watched, has_describe, has_yaml, loaded_failure, row_order, service_pods,
    trim_event_rows,
};

pub struct Resources {
    pub kind: KindId,
    // The kind last open in each group, one per group; a group not here opens its first kind.
    pub last_kinds: Vec<KindId>,
    pub row_filter: String,
    pub rows: Vec<TableRow>,
    // Identifies the watch the rows belong to; it only grows, so a late answer is told apart.
    pub id: u64,
    pub listed: bool,
    pub error: Option<Failure>,
    // A retry timer is running for `id`; a second failure must not start another.
    pub retry_pending: bool,
    // The selected row when the same list was asked for again, until its first answer.
    pub wanted_row: Option<(String, String)>,
}

pub struct KindRequest {
    pub id: u64,
    pub kind: KindId,
    pub namespace: Option<String>,
}

impl Default for Resources {
    fn default() -> Self {
        Self {
            kind: KINDS[0].id,
            last_kinds: Vec::new(),
            row_filter: String::new(),
            rows: Vec::new(),
            id: 0,
            listed: false,
            error: None,
            retry_pending: false,
            wanted_row: None,
        }
    }
}

pub fn entry(id: KindId) -> &'static KindEntry {
    KINDS
        .iter()
        .find(|e| e.id == id)
        .expect("every KindId has a KINDS entry")
}

// False when the pod list cannot speak for `namespace`: not read yet, refused, or of another one.
pub fn pods_known(app: &App, namespace: &str) -> bool {
    let failure = app.pods_error.as_ref();
    // After a new login the same list goes on, so its rows are only out of date.
    let stopped = failure.is_some_and(|f| !f.kind.retries_on_its_own() && !f.waits_for_login());
    let fallback = app.fallback.as_ref();
    app.pods_listed && !stopped && fallback.is_none_or(|f| f.namespace == namespace)
}

// The pods behind a Service row; None when the row has none to count or the pod list cannot say,
// also without a match while it is out of date.
pub fn pods_behind(app: &App, row: &TableRow) -> Option<ServicePods> {
    let selector = row.selector.as_ref()?;
    let namespace = row.namespace.as_deref()?;
    pods_known(app, namespace)
        .then(|| service_pods(selector, namespace, &app.pod_objs))
        .filter(|pods| app.pods_error.is_none() || pods.matching > 0)
}

pub fn visible_rows(r: &Resources) -> Vec<&TableRow> {
    filter_rows(&r.rows, &r.row_filter)
}

// Survives a kind change: the last kind of each group and `id`.
pub fn select_kind(app: &mut App, id: KindId) {
    let old = std::mem::take(&mut app.resources);
    let mut last_kinds = old.last_kinds;
    last_kinds.retain(|&k| entry(k).group != entry(id).group);
    last_kinds.push(id);
    app.resources = Resources {
        kind: id,
        last_kinds,
        id: old.id,
        ..Resources::default()
    };
    app.selected = 0;
    request_kind(app);
}

// A cluster-wide kind ignores the namespace pick.
pub fn request_kind(app: &mut App) {
    let r = &mut app.resources;
    r.rows.clear();
    r.listed = false;
    r.wanted_row = None;
    ask_for_kind(app);
    clamp_selection(app);
}

// The same list after a failure: its selected row is selected again when the answer has it.
fn ask_again(app: &mut App) {
    let lost = app.lost_row.as_ref().map(|(key, _)| key.clone());
    let wanted = lost
        .or_else(|| selected_key(app))
        .or_else(|| app.resources.wanted_row.take());
    request_kind(app);
    app.resources.wanted_row = wanted;
}

// The same kind once more; its rows stay until the answer.
pub(super) fn ask_for_kind(app: &mut App) {
    let r = &mut app.resources;
    r.id += 1;
    r.error = None;
    r.retry_pending = false;
    app.kind_request = Some(KindRequest {
        id: r.id,
        kind: r.kind,
        namespace: entry(r.kind)
            .namespaced
            .then(|| app.scope.clone())
            .flatten(),
    });
}

// What the Resources table shows for the kind: `None` while the first answer is awaited.
pub fn kind_state(r: &Resources) -> Option<KindLoaded<&[TableRow]>> {
    // After an unreadable object the watch goes on, so its rows stay; the header tells it.
    match r.error.as_ref().filter(|f| !f.is_unreadable()) {
        Some(failure) => Some(loaded_failure(failure, "list", entry(r.kind).kubectl)),
        None => r.listed.then_some(KindLoaded::Ready(r.rows.as_slice())),
    }
}

// A failure shown in place of the table; after an unreadable object the table stays.
pub fn kind_failed(r: &Resources) -> bool {
    r.error.as_ref().is_some_and(|f| !f.is_unreadable())
}

// True when the failure heals by asking again and no timer runs yet: the caller stops the
// watcher (its own backoff would run under ours) and sends `KindRetry` after `RETRY_SECONDS`.
pub fn apply_kind(app: &mut App, id: u64, update: KindUpdate<TableRow>) -> bool {
    if app.resources.id != id {
        return false;
    }
    let listed = matches!(update, KindUpdate::Listed(_));
    let first = listed && !app.resources.listed;
    if first && let Some(key) = app.resources.wanted_row.take() {
        app.lost_row.get_or_insert((key, false));
    }
    keeping_selection(app, |app| {
        // An event that repeats moves in the order, so its old row is not where the new one goes.
        if let KindUpdate::Applied(row) | KindUpdate::Deleted(row) = &update {
            app.resources.rows.retain(|r| !r.is_same(row));
        }
        let r = &mut app.resources;
        apply_watched(&mut r.rows, &mut r.error, update, row_order);
        if app.resources.kind == KindId::Event {
            trim_event_rows(&mut app.resources.rows);
            // The newest events are at the end; the table opens there.
            if first {
                app.selected = app.resources.rows.len().saturating_sub(1);
            }
        }
    });
    let r = &mut app.resources;
    r.listed |= listed;
    let heals = r
        .error
        .as_ref()
        .is_some_and(|f| f.kind.retries_on_its_own() && !f.is_unreadable());
    let schedule = heals && !r.retry_pending;
    r.retry_pending |= schedule;
    schedule
}

// The timer of `id` ran out: the watcher was stopped for it, so a current request starts a new one
// even if a queued `Listed` cleared the error meanwhile.
pub fn retry_kind(app: &mut App, id: u64) {
    let r = &mut app.resources;
    if app.tab == Tab::Resources && r.id == id && r.retry_pending {
        ask_again(app);
    }
}

// The groups that have a kind, in registry order.
pub fn groups() -> Vec<KindGroup> {
    let mut groups: Vec<KindGroup> = KINDS.iter().map(|e| e.group).collect();
    groups.dedup();
    groups
}

pub fn kinds_of(group: KindGroup) -> impl Iterator<Item = &'static KindEntry> {
    KINDS.iter().filter(move |e| e.group == group)
}

pub(super) fn change_kind(app: &mut App, id: KindId) {
    if id != app.resources.kind {
        select_kind(app, id);
    }
}

fn step_kind(app: &mut App, by: isize) {
    let at = KINDS.iter().position(|e| e.id == app.resources.kind);
    change_kind(app, KINDS[moved(at.unwrap_or(0), KINDS.len(), by)].id);
}

fn step_group(app: &mut App, by: isize) {
    let (groups, current) = (groups(), entry(app.resources.kind).group);
    let at = groups.iter().position(|&g| g == current).unwrap_or(0);
    let to = groups[moved(at, groups.len(), by)];
    if to == current {
        return;
    }
    let mut seen = app.resources.last_kinds.iter().copied();
    let first = kinds_of(to).map(|e| e.id).next();
    if let Some(id) = seen.find(|&k| entry(k).group == to).or(first) {
        change_kind(app, id);
    }
}

// --- START FEATURE: resources-keys ---
// The keys of the Resources tab, as in docs/screens.md (Rules). Read-only: no key here changes the cluster.
pub fn resources_key(app: &mut App, key: KeyEvent) {
    let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
        step_group
    } else {
        step_kind
    };
    let kind = app.resources.kind;
    let rows = visible_rows(&app.resources).len();
    let failed = kind_failed(&app.resources);
    match key.code {
        KeyCode::Left => step(app, -1),
        KeyCode::Right => step(app, 1),
        KeyCode::Char('/') if !failed => app.typing = true,
        KeyCode::Char('r') if failed => ask_again(app),
        // The rows are kept but not drawn.
        KeyCode::Enter
        | KeyCode::Up
        | KeyCode::Down
        | KeyCode::Char('d' | 'y' | 'j' | 'k' | 'g' | 'G')
            if failed => {}
        KeyCode::Enter if kind == KindId::Event => table_key(app, key.code, rows),
        KeyCode::Enter | KeyCode::Char('d') if has_describe(kind) => open_describe(app),
        KeyCode::Enter | KeyCode::Char('y') if has_yaml(kind) => open_yaml(app),
        KeyCode::Enter | KeyCode::Char('d' | 'y') => {}
        KeyCode::Char('P') => open_pods_of(app),
        KeyCode::Char('n') if entry(kind).namespaced => open_picker(app),
        code => table_key(app, code, rows),
    }
}
// --- END FEATURE: resources-keys ---

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_is_one_run_of_the_registry_in_its_order() {
        assert_eq!(
            groups(),
            [
                KindGroup::Workloads,
                KindGroup::Network,
                KindGroup::Storage,
                KindGroup::Config,
                KindGroup::Access,
                KindGroup::Events,
            ]
        );
        let walked: Vec<KindId> = groups()
            .into_iter()
            .flat_map(kinds_of)
            .map(|e| e.id)
            .collect();
        assert_eq!(walked, KINDS.iter().map(|e| e.id).collect::<Vec<_>>());
    }
}
