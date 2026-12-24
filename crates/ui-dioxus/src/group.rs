//! The group actions (V10, L8) without drawing: what the bar and the menu of the checked
//! rows offer, how the host is asked, and what its popup shows.
//!
//! # Rules
//!
//! - The UI never sends a list of objects: it names a table ([`Command::RequestGroupAction`])
//!   and the host acts on the checks it holds, after it showed them in its popup. So a
//!   request waits until the core applied every change the list already draws
//!   ([`request`], [`send_wanted`]): what the popup counts is what the bar counted.
//! - One checked row is one object: its actions are the single ones ([`offered`],
//!   [`run`]), with their own popup. Two or more: the group.
//! - The popup has the rules of the others ([`crate::protected::ConfirmPopup`], the same
//!   state and the same guard): "Annuler" focused, 500 ms, sent once. Then the same popup
//!   counts the answers ([`GroupStep::Sending`]), and stays with what was not accepted
//!   ([`GroupStep::Result`]).

use std::sync::Arc;

use kd_api::codes::param;
use kd_api::group::{
    GroupAction, GroupConfirmation, GroupProgress, GroupReport, MAX_GROUP_OBJECTS,
};
use kd_api::resources::KindList;
use kd_api::view::TableId;
use kd_api::{Code, Command, Event, Kind, ObjectKey, Params};
use kd_catalog::Catalog;

use crate::actions::{ObjectAction, ObjectState, Surface};
use crate::checks::CheckView;
use crate::keys::{Effect, NavTable};
use crate::protected::{ActionKind, ProtectedData, ProtectedUi, Toast, block_reason};
use crate::source::Frame;
use crate::state::UiState;
use crate::text::display_safe;

// ------------------------------------------------------------------ what is offered

/// The writes a list can offer, in the order of the bar and of the menu.
const WRITES: [ObjectAction; 10] = [
    ObjectAction::Restart,
    ObjectAction::Scale,
    ObjectAction::Cordon,
    ObjectAction::Uncordon,
    ObjectAction::Trigger,
    ObjectAction::Suspend,
    ObjectAction::Resume,
    ObjectAction::Refresh,
    ObjectAction::Sync,
    ObjectAction::Resync,
];

/// The group action of a button, at `replicas` for a scale. `None`: not a group action.
fn group_action(action: ObjectAction, replicas: u32) -> Option<GroupAction> {
    match action {
        ObjectAction::Delete => Some(GroupAction::Delete),
        ObjectAction::Restart => Some(GroupAction::Restart),
        ObjectAction::Scale => Some(GroupAction::Scale { replicas }),
        ObjectAction::Cordon => Some(GroupAction::Cordon {
            unschedulable: true,
        }),
        ObjectAction::Uncordon => Some(GroupAction::Cordon {
            unschedulable: false,
        }),
        ObjectAction::Suspend => Some(GroupAction::Suspend { suspend: true }),
        ObjectAction::Resume => Some(GroupAction::Suspend { suspend: false }),
        ObjectAction::Trigger => Some(GroupAction::Trigger),
        _ => crate::operate::group_action(action),
    }
}

/// The actions of two or more checked rows of `kind`, in order: its writes, "Copier les
/// noms" ([`ObjectAction::CopyName`]), then "Supprimer…". Both "Cordonner…" and
/// "Décordonner…" are there: the popup leaves out the ones already in that state.
pub fn actions(kind: Kind) -> Vec<ObjectAction> {
    let applies = |action: &ObjectAction| {
        group_action(*action, 0).is_some_and(|action| action.applies_to(&kind))
    };
    WRITES
        .into_iter()
        .filter(applies)
        .chain([ObjectAction::CopyName, ObjectAction::Delete])
        .collect()
}

/// The actions of the bar when only `key` is checked: the same, less the ones that do
/// not apply to its `state`, as in its own menu.
pub fn actions_of_one(key: &ObjectKey, state: ObjectState) -> Vec<ObjectAction> {
    let own = crate::actions::of_in(key, state);
    let mut actions = actions(key.kind);
    actions.retain(|action| own.contains(action));
    actions
}

/// The kind of the rows of `list`, when it has a row or a check.
pub fn kind_of(list: &dyn NavTable) -> Option<Kind> {
    list.checks()
        .keys
        .iter()
        .next()
        .map(|key| key.kind)
        .or_else(|| list.key_at(0).map(|key| key.kind))
}

/// Why `action` on `count` objects is dimmed: the gates of the single action, then the
/// limit of a group. "Copier les noms" never is.
pub fn block(frame: &Frame, action: ObjectAction, count: usize) -> Option<(Code, Params)> {
    let gate: ActionKind = action.gate()?;
    if let Some(reason) = block_reason(frame, gate) {
        return Some(reason);
    }
    (count > MAX_GROUP_OBJECTS).then(|| {
        let params = Params::from([
            (param::COUNT.to_string(), MAX_GROUP_OBJECTS.to_string()),
            (param::TOTAL.to_string(), count.to_string()),
        ]);
        (Code::GroupTooMany, params)
    })
}

/// The actions of the checked rows of `list`, each with why it is dimmed: the ones of
/// the object when one is checked, else the ones of the group.
pub fn offered(
    frame: &Frame,
    data: &ProtectedData,
    list: &dyn NavTable,
    checks: &CheckView<'_>,
) -> Vec<(ObjectAction, Option<(Code, Params)>)> {
    if let Some(key) = checks.only() {
        let state = crate::actions::state_of(frame, None, key);
        return actions_of_one(key, state)
            .into_iter()
            .map(|action| (action, crate::actions::block(frame, data, key, action)))
            .collect();
    }
    let count = checks.count();
    kind_of(list)
        .map(actions)
        .unwrap_or_default()
        .into_iter()
        .map(|action| (action, block(frame, action, count)))
        .collect()
}

/// The Kubernetes word for `count` objects of a kind: `name` ("Deployment") when the
/// language counts them as one, else its plural, written from the plural of its URL
/// (`networkpolicies`: "NetworkPolicies"). Never translated.
pub fn kind_word(catalog: &Catalog, kinds: &KindList, name: &str, count: usize) -> String {
    let count = u64::try_from(count).unwrap_or(u64::MAX);
    if catalog.locale().plural_form(count) == kd_catalog::PluralForm::One {
        return display_safe(name).into_owned();
    }
    let plural = kinds
        .kinds
        .iter()
        .find(|kind| kind.name == name)
        .map(|kind| kind.plural.as_str())
        .unwrap_or_default();
    // What the two words share, whatever the case; the rest is the ending of the plural.
    let shared = name
        .chars()
        .zip(plural.chars())
        .take_while(|(left, right)| left.eq_ignore_ascii_case(right))
        .count();
    let word = if shared == 0 {
        format!("{name}s")
    } else {
        name.chars()
            .take(shared)
            .chain(plural.chars().skip(shared))
            .collect()
    };
    display_safe(&word).into_owned()
}

// ------------------------------------------------------------------ asking the host

/// What the UI owns about the group actions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroupUi {
    /// The dialog of "Mettre à l'échelle…" of the group.
    pub scale: Option<GroupScale>,
    /// An action asked for while the core still had a change to apply.
    pub wanted: Option<(TableId, GroupAction)>,
    /// The kind of the last group asked for: the drawer of one of its objects closes
    /// once it is deleted.
    pub kind: Option<Kind>,
}

/// The dialog of the replicas of a group: one count for every workload, empty at first
/// (they may have different ones). Nothing is sent before the button of the popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupScale {
    /// The list the workloads are checked in.
    pub table: TableId,
    /// The text of the field.
    pub value: String,
}

impl GroupScale {
    /// The replicas typed, when the text is a number the host takes.
    pub fn replicas(&self) -> Option<u32> {
        crate::protected::parse_replicas(&self.value)
    }
}

/// Asks the host for the popup of `action` on the checked rows of `list`: at once, or as
/// soon as the core applied the changes that wait ([`send_wanted`]).
pub fn request(ui: &mut UiState, list: &dyn NavTable, action: GroupAction) -> Vec<Effect> {
    let table = list.table_id();
    ui.protected.group.kind = kind_of(list);
    if ui.table(table).checks(list.checks()).waits() {
        ui.protected.group.wanted = Some((table, action));
        return Vec::new();
    }
    ui.protected.group.wanted = None;
    vec![Effect::Send {
        table,
        command: Command::RequestGroupAction { table, action },
    }]
}

/// The request that waited for the checks of `list`, once the core holds what the list
/// draws. Dropped when nothing is checked any more, or when the core did not apply a
/// change (`given_up`): the user then sees the list go back, and asks again.
pub fn send_wanted(ui: &mut UiState, list: &dyn NavTable, given_up: bool) -> Option<Effect> {
    let table = list.table_id();
    let (_, action) = ui
        .protected
        .group
        .wanted
        .filter(|(wanted, _)| *wanted == table)?;
    let checks = ui.table(table).checks(list.checks());
    let nothing = !checks.any();
    if !given_up && !nothing && checks.waits() {
        return None;
    }
    ui.protected.group.wanted = None;
    (!given_up && !nothing).then_some(Effect::Send {
        table,
        command: Command::RequestGroupAction { table, action },
    })
}

/// After each new view of `list`: the changes the core applied are forgotten, a dialog or
/// a menu about a group that is gone closes, and the action that waited is asked for.
pub fn reconcile(ui: &mut UiState, list: &dyn NavTable) -> Option<Effect> {
    let table = list.table_id();
    let given_up = ui.table_mut(table).reconcile_checks(list);
    crate::row_menu::close_stale_group(ui, list);
    let gone = !ui.table(table).checks(list.checks()).any();
    if gone
        && ui
            .protected
            .group
            .scale
            .as_ref()
            .is_some_and(|dialog| dialog.table == table)
    {
        ui.protected.group.scale = None;
    }
    send_wanted(ui, list, given_up)
}

/// A button of the bar, on the checked rows of `list`: the single action when one is
/// checked, else the group. Every menu closes.
pub fn run(ui: &mut UiState, list: &dyn NavTable, action: ObjectAction) -> Vec<Effect> {
    if action == ObjectAction::CopyName {
        return vec![copy_names(ui, list)];
    }
    let table = list.table_id();
    let checks = ui.table(table).checks(list.checks());
    if let Some(key) = checks.only().cloned() {
        return crate::actions::click(ui, Surface::Row, &key, action);
    }
    if !checks.any() {
        return Vec::new();
    }
    run_group(ui, list, action)
}

/// `action` on the group of the checked rows of `list`: the scale asks for the count
/// first, the others ask the host.
pub fn run_group(ui: &mut UiState, list: &dyn NavTable, action: ObjectAction) -> Vec<Effect> {
    match action {
        ObjectAction::CopyName => vec![copy_names(ui, list)],
        ObjectAction::Scale => {
            ui.protected.group.scale = Some(GroupScale {
                table: list.table_id(),
                value: String::new(),
            });
            Vec::new()
        }
        _ => match group_action(action, 0) {
            Some(action) => request(ui, list, action),
            None => Vec::new(),
        },
    }
}

/// Enter or "Continuer…" in the dialog of the replicas: it closes and the host is asked.
/// Nothing while the field is not a count.
pub fn submit_scale(ui: &mut UiState, list: &dyn NavTable) -> Option<Vec<Effect>> {
    let dialog = ui.protected.group.scale.as_ref()?;
    let replicas = dialog.replicas()?;
    if dialog.table != list.table_id() {
        return None;
    }
    ui.protected.group.scale = None;
    Some(request(ui, list, GroupAction::Scale { replicas }))
}

/// "Copier les noms": one name per line, in the order of the list, the hidden rows last.
fn copy_names(ui: &UiState, list: &dyn NavTable) -> Effect {
    Effect::CopyNames(names(
        &ui.table(list.table_id()).checks(list.checks()),
        list,
    ))
}

/// The names of the checked rows, one per line.
pub fn names(checks: &CheckView<'_>, list: &dyn NavTable) -> String {
    let names: Vec<String> = checks
        .in_order(list)
        .iter()
        .map(|key| display_safe(&key.name).into_owned())
        .collect();
    names.join("\n")
}

// ------------------------------------------------------------------ what the host said

/// What the host said about the group on screen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GroupData {
    /// The popup to show.
    pub confirmation: Option<Arc<GroupConfirmation>>,
    /// Where the group is, once it runs.
    pub progress: Option<GroupProgress>,
    /// What became of it, when something was not accepted.
    pub report: Option<Arc<GroupReport>>,
    /// The namespaces and names a delete was accepted for: the drawer of one of them
    /// closes (taken by the next wake-up).
    pub deleted: Vec<(Option<String>, String)>,
}

impl GroupData {
    /// The request of the popup on screen.
    pub fn request(&self) -> Option<u64> {
        self.confirmation
            .as_ref()
            .map(|confirmation| confirmation.request)
    }

    /// Whether the group was confirmed and is not finished.
    pub fn runs(&self) -> bool {
        self.progress.is_some() && self.report.is_none()
    }

    /// The popup goes away.
    pub fn close(&mut self) {
        self.confirmation = None;
        self.progress = None;
        self.report = None;
    }

    /// Folds one event of the host about a group; returns the toast it gives.
    pub fn apply(&mut self, event: Event) -> Option<Toast> {
        match event {
            Event::GroupConfirmationRequired { confirmation } => {
                self.close();
                self.confirmation = Some(Arc::from(confirmation));
                None
            }
            Event::GroupUnavailable { code, params, .. } => {
                if !self.runs() {
                    self.close();
                }
                Some(Toast::Reason { code, params })
            }
            Event::GroupRejected {
                request,
                code,
                params,
            } => {
                if self.request() != Some(request) {
                    return None;
                }
                self.close();
                Some(Toast::Reason { code, params })
            }
            Event::GroupProgressed { progress } => {
                if self.request() == Some(progress.request) && self.report.is_none() {
                    self.progress = Some(progress);
                }
                None
            }
            Event::GroupFinished { report } => self.finished(*report),
            _ => None,
        }
    }

    /// The group ended. Everything accepted: the popup closes with one toast. Otherwise
    /// it stays, with what was not.
    fn finished(&mut self, report: GroupReport) -> Option<Toast> {
        let current = self
            .confirmation
            .clone()
            .filter(|confirmation| confirmation.request == report.request);
        if let Some(confirmation) = &current
            && report.action == GroupAction::Delete
        {
            let kept: std::collections::BTreeSet<(Option<&str>, &str)> = report
                .refused
                .iter()
                .flat_map(|reason| &reason.objects)
                .chain(&report.not_sent)
                .map(|key| (key.namespace.as_deref(), key.name.as_str()))
                .collect();
            self.deleted = confirmation
                .objects
                .iter()
                .filter(|object| {
                    !kept.contains(&(object.namespace.as_deref(), object.name.as_str()))
                })
                .map(|object| (object.namespace.clone(), object.name.clone()))
                .collect();
        }
        if report.accepted == report.total {
            if current.is_some() {
                self.close();
            }
            return Some(Toast::Group {
                action: report.action,
                kind: report.kind_name,
                count: report.total,
            });
        }
        if current.is_some() {
            self.progress = None;
            self.report = Some(Arc::new(report));
        }
        None
    }
}

// ------------------------------------------------------------------ the popup

/// What the popup of a group shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupStep {
    /// The objects and the consequences: "Annuler" and the action.
    Asking,
    /// The requests go: "Arrêter".
    Sending,
    /// What was not accepted: "Fermer".
    Result,
}

/// The step of the popup of the group, or of a text to create ([`crate::create`]), while
/// there is one.
pub fn step(ui: &ProtectedUi, data: &ProtectedData) -> Option<GroupStep> {
    if let Some(step) = crate::create::step(ui, data) {
        return Some(step);
    }
    let request = data.group.request()?;
    Some(if data.group.report.is_some() {
        GroupStep::Result
    } else if data.group.progress.is_some() || (ui.popup.sent && ui.popup.request == Some(request))
    {
        GroupStep::Sending
    } else {
        GroupStep::Asking
    })
}

/// Where the group is, from the press on its button: nothing answered at first.
pub fn progress(data: &GroupData) -> Option<GroupProgress> {
    let confirmation = data.confirmation.as_ref()?;
    Some(data.progress.unwrap_or(GroupProgress {
        request: confirmation.request,
        total: u32::try_from(confirmation.objects.len()).unwrap_or(u32::MAX),
        accepted: 0,
        refused: 0,
        in_flight: 0,
        stopping: false,
    }))
}

/// Whether "Arrêter" can still hold something back: something is not sent, and nothing
/// stopped the group yet.
pub fn can_stop(ui: &ProtectedUi, data: &ProtectedData) -> bool {
    step(ui, data) == Some(GroupStep::Sending)
        && !ui.popup.stop_sent
        && progress(&data.group).is_some_and(|progress| {
            let sent = progress
                .accepted
                .saturating_add(progress.refused)
                .saturating_add(progress.in_flight);
            !progress.stopping && sent < progress.total
        })
}

/// Whether the group stops: "Arrêter" was pressed, or the host stopped it by itself.
pub fn stopping(ui: &ProtectedUi, data: &GroupData) -> bool {
    ui.popup.stop_sent || data.progress.is_some_and(|progress| progress.stopping)
}

/// The accepted delete of a group: whether the object of the open drawer is one of them
/// (the drawer then closes, as after a single delete). Taken once.
pub fn takes_drawer(ui: &UiState, data: &mut GroupData) -> bool {
    let deleted = std::mem::take(&mut data.deleted);
    ui.detail.as_ref().is_some_and(|detail| {
        ui.protected.group.kind == Some(detail.key.kind)
            && deleted.iter().any(|(namespace, name)| {
                *namespace == detail.key.namespace && *name == detail.key.name
            })
    })
}
