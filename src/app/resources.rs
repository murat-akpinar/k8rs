use ratatui::crossterm::event::KeyCode;

use super::{
    App, Tab, clamp_selection, filter_rows, keeping_selection, moved, name_matches, open_describe,
    open_picker, open_yaml, set_filter, tab_key, table_key,
};
use crate::k8s::{
    Failure, KINDS, KindEntry, KindGroup, KindId, KindLoaded, KindUpdate, TableRow, apply_update,
    has_describe, loaded_failure, row_order, trim_event_rows,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Kinds,
    Table,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KindLine {
    Group { group: KindGroup, expanded: bool },
    Kind(KindId),
}

pub struct Resources {
    pub kind: KindId,
    pub focus: Pane,
    pub hidden: bool,
    pub kind_filter: String,
    pub row_filter: String,
    pub rows: Vec<TableRow>,
    // Identifies the watch the rows belong to; it only grows, so a late answer is told apart.
    pub id: u64,
    pub listed: bool,
    pub error: Option<Failure>,
    // A retry timer is running for `id`; a second failure must not start another.
    pub retry_pending: bool,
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
            focus: Pane::Kinds,
            hidden: false,
            kind_filter: String::new(),
            row_filter: String::new(),
            rows: Vec::new(),
            id: 0,
            listed: false,
            error: None,
            retry_pending: false,
        }
    }
}

pub fn entry(id: KindId) -> &'static KindEntry {
    KINDS
        .iter()
        .find(|e| e.id == id)
        .expect("every KindId has a KINDS entry")
}

pub fn visible_rows(r: &Resources) -> Vec<&TableRow> {
    filter_rows(&r.rows, &r.row_filter)
}

// Survives a kind change: the list's own state and `id`.
pub fn select_kind(app: &mut App, id: KindId) {
    let old = std::mem::take(&mut app.resources);
    app.resources = Resources {
        kind: id,
        focus: old.focus,
        hidden: old.hidden,
        kind_filter: old.kind_filter,
        id: old.id,
        ..Resources::default()
    };
    app.selected = 0;
    request_kind(app);
}

// A cluster-wide kind ignores the namespace pick.
pub fn request_kind(app: &mut App) {
    let r = &mut app.resources;
    r.id += 1;
    r.rows.clear();
    r.listed = false;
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
    clamp_selection(app);
}

// What the Resources table shows for the kind: `None` while the first answer is awaited.
pub fn kind_state(r: &Resources) -> Option<KindLoaded<&[TableRow]>> {
    match &r.error {
        Some(failure) => Some(loaded_failure(failure, "list", entry(r.kind).kubectl)),
        None => r.listed.then_some(KindLoaded::Ready(r.rows.as_slice())),
    }
}

// True when the failure heals by asking again and no timer runs yet: the caller stops the
// watcher (its own backoff would run under ours) and sends `KindRetry` after `RETRY_SECONDS`.
pub fn apply_kind(app: &mut App, id: u64, update: KindUpdate<TableRow>) -> bool {
    if app.resources.id != id {
        return false;
    }
    let listed = matches!(update, KindUpdate::Listed(_));
    let first = listed && !app.resources.listed;
    keeping_selection(app, |app| {
        let failure = apply_update(&mut app.resources.rows, update, row_order);
        if failure.is_some() || listed {
            app.resources.error = failure;
        }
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
        .is_some_and(|f| f.kind.retries_on_its_own());
    let schedule = heals && !r.retry_pending;
    r.retry_pending |= schedule;
    schedule
}

// The timer of `id` ran out: the watcher was stopped for it, so a current request starts a new one
// even if a queued `Listed` cleared the error meanwhile.
pub fn retry_kind(app: &mut App, id: u64) {
    let r = &mut app.resources;
    if app.tab == Tab::Resources && r.id == id && r.retry_pending {
        request_kind(app);
    }
}

// `to` takes the current position among the kinds the filter keeps, and how many there are.
fn move_kind(app: &mut App, to: impl FnOnce(usize, usize) -> usize) {
    let ids: Vec<KindId> = matching(KINDS, &app.resources.kind_filter)
        .map(|e| e.id)
        .collect();
    let at = ids
        .iter()
        .position(|&id| id == app.resources.kind)
        .unwrap_or(0);
    if let Some(&id) = ids
        .get(to(at, ids.len()))
        .filter(|&&id| id != app.resources.kind)
    {
        select_kind(app, id);
    }
}

pub fn step_kind(app: &mut App, by: isize) {
    move_kind(app, |at, len| moved(at, len, by));
}

// After the kind filter changed: a current kind that no longer matches gives way to the first match.
pub fn settle_kind(app: &mut App) {
    let ids: Vec<KindId> = matching(KINDS, &app.resources.kind_filter)
        .map(|e| e.id)
        .collect();
    if let Some(&first) = ids.first().filter(|_| !ids.contains(&app.resources.kind)) {
        select_kind(app, first);
    }
}

// --- START FEATURE: resources-keys ---
// The keys of the Resources tab, as in docs/screens.md (Rules). Read-only: no key here changes the cluster.
fn toggle_list(app: &mut App) {
    let r = &mut app.resources;
    r.hidden = !r.hidden;
    r.focus = if r.hidden { Pane::Table } else { Pane::Kinds };
}

pub fn resources_key(app: &mut App, code: KeyCode) {
    match (app.resources.focus, code) {
        (_, KeyCode::Char('/')) => app.typing = true,
        (_, KeyCode::Char('b')) => toggle_list(app),
        (_, KeyCode::Char('r')) if app.resources.error.is_some() => request_kind(app),
        (Pane::Kinds, KeyCode::Char('j') | KeyCode::Down) => step_kind(app, 1),
        (Pane::Kinds, KeyCode::Char('k') | KeyCode::Up) => step_kind(app, -1),
        (Pane::Kinds, KeyCode::Char('g')) => move_kind(app, |_, _| 0),
        (Pane::Kinds, KeyCode::Char('G')) => move_kind(app, |_, len| len.saturating_sub(1)),
        (Pane::Kinds, KeyCode::Enter) => app.resources.focus = Pane::Table,
        (Pane::Kinds, code) => tab_key(app, code),
        (Pane::Table, KeyCode::Char('d' | 'y')) if app.resources.kind == KindId::Event => {}
        (Pane::Table, KeyCode::Enter) if app.resources.kind == KindId::Event => {
            table_key(app, code, visible_rows(&app.resources).len());
        }
        (Pane::Table, KeyCode::Enter | KeyCode::Char('d')) => {
            if has_describe(app.resources.kind) {
                open_describe(app);
            }
        }
        (Pane::Table, KeyCode::Char('y')) => open_yaml(app),
        (Pane::Table, KeyCode::Char('n')) if entry(app.resources.kind).namespaced => {
            open_picker(app);
        }
        (Pane::Table, code) => table_key(app, code, visible_rows(&app.resources).len()),
    }
}

// An active filter goes first; then the table gives focus back to the list, if the list is shown.
pub fn resources_esc(app: &mut App) {
    let r = &app.resources;
    let filtered = match r.focus {
        Pane::Kinds => !r.kind_filter.is_empty(),
        Pane::Table => !r.row_filter.is_empty(),
    };
    if filtered {
        set_filter(app, String::clear);
    } else if r.focus == Pane::Table && !r.hidden {
        app.resources.focus = Pane::Kinds;
    }
}

// The kinds the kind list's `/` filter keeps, in registry order; moving between kinds walks this.
pub fn matching<'a>(
    kinds: &'a [KindEntry],
    filter: &'a str,
) -> impl Iterator<Item = &'a KindEntry> {
    kinds.iter().filter(move |e| name_matches(e.title, filter))
}

pub fn kind_lines(kinds: &[KindEntry], selected: KindId, filter: &str) -> Vec<KindLine> {
    let open = kinds.iter().find(|e| e.id == selected).map(|e| e.group);
    let shown: Vec<&KindEntry> = matching(kinds, filter).collect();
    let mut groups: Vec<KindGroup> = Vec::new();
    for e in &shown {
        if !groups.contains(&e.group) {
            groups.push(e.group);
        }
    }
    let mut lines = Vec::new();
    for g in groups {
        let expanded = !filter.is_empty() || open == Some(g);
        lines.push(KindLine::Group { group: g, expanded });
        if expanded {
            let ids = shown.iter().filter(|e| e.group == g);
            lines.extend(ids.map(|e| KindLine::Kind(e.id)));
        }
    }
    lines
}
// --- END FEATURE: resources-keys ---

#[cfg(test)]
mod tests {
    use super::*;

    const fn kind(id: KindId, group: KindGroup, title: &'static str) -> KindEntry {
        KindEntry {
            id,
            group,
            title,
            short: None,
            kubectl: "",
            api_group: "",
            namespaced: true,
        }
    }

    // Deployments are in Workloads, StatefulSets in Network: two groups from the two ids that exist.
    const TWO_GROUPS: &[KindEntry] = &[
        kind(KindId::Deployment, KindGroup::Workloads, "Deployments"),
        kind(KindId::StatefulSet, KindGroup::Network, "StatefulSets"),
    ];

    fn group(group: KindGroup, expanded: bool) -> KindLine {
        KindLine::Group { group, expanded }
    }

    #[test]
    fn without_a_filter_only_the_selected_kinds_group_is_expanded() {
        assert_eq!(
            kind_lines(TWO_GROUPS, KindId::StatefulSet, ""),
            [
                group(KindGroup::Workloads, false),
                group(KindGroup::Network, true),
                KindLine::Kind(KindId::StatefulSet),
            ]
        );
    }

    #[test]
    fn a_filter_expands_every_group_with_a_match_and_leaves_out_the_rest() {
        assert_eq!(
            kind_lines(TWO_GROUPS, KindId::Deployment, "sets"),
            [
                group(KindGroup::Network, true),
                KindLine::Kind(KindId::StatefulSet),
            ]
        );
        assert_eq!(
            kind_lines(TWO_GROUPS, KindId::Deployment, "S"),
            [
                group(KindGroup::Workloads, true),
                KindLine::Kind(KindId::Deployment),
                group(KindGroup::Network, true),
                KindLine::Kind(KindId::StatefulSet),
            ]
        );
        assert_eq!(kind_lines(TWO_GROUPS, KindId::Deployment, "zzz"), []);
    }
}
