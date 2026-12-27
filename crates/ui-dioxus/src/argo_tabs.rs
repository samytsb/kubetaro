//! The two tabs of an Argo CD Application, without drawing: what it deploys ("Ressources")
//! and what it deployed ("Historique"). Their state, their rows, their keys, and "Revenir à
//! cette version…".
//!
//! Everything comes from the detail the app already holds
//! ([`kd_api::application::ApplicationDepth`]): neither tab sends anything. When Argo CD
//! does not write the health of each resource, the state shown is the one of the object in
//! the index of the host ([`seen`]), for the kinds it already reads; a resource whose state
//! nobody told the app has none, and is never taken for healthy.
//!
//! The analyses of a Rollout ([`crate::argo_rollout`]) and the Applications of an
//! ApplicationSet ([`crate::application_set`]) are lists of the same kind: their cursor,
//! their scroll and their keys are here too.
//!
//! The reducer does not see the detail: [`Drawn`] tells it what the tab shows, for the time
//! of one key ([`crate::ui::argo_tabs::note`]).

use std::collections::HashMap;

use kd_api::application::{ApplicationDepth, DeployedResource, DeployedVersion};
use kd_api::application_set::MadeApplication;
use kd_api::detail::DetailTab;
use kd_api::protected::ProtectedAction;
use kd_api::resources::KindList;
use kd_api::rows::Severity;
use kd_api::search::contains_ignoring_case;
use kd_api::{Code, Command, ObjectKey, Params};
use kd_shell::palette::PaletteIndex;

use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome};
use crate::state::{Region, UiState};

/// The height of a row, in pixels (`--row-h`).
pub const ROW: f64 = 34.0;

/// The height of an analysis of a Rollout in its list, in pixels (`.arx-item`, rollouts.css).
pub const RUN_ROW: f64 = 52.0;

/// How many resources the Overview shows, the ones to look at first.
pub const FEW_RESOURCES: usize = 5;

/// How many versions the Overview shows.
pub const FEW_VERSIONS: usize = 3;

/// The health Argo CD gives to a resource it does not find.
const MISSING: &str = "Missing";

/// What names a resource of an Application: no two of them share it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Named {
    /// Its API group and its kind.
    pub kind: (String, String),
    /// Its namespace.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
}

impl Named {
    /// The name of `resource`.
    pub fn of(resource: &DeployedResource) -> Named {
        Named {
            kind: (resource.group.clone(), resource.kind.clone()),
            namespace: resource.namespace.clone(),
            name: resource.name.clone(),
        }
    }

    /// Whether it names `resource`.
    fn is(&self, resource: &DeployedResource) -> bool {
        self.name == resource.name
            && self.namespace == resource.namespace
            && self.kind.1 == resource.kind
            && self.kind.0 == resource.group
    }
}

/// What names an Application an ApplicationSet made: its namespace, and its name.
pub type MadeName = (Option<String>, String);

/// The name of `application`.
pub fn made_name(application: &MadeApplication) -> MadeName {
    (application.namespace.clone(), application.name.clone())
}

/// Where the rows of a tab are scrolled.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Scrolled {
    /// The offset, in pixels.
    pub top: f64,
    /// The height of the area.
    pub height: f64,
}

/// What the tab on screen shows, for the keys.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Drawn {
    /// Neither tab is on screen.
    #[default]
    Nothing,
    /// The rows of the resources, each with the object it opens.
    Resources(Vec<(Named, Option<ObjectKey>)>),
    /// The versions, each with why it cannot come back.
    Versions(Vec<(u64, Option<(Code, Params)>)>),
    /// The names of the analyses of a Rollout.
    Runs(Vec<String>),
    /// The Applications of an ApplicationSet, each with its place among the rows (the titles
    /// of the steps are rows too) and the object it opens.
    Made(Vec<(usize, MadeName, Option<ObjectKey>)>),
}

/// What the UI owns about these tabs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ArgoTabs {
    /// Only the resources to look at.
    pub watch: bool,
    /// The text of the filter.
    pub filter: String,
    /// The filter field has the keyboard focus.
    pub filter_focused: bool,
    /// The resource under the keyboard cursor; `None`: the first one.
    pub resource: Option<Named>,
    /// The version chosen; `None`: the one in place.
    pub version: Option<u64>,
    /// The analysis chosen; `None`: the newest.
    pub run: Option<String>,
    /// The Application under the keyboard cursor; `None`: the first one.
    pub made: Option<MadeName>,
    /// The rows of the resources.
    pub resources_at: Scrolled,
    /// The rows of the versions.
    pub versions_at: Scrolled,
    /// The analyses.
    pub runs_at: Scrolled,
    /// The rows of the Applications.
    pub made_at: Scrolled,
    /// What is on screen, while a key is applied; [`Drawn::Nothing`] otherwise.
    pub drawn: Drawn,
}

/// Which of the lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// What the Application deploys.
    Resources,
    /// What it deployed.
    Versions,
    /// The analyses of a Rollout.
    Runs,
    /// The Applications of an ApplicationSet.
    Made,
}

impl ArgoTabs {
    /// Where the rows of `list` are scrolled.
    pub fn at(&self, list: List) -> Scrolled {
        match list {
            List::Resources => self.resources_at,
            List::Versions => self.versions_at,
            List::Runs => self.runs_at,
            List::Made => self.made_at,
        }
    }

    fn at_mut(&mut self, list: List) -> &mut Scrolled {
        match list {
            List::Resources => &mut self.resources_at,
            List::Versions => &mut self.versions_at,
            List::Runs => &mut self.runs_at,
            List::Made => &mut self.made_at,
        }
    }
}

// ------------------------------------------------------------------ the rows

/// The state of the objects of an Application the app read itself, by key.
pub type Seen = HashMap<ObjectKey, (String, Severity)>;

/// The state of the resources of `depth` in the index of the host, when Argo CD does not
/// write their health. Empty otherwise, and when they are on another cluster.
pub fn seen(depth: &ApplicationDepth, index: &PaletteIndex) -> Seen {
    if depth.health_written {
        return Seen::new();
    }
    let mut wanted: Seen = depth
        .resources
        .iter()
        .filter_map(|resource| resource.key.clone())
        .map(|key| (key, (String::new(), Severity::Unknown)))
        .collect();
    if wanted.is_empty() {
        return wanted;
    }
    for entry in &index.entries {
        if let Some(state) = wanted.get_mut(&entry.key) {
            *state = (entry.state.clone(), entry.severity);
        }
    }
    wanted.retain(|_, (state, _)| !state.is_empty());
    wanted
}

/// One row of the resources.
#[derive(Debug, Clone, PartialEq)]
pub struct Row<'a> {
    /// The resource.
    pub resource: &'a DeployedResource,
    /// Its health as Argo CD says it, else its state as the app read it. `None`: not known.
    pub state: Option<String>,
    /// How this state goes.
    pub state_severity: Severity,
    /// How the resource goes: the worst of its sync and its state.
    pub severity: Severity,
}

impl Row<'_> {
    /// Whether it is one of those to look at.
    pub fn to_watch(&self) -> bool {
        rank(self.severity) < rank(Severity::Healthy)
    }

    /// Argo CD does not find it.
    pub fn missing(&self) -> bool {
        self.resource.health.as_deref() == Some(MISSING)
    }
}

/// The order of the rows: what fails, what drifts, what moves, then the rest.
fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Failing => 0,
        Severity::Warning => 1,
        Severity::Progressing => 2,
        Severity::Healthy | Severity::Unknown => 3,
    }
}

/// How `health` goes, whatever the sync.
fn health_severity(health: &str) -> Severity {
    DeployedResource {
        health: Some(health.to_string()),
        ..DeployedResource::default()
    }
    .severity()
}

/// Every row of `depth`, the ones to look at first. The host sorted them with what Argo CD
/// says; what the app saw itself may move some up.
pub fn rows<'a>(depth: &'a ApplicationDepth, seen: &Seen) -> Vec<Row<'a>> {
    let mut rows: Vec<Row<'a>> = depth
        .resources
        .iter()
        .map(|resource| {
            let own = resource.severity();
            let (state, state_severity) = match &resource.health {
                Some(health) => (Some(health.clone()), health_severity(health)),
                None => match resource.key.as_ref().and_then(|key| seen.get(key)) {
                    Some((state, severity)) => (Some(state.clone()), *severity),
                    None => (None, Severity::Unknown),
                },
            };
            Row {
                resource,
                state,
                state_severity,
                severity: own.max(state_severity),
            }
        })
        .collect();
    rows.sort_by_key(|row| rank(row.severity));
    rows
}

/// Whether `row` has every word of `filter`: in its name, its kind, its namespace, its sync
/// status or its state.
fn matches(row: &Row<'_>, filter: &str) -> bool {
    let resource = row.resource;
    let texts = [
        Some(resource.name.as_str()),
        Some(resource.kind.as_str()),
        resource.namespace.as_deref(),
        resource.sync.as_deref(),
        row.state.as_deref(),
    ];
    filter.split_whitespace().all(|word| {
        let word = word.to_lowercase();
        texts
            .iter()
            .flatten()
            .any(|text| contains_ignoring_case(text, &word))
    })
}

/// The rows the tab shows: those of the choice of its bar that match its filter.
pub fn shown<'a>(rows: &[Row<'a>], tabs: &ArgoTabs) -> Vec<Row<'a>> {
    rows.iter()
        .filter(|row| !tabs.watch || row.to_watch())
        .filter(|row| matches(row, &tabs.filter))
        .cloned()
        .collect()
}

/// The place of the cursor in `rows`: its resource, else the first row when it opens.
pub fn cursor(rows: &[Row<'_>], resource: Option<&Named>) -> Option<usize> {
    let found = resource.and_then(|named| rows.iter().position(|row| named.is(row.resource)));
    let first = rows.first().is_some_and(|row| row.resource.key.is_some());
    found.or(first.then_some(0))
}

/// The place of the cursor in the Applications of an ApplicationSet, by the namespace and
/// the name of each: the one it was put on, else the first one.
pub fn made_cursor<'a>(
    mut names: impl Iterator<Item = (Option<&'a str>, &'a str)>,
    made: Option<&MadeName>,
) -> usize {
    made.and_then(|(namespace, name)| {
        names.position(|own| own == (namespace.as_deref(), name.as_str()))
    })
    .unwrap_or(0)
}

/// The version chosen: the one asked for, else the newest.
pub fn chosen(depth: &ApplicationDepth, version: Option<u64>) -> Option<&DeployedVersion> {
    version
        .and_then(|id| depth.version(id))
        .or_else(|| depth.versions.first())
}

/// Why `version` cannot come back, as far as the Application says: Argo CD refuses it. The
/// host asks the same questions again when it reads the Application.
pub fn refusal(depth: &ApplicationDepth, version: &DeployedVersion) -> Option<Code> {
    if version.current {
        Some(Code::WriteRevisionCurrent)
    } else if depth.auto_sync {
        Some(Code::WriteAutoSync)
    } else if version.sources.is_empty() {
        Some(Code::WriteRevisionNoSource)
    } else {
        None
    }
}

/// The request of the way back of `application` to `version`: the host answers with its
/// popup or why it cannot run. The prune is off.
pub fn request(application: &ObjectKey, version: u64) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::RollBackApplication {
            object: application.clone(),
            version,
            prune: false,
        },
    }
}

/// "Revenir à cette version…" clicked: the command to send. `None` while the click guard of
/// the detail runs ([`UiState::detail_click_guarded`]).
pub fn request_click(ui: &UiState, application: &ObjectKey, version: u64) -> Option<Command> {
    (!ui.detail_click_guarded()).then(|| request(application, version))
}

// ------------------------------------------------------------------ what changes them

fn tabs(ui: &mut UiState) -> Option<&mut ArgoTabs> {
    ui.detail.as_mut().map(|detail| &mut detail.argo)
}

/// Shows every resource, or only the ones to look at.
pub fn show_watch(ui: &mut UiState, watch: bool) {
    if let Some(tabs) = tabs(ui)
        && tabs.watch != watch
    {
        tabs.watch = watch;
        restart(tabs);
    }
}

/// The text of the filter changed.
pub fn filter_typed(ui: &mut UiState, text: String) {
    if let Some(tabs) = tabs(ui) {
        tabs.filter = text;
        restart(tabs);
    }
}

/// Other rows: the first one again.
fn restart(tabs: &mut ArgoTabs) {
    tabs.resource = None;
    tabs.resources_at.top = 0.0;
}

/// The filter field took the keyboard focus, or lost it.
pub fn filter_focused(ui: &mut UiState, focused: bool) {
    if focused {
        ui.focus = Region::Detail;
    }
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu &= !focused;
        detail.argo.filter_focused = focused;
    }
}

/// The version `id` was clicked.
pub fn choose(ui: &mut UiState, id: u64) {
    if let Some(tabs) = tabs(ui) {
        tabs.version = Some(id);
    }
}

/// The analysis `name` was clicked.
pub fn choose_run(ui: &mut UiState, name: String) {
    if let Some(tabs) = tabs(ui) {
        tabs.run = Some(name);
    }
}

/// The rows of `list` were scrolled to `top`.
pub fn scrolled(ui: &mut UiState, list: List, top: f64) {
    if let Some(tabs) = tabs(ui) {
        tabs.at_mut(list).top = top.max(0.0);
    }
}

/// The rows of `list` have this height.
pub fn measured(ui: &mut UiState, list: List, height: f64) {
    if let Some(tabs) = tabs(ui) {
        tabs.at_mut(list).height = height;
    }
}

// ------------------------------------------------------------------ the keys

/// Keys of these tabs. Escape, the letters of the tabs and the arrows between them are
/// read before ([`crate::keys`]), unless the filter is being typed.
pub fn key(ui: &mut UiState, input: &KeyInput, kinds: &KindList) -> KeyOutcome {
    let table = ui.active_table();
    let Some(detail) = ui.detail.as_mut() else {
        return KeyOutcome::ignored();
    };
    let tabs = &mut detail.argo;
    if detail.tab == DetailTab::Resources {
        if tabs.filter_focused {
            return filter_key(tabs, input);
        }
        if input.is_char("/") {
            tabs.filter_focused = true;
            return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::ArgoFilter)]);
        }
        if let Some(choice @ 0..=1) = crate::lists::digit(input) {
            show_watch(ui, choice == 1);
            return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
        }
    }
    match tabs.drawn.clone() {
        Drawn::Nothing => KeyOutcome::ignored(),
        Drawn::Resources(rows) => {
            let found = tabs
                .resource
                .as_ref()
                .and_then(|named| rows.iter().position(|(row, _)| row == named));
            let first = rows.first().is_some_and(|(_, opens)| opens.is_some());
            let at = found.or(first.then_some(0));
            if input.is(&KeyName::Enter) {
                let key = at.and_then(|at| rows[at].1.clone());
                let Some(key) = key else {
                    return KeyOutcome::handled(Vec::new());
                };
                let list = crate::palette::list_screen(&key, kinds);
                return KeyOutcome::handled(crate::drawer::open_object(
                    ui,
                    list,
                    key,
                    DetailTab::Overview,
                ));
            }
            let Some(to) = moved(input, at, rows.len(), tabs.resources_at, ROW) else {
                return KeyOutcome::ignored();
            };
            tabs.resource = rows.get(to).map(|(named, _)| named.clone());
            KeyOutcome::handled(reveal(&mut tabs.resources_at, to))
        }
        Drawn::Versions(rows) => {
            let at = rows
                .iter()
                .position(|(id, _)| Some(*id) == tabs.version)
                .unwrap_or(0);
            if input.is(&KeyName::Enter) {
                let effect = match rows.get(at) {
                    None => return KeyOutcome::ignored(),
                    Some((_, Some((code, params)))) => Effect::ProtectedReason {
                        code: *code,
                        params: params.clone(),
                    },
                    Some((id, None)) => Effect::Send {
                        table,
                        command: request(&detail.key, *id),
                    },
                };
                return KeyOutcome::handled(vec![effect]);
            }
            let Some(to) = moved(input, Some(at), rows.len(), tabs.versions_at, ROW) else {
                return KeyOutcome::ignored();
            };
            tabs.version = rows.get(to).map(|(id, _)| *id);
            KeyOutcome::handled(reveal(&mut tabs.versions_at, to))
        }
        Drawn::Runs(names) => {
            let at = names
                .iter()
                .position(|name| Some(name) == tabs.run.as_ref())
                .unwrap_or(0);
            let Some(to) = moved(input, Some(at), names.len(), tabs.runs_at, RUN_ROW) else {
                return KeyOutcome::ignored();
            };
            tabs.run = names.get(to).cloned();
            KeyOutcome::handled(reveal_at(&mut tabs.runs_at, to, RUN_ROW))
        }
        Drawn::Made(rows) => {
            let names = rows
                .iter()
                .map(|(_, (namespace, name), _)| (namespace.as_deref(), name.as_str()));
            let at = made_cursor(names, tabs.made.as_ref());
            if input.is(&KeyName::Enter) {
                let Some(key) = rows.get(at).and_then(|(_, _, key)| key.clone()) else {
                    return KeyOutcome::handled(Vec::new());
                };
                let list = crate::palette::list_screen(&key, kinds);
                return KeyOutcome::handled(crate::drawer::open_object(
                    ui,
                    list,
                    key,
                    DetailTab::Overview,
                ));
            }
            let Some(to) = moved(input, Some(at), rows.len(), tabs.made_at, ROW) else {
                return KeyOutcome::ignored();
            };
            let Some((place, name, _)) = rows.get(to) else {
                return KeyOutcome::handled(Vec::new());
            };
            tabs.made = Some(name.clone());
            // The first one shows the title of its step too.
            let place = if to == 0 { 0 } else { *place };
            KeyOutcome::handled(reveal(&mut tabs.made_at, place))
        }
    }
}

/// Keys while the filter is typed: Enter leaves the field, Escape clears it too.
fn filter_key(tabs: &mut ArgoTabs, input: &KeyInput) -> KeyOutcome {
    if input.is(&KeyName::Escape) {
        tabs.filter.clear();
        restart(tabs);
    } else if !input.is(&KeyName::Enter) {
        // Everything else types into the field.
        return KeyOutcome::ignored();
    }
    tabs.filter_focused = false;
    KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Detail)])
}

/// Where a key moves the cursor from the row `at` of `count` rows of `height` pixels (from
/// nowhere, to the first one). `None`: not a key that moves it.
fn moved(
    input: &KeyInput,
    at: Option<usize>,
    count: usize,
    area: Scrolled,
    height: f64,
) -> Option<usize> {
    let page = ((area.height / height) as usize).saturating_sub(1).max(1);
    let from = at.unwrap_or(0);
    let to = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        at.map_or(0, |at| at.saturating_add(1))
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        from.saturating_sub(1)
    } else if input.is(&KeyName::PageDown) {
        from.saturating_add(page)
    } else if input.is(&KeyName::PageUp) {
        from.saturating_sub(page)
    } else if input.is(&KeyName::Home) {
        0
    } else if input.is(&KeyName::End) {
        usize::MAX
    } else {
        return None;
    };
    Some(to.min(count.saturating_sub(1)))
}

/// Scrolls just enough to show the row `at`.
fn reveal(area: &mut Scrolled, at: usize) -> Vec<Effect> {
    reveal_at(area, at, ROW)
}

/// [`reveal`], for rows of `height` pixels.
fn reveal_at(area: &mut Scrolled, at: usize, height: f64) -> Vec<Effect> {
    let top = at as f64 * height;
    let shown = area.height.max(height);
    let scroll = if top < area.top {
        top
    } else if top + height > area.top + shown {
        top + height - shown
    } else {
        return Vec::new();
    };
    area.top = scroll;
    vec![Effect::ScrollArgo(scroll)]
}

#[cfg(test)]
mod tests;
