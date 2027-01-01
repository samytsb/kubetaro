//! The actions of an object, as plain data: one model for the action bar of the detail
//! drawer, the menu of a row of a list ([`crate::row_menu`]: "⋮",
//! a right-click, ⇧F10), the "Actions sur …" rows of the palette and the keys ⌘⌫, ⌘E
//! and `⇧F`.
//!
//! # What each kind has
//!
//! Every object the app lists has "Éditer" (⌘E: its YAML tab in edit mode,
//! [`crate::edit`]) and "Supprimer…" (⌘⌫); an owner of the chain (a name-only
//! reference, no API path) and a Helm release (its Secrets are Helm's) have neither. Some
//! kinds add their own actions, which the bar draws left of "Éditer":
//! - a Pod: "Logs" (`l`), "Shell" (`s`) and "Redirection de port…" (`⇧F`);
//! - a Deployment, a StatefulSet, a DaemonSet, a ReplicaSet or a Job: "Logs" (`l`), the
//!   lines of its Pods in one list;
//! - a Service, a Deployment or a StatefulSet: "Redirection de port…" (the dialog of the
//!   host lets the user pick the port);
//! - a Deployment, a StatefulSet or a ReplicaSet: "Mettre à l'échelle…" (a small dialog
//!   with the number of replicas, then the popup of the host, "3 → 5");
//! - a Deployment: "Revenir en arrière…" (the popup of the host, [`crate::rollout`]);
//! - a Deployment, a StatefulSet or a DaemonSet: "Redémarrer…" (the popup of the host,
//!   as `kubectl rollout restart`);
//! - a Node: "Cordonner…" or "Décordonner…" (the one that applies, [`ObjectState`]),
//!   then "Drainer…" (the popup of the host, then `kubectl drain` in a terminal);
//! - a CronJob: "Déclencher…" (a Job now, from its template), then "Suspendre…" or
//!   "Reprendre…" (the one that applies);
//! - a Rollout of Argo Rollouts: the orders of `kubectl argo rollouts` that its state takes
//!   ([`crate::argo_rollout::orders`]): "Promouvoir…" and "Abandonner…" while a version comes,
//!   "Réessayer…" once it was aborted, "Redémarrer…";
//! - a Helm release: "Mettre à jour…" and "Revenir en arrière…", once `helm` was found on this
//!   computer ([`crate::release_changes`]);
//! - a rule of Kyverno or of Gatekeeper: "Changer le mode" and "Faire une exception…", which
//!   only its bar has ([`crate::compliance::order`]);
//! - an Argo CD Application, an ExternalSecret, a Certificate: what their operator carries
//!   out ([`crate::operate`]).
//!
//! The state that picks between two actions comes from what the app holds
//! ([`state_of`]): the detail of the object, else its row of the generic list shown.
//! Unknown, a Node counts as schedulable and a CronJob as running: "Cordonner…" and
//! "Suspendre…" are offered (sending them again changes nothing).
//!
//! "Supprimer…" is always the last action of the bar and of the menu of a row.
//!
//! "Afficher les valeurs" of a Secret is in its Keys section, not on the bar (the
//! palette lists it). The "⋯" menu holds the copy actions only: "Copier le nom", and
//! "Copier la chaîne" (`y`) where a chain applies (a Pod, an ExternalSecret).
//!
//! In the body of the detail, each declared TCP port of an object a forward can target
//! has its own "Rediriger…" ([`forward_port`]: the same dialog, with that remote port
//! chosen, and the same gate as "Redirection de port…"), or "Arrêter" while a forward
//! of that port runs ([`stop_forward`]).
//!
//! # Gates
//!
//! The actions that need the cluster are disabled with a reason ([`block`]): the shell
//! and the drain ([`crate::protected::exec_block`], [`crate::protected::drain_block`]:
//! kubectl talks to the cluster, so they need no connection of the app), the
//! port-forward, the scale, the restart, the cordon, the suspend, the trigger, the edit
//! and the delete ([`crate::protected::block_reason`],
//! [`crate::protected::write_block`], [`crate::protected::edit_block`],
//! [`crate::protected::delete_block`]). The port-forward, the restart, the cordon, the
//! drain, the trigger, the suspend and the delete only ask the host ([`command`]): the
//! host answers with its dialog or its confirmation popup, or why it cannot run. The scale opens its dialog first
//! ([`crate::protected::open_scale`]); its "Continuer…" asks the host. The edit opens
//! the editor of the YAML tab; its "Vérifier…" asks the host. Nothing changes in the
//! cluster before a confirmation popup.

use kd_api::argo_rollout::RolloutOrder;
use kd_api::detail::{DetailSummary, DetailTab, DetailView};
use kd_api::helm::is_release;
use kd_api::helm_change::HelmProgram;
use kd_api::protected::{is_argo_rollout, is_cron_job, is_node};
use kd_api::resources::CellValue;
use kd_api::{Code, Command, Kind, ObjectKey, Params};
use kd_catalog::Locale;

use crate::argo_rollout::RolloutStage;
use crate::keys::{Effect, FocusTarget, open_detail, select_tab};
use crate::protected::{
    ActionKind, ProtectedData, block_reason, delete_block, drain_block, edit_block, exec_block,
    gone_block, write_block,
};
use crate::release_changes::{Wanted, start};
use crate::shortcuts::Stroke;
use crate::source::Frame;
use crate::state::{Region, UiState};

/// An action of an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectAction {
    /// "Logs" (`l`): the detail of a Pod or of a workload on its Logs tab.
    Logs,
    /// "Shell" (`s`): the exec of a Pod (protected).
    Shell,
    /// "Redirection de port…" (`⇧F`): the dialog of the host.
    PortForward,
    /// "Mettre à l'échelle…": the dialog of the replicas, then the confirmation popup
    /// of the host (protected).
    Scale,
    /// "Redémarrer…": the confirmation popup of the host (protected).
    Restart,
    /// "Revenir en arrière…" of a Deployment, to the version before: the confirmation popup
    /// of the host (protected, [`crate::rollout`]). Of a Helm release, the page that compares
    /// its revisions ([`crate::release_changes`]).
    Rollback,
    /// "Mettre à jour…" of a Helm release: the editor of its values and of its chart, in the
    /// detail ([`crate::release_changes`]).
    Upgrade,
    /// "Cordonner…" of a schedulable Node: the confirmation popup of the host
    /// (protected).
    Cordon,
    /// "Décordonner…" of a cordoned Node: the confirmation popup of the host
    /// (protected).
    Uncordon,
    /// "Drainer…" of a Node: the confirmation popup of the host, then `kubectl drain`
    /// in a terminal (protected).
    Drain,
    /// "Déclencher…" of a CronJob: the confirmation popup of the host, which names the
    /// Job it creates (protected).
    Trigger,
    /// "Suspendre…" of a running CronJob: the confirmation popup of the host
    /// (protected).
    Suspend,
    /// "Reprendre…" of a suspended CronJob: the confirmation popup of the host
    /// (protected).
    Resume,
    /// "Actualiser…" of an Argo CD Application: the confirmation popup of the host
    /// (protected), as the four of an operator ([`crate::operate`]).
    Refresh,
    /// "Synchroniser…" of an Argo CD Application.
    Sync,
    /// "Resynchroniser…" of an ExternalSecret.
    Resync,
    /// "Renouveler…" of a Certificate.
    Renew,
    /// An order of a Rollout of Argo Rollouts ("Promouvoir…", "Abandonner…"): the
    /// confirmation popup of the host (protected, [`crate::argo_rollout`]).
    Rollout(RolloutOrder),
    /// "Changer le mode" of a rule: the menu of its modes, then the confirmation popup of the
    /// host (protected, [`crate::compliance::order`]).
    PolicyMode,
    /// "Faire une exception…" of a rule: its form, then the confirmation popup of the host
    /// (protected).
    PolicyExcept,
    /// "Afficher les valeurs": one read of the values of a Secret, in its detail.
    ShowValues,
    /// "Éditer" (⌘E): the YAML tab of the detail in edit mode; its "Vérifier…" opens the
    /// confirmation popup of the host (protected).
    Edit,
    /// "Supprimer…" (⌘⌫): the confirmation popup of the host (protected).
    Delete,
    /// "Copier le nom".
    CopyName,
    /// "Copier la chaîne" (`y`).
    CopyChain,
}

/// Where an action is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A button of the action bar (the header of the detail drawer).
    Bar,
    /// In the body of the detail ("Afficher les valeurs" in the Keys section).
    Body,
    /// An item of the "⋯" menu.
    Menu,
}

impl ObjectAction {
    /// Where it is drawn.
    pub fn place(self) -> Place {
        match self {
            ObjectAction::Logs
            | ObjectAction::Shell
            | ObjectAction::PortForward
            | ObjectAction::Scale
            | ObjectAction::Restart
            | ObjectAction::Rollback
            | ObjectAction::Upgrade
            | ObjectAction::Cordon
            | ObjectAction::Uncordon
            | ObjectAction::Drain
            | ObjectAction::Trigger
            | ObjectAction::Suspend
            | ObjectAction::Resume
            | ObjectAction::Refresh
            | ObjectAction::Sync
            | ObjectAction::Resync
            | ObjectAction::Renew
            | ObjectAction::Rollout(_)
            | ObjectAction::PolicyMode
            | ObjectAction::PolicyExcept
            | ObjectAction::Edit
            | ObjectAction::Delete => Place::Bar,
            ObjectAction::ShowValues => Place::Body,
            ObjectAction::CopyName | ObjectAction::CopyChain => Place::Menu,
        }
    }

    /// The check that may disable it ([`block`]); `None`: always enabled.
    pub fn gate(self) -> Option<ActionKind> {
        match self {
            ObjectAction::Shell => Some(ActionKind::Exec),
            ObjectAction::PortForward => Some(ActionKind::PortForward),
            ObjectAction::Scale => Some(ActionKind::Scale),
            ObjectAction::Restart => Some(ActionKind::Restart),
            ObjectAction::Rollback => Some(ActionKind::Rollback),
            ObjectAction::Upgrade => Some(ActionKind::Upgrade),
            ObjectAction::Cordon | ObjectAction::Uncordon => Some(ActionKind::Cordon),
            ObjectAction::Drain => Some(ActionKind::Drain),
            ObjectAction::Trigger => Some(ActionKind::Trigger),
            ObjectAction::Suspend | ObjectAction::Resume => Some(ActionKind::Suspend),
            ObjectAction::Refresh => Some(ActionKind::Refresh),
            ObjectAction::Sync => Some(ActionKind::Sync),
            ObjectAction::Resync => Some(ActionKind::Resync),
            ObjectAction::Renew => Some(ActionKind::Renew),
            ObjectAction::Rollout(_) => Some(ActionKind::Rollout),
            ObjectAction::PolicyMode | ObjectAction::PolicyExcept => Some(ActionKind::Policy),
            ObjectAction::Edit => Some(ActionKind::Edit),
            ObjectAction::Delete => Some(ActionKind::Delete),
            ObjectAction::Logs
            | ObjectAction::ShowValues
            | ObjectAction::CopyName
            | ObjectAction::CopyChain => None,
        }
    }

    /// Its key, where it has one.
    pub fn stroke(self) -> Option<Stroke> {
        match self {
            ObjectAction::Logs => Some(Stroke::Char("l")),
            ObjectAction::Shell => Some(Stroke::Char("s")),
            ObjectAction::PortForward => Some(Stroke::Shift("F")),
            ObjectAction::Edit => Some(Stroke::Command("E")),
            ObjectAction::Delete => Some(Stroke::CommandBackspace),
            ObjectAction::CopyChain => Some(Stroke::Char("y")),
            ObjectAction::Scale
            | ObjectAction::Restart
            | ObjectAction::Rollback
            | ObjectAction::Upgrade
            | ObjectAction::Cordon
            | ObjectAction::Uncordon
            | ObjectAction::Drain
            | ObjectAction::Trigger
            | ObjectAction::Suspend
            | ObjectAction::Resume
            | ObjectAction::Refresh
            | ObjectAction::Sync
            | ObjectAction::Resync
            | ObjectAction::Renew
            | ObjectAction::Rollout(_)
            | ObjectAction::PolicyMode
            | ObjectAction::PolicyExcept
            | ObjectAction::ShowValues
            | ObjectAction::CopyName => None,
        }
    }
}

/// What the app holds about an object that picks between two actions: "Cordonner…" or
/// "Décordonner…", "Suspendre…" or "Reprendre…"; the orders a Rollout takes; and whether a
/// Helm release has its own.
/// Unknown is the default: a Node schedulable, a CronJob running, no `helm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObjectState {
    /// The Node is cordoned (`spec.unschedulable`).
    pub cordoned: bool,
    /// The CronJob is suspended (`spec.suspend`).
    pub suspended: bool,
    /// `helm` is on this computer, for a Helm release.
    pub helm: bool,
    /// Where a Rollout of Argo Rollouts stands.
    pub rollout: RolloutStage,
}

/// The label of the field of the summary of a Node that says it is cordoned (the hook
/// of kd-core names its fields by their catalog key).
const NODE_CORDONED_FIELD: &str = "kinds.field.node_cordoned";

/// The label of the `spec.suspend` field of the summary of a CronJob.
const SUSPEND_FIELD: &str = "kinds.field.suspend";

/// The marker of a cordoned Node in its `Status` (`Ready,SchedulingDisabled`).
const SCHEDULING_DISABLED: &str = "SchedulingDisabled";

/// The state of `key` the app holds: its detail (`detail`, when it is the detail of
/// `key`: the "SchedulingDisabled" field of a Node, the "Suspendu" field of a
/// CronJob, where a Rollout stands), else its row of the generic list shown (the `Status` of a
/// Node, the `Suspend` of a CronJob, the `Phase` of a Rollout). No request is made for it.
pub fn state_of(frame: &Frame, detail: Option<&DetailView>, key: &ObjectKey) -> ObjectState {
    if is_release(key.kind) {
        return ObjectState {
            helm: frame.helm == HelmProgram::Found,
            ..ObjectState::default()
        };
    }
    if is_argo_rollout(key.kind) {
        return ObjectState {
            rollout: crate::argo_rollout::stage_of(frame, detail, key),
            ..ObjectState::default()
        };
    }
    let node = is_node(key.kind);
    let cron_job = is_cron_job(key.kind);
    if !node && !cron_job {
        return ObjectState::default();
    }
    let summary = detail
        .filter(|detail| &detail.key == key)
        .and_then(|detail| match &detail.summary {
            DetailSummary::Resource(summary) => Some(summary),
            _ => None,
        });
    if let Some(summary) = summary {
        let field = |label: &str| summary.fields.iter().find(|field| field.label == label);
        return ObjectState {
            cordoned: node && field(NODE_CORDONED_FIELD).is_some(),
            suspended: cron_job
                && field(SUSPEND_FIELD).is_some_and(|field| field.value.trim() == "true"),
            ..ObjectState::default()
        };
    }
    let view = &frame.kind_view;
    let Some(row) = view.table.rows.iter().find(|row| &row.key == key) else {
        return ObjectState::default();
    };
    let cell = |name: &str| row.cell_named(&view.columns, name);
    ObjectState {
        cordoned: node
            && matches!(cell("Status"), Some(CellValue::Text(status))
                if status.split(',').any(|part| part.trim() == SCHEDULING_DISABLED)),
        suspended: cron_job
            && match cell("Suspend") {
                Some(CellValue::Bool(suspended)) => *suspended,
                Some(CellValue::Text(text)) => text.trim().eq_ignore_ascii_case("true"),
                _ => false,
            },
        ..ObjectState::default()
    }
}

/// The actions of `key` as the app knows it now ([`state_of`]): [`of_in`].
pub fn of_held(frame: &Frame, detail: Option<&DetailView>, key: &ObjectKey) -> Vec<ObjectAction> {
    of_in(key, state_of(frame, detail, key))
}

/// The actions of `key` in its default state ([`ObjectState::default`]): [`of_in`].
pub fn of(key: &ObjectKey) -> Vec<ObjectAction> {
    of_in(key, ObjectState::default())
}

/// The actions of `key` in `state`, in order: the kind's own (Logs, Shell,
/// port-forward, scale, restart, rollback, cordon or uncordon and drain, trigger and suspend or
/// resume, the values of a Secret), then Edit and Delete, then the copies.
pub fn of_in(key: &ObjectKey, state: ObjectState) -> Vec<ObjectAction> {
    let mut actions = Vec::new();
    if has_logs(key) {
        actions.push(ObjectAction::Logs);
    }
    if key.kind == Kind::Pod {
        actions.push(ObjectAction::Shell);
    }
    if crate::port_forward::offered(key) {
        actions.push(ObjectAction::PortForward);
    }
    // A namespaced workload of `apps` (kd-api decides which kinds).
    if key.namespace.is_some() && kd_api::protected::scalable(key.kind) {
        actions.push(ObjectAction::Scale);
    }
    if key.namespace.is_some() && kd_api::protected::restartable(key.kind) {
        actions.push(ObjectAction::Restart);
    }
    if key.namespace.is_some() && kd_api::protected::is_deployment(key.kind) {
        actions.push(ObjectAction::Rollback);
    }
    // A Node (cluster-scoped), a CronJob of `batch` (namespaced): kd-api decides.
    if key.namespace.is_none() && is_node(key.kind) {
        actions.push(if state.cordoned {
            ObjectAction::Uncordon
        } else {
            ObjectAction::Cordon
        });
        actions.push(ObjectAction::Drain);
    }
    if key.namespace.is_some() && is_cron_job(key.kind) {
        actions.push(ObjectAction::Trigger);
        actions.push(if state.suspended {
            ObjectAction::Resume
        } else {
            ObjectAction::Suspend
        });
    }
    if is_release(key.kind) && state.helm {
        actions.extend([ObjectAction::Upgrade, ObjectAction::Rollback]);
    }
    actions.extend(crate::operate::actions(key));
    if key.namespace.is_some() && is_argo_rollout(key.kind) {
        let orders = crate::argo_rollout::orders(state.rollout);
        actions.extend(orders.iter().copied().map(ObjectAction::Rollout));
    }
    if key.kind == Kind::Secret {
        actions.push(ObjectAction::ShowValues);
    }
    // Every object the app lists has a YAML tab, and can be edited and deleted (the
    // API server decides what is mutable); an owner has no API path, and a Helm release
    // is read from its Secrets: only `helm` changes it.
    if key.kind != Kind::Owner && !is_release(key.kind) {
        actions.extend([ObjectAction::Edit, ObjectAction::Delete]);
    }
    actions.push(ObjectAction::CopyName);
    if crate::keys::has_chain(key) {
        actions.push(ObjectAction::CopyChain);
    }
    actions
}

/// Whether `key` has logs to read: a Pod, or a workload whose Pods are read together
/// (kd-api decides which kinds).
pub fn has_logs(key: &ObjectKey) -> bool {
    key.namespace.is_some() && kd_api::detail::has_logs(key.kind)
}

/// The actions of `key` drawn at `place`, in order.
pub fn placed(key: &ObjectKey, place: Place) -> Vec<ObjectAction> {
    of(key)
        .into_iter()
        .filter(|action| action.place() == place)
        .collect()
}

/// Whether `key` has `action` in one of its states ("Décordonner…" of any Node).
pub fn has(key: &ObjectKey, action: ObjectAction) -> bool {
    let changed = ObjectState {
        cordoned: true,
        suspended: true,
        helm: true,
        ..ObjectState::default()
    };
    // The cluster has the last word on what a Rollout takes.
    if matches!(action, ObjectAction::Rollout(_)) {
        return key.namespace.is_some() && is_argo_rollout(key.kind);
    }
    of(key).contains(&action) || of_in(key, changed).contains(&action)
}

/// Why `action` of `key` is disabled: the object is gone, an identity not confirmed, offline
/// (any action but the shell and the drain), a refusal of the host for this object (a shell, a
/// drain, a scale, a restart, a cordon, a suspend, a trigger, an edit or a delete: a
/// kind it does not apply to, an unknown uid, kubectl missing…). `None`: enabled.
pub fn block(
    frame: &Frame,
    data: &ProtectedData,
    key: &ObjectKey,
    action: ObjectAction,
) -> Option<(Code, Params)> {
    let gate = action.gate()?;
    if let Some(gone) = gone_block(frame, data, key) {
        return Some(gone);
    }
    if frame.changing.contains(key) {
        return Some((Code::ProtectedReleaseBusy, Params::new()));
    }
    match gate {
        ActionKind::Upgrade => block_reason(frame, ActionKind::Upgrade),
        ActionKind::Exec => exec_block(frame, data, key),
        ActionKind::Delete => delete_block(frame, data, key),
        ActionKind::Edit => edit_block(frame, data, key),
        ActionKind::PortForward => block_reason(frame, ActionKind::PortForward),
        ActionKind::Drain => drain_block(frame, data, key),
        kind @ (ActionKind::Scale
        | ActionKind::Restart
        | ActionKind::Rollback
        | ActionKind::Cordon
        | ActionKind::Suspend
        | ActionKind::Trigger
        | ActionKind::Refresh
        | ActionKind::Sync
        | ActionKind::Resync
        | ActionKind::Renew
        | ActionKind::Rollout
        | ActionKind::Policy) => write_block(frame, data, key, kind),
    }
}

/// The request an action sends to the host: the port-forward dialog, the confirmation
/// popup of a restart, a cordon or an uncordon, a drain (its script prints its lines in
/// `language`, the language the UI shows), a trigger, a suspend or a resume, or a
/// delete. `None` for the others (they act in the UI; the scale asks the host from its
/// dialog, the edit from its editor, [`crate::edit::check`]).
pub fn command(key: &ObjectKey, action: ObjectAction, language: Locale) -> Option<Command> {
    use crate::protected::{
        cordon_request, delete_request, drain_request, restart_request, suspend_request,
        trigger_request,
    };
    match action {
        ObjectAction::PortForward => Some(crate::port_forward::request(key, None, None)),
        ObjectAction::Restart => Some(restart_request(key)),
        // The page of the release prepares it first.
        ObjectAction::Rollback if is_release(key.kind) => None,
        ObjectAction::Rollback => Some(crate::rollout::request(key, None)),
        ObjectAction::Cordon => Some(cordon_request(key, true)),
        ObjectAction::Uncordon => Some(cordon_request(key, false)),
        ObjectAction::Drain => Some(drain_request(key, language)),
        ObjectAction::Trigger => Some(trigger_request(key)),
        ObjectAction::Suspend => Some(suspend_request(key, true)),
        ObjectAction::Resume => Some(suspend_request(key, false)),
        ObjectAction::Delete => Some(delete_request(key)),
        _ => crate::operate::request(key, action),
    }
}

/// Where an action bar is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// The action bar of the detail drawer.
    Detail,
    /// The menu of a row of a list ([`crate::row_menu`]).
    Row,
}

/// A click on the bar button `action` of `key` on `surface` (or on that item of the menu
/// of a row). The menus close. A click that is the second half of the double click
/// that opened the drawer does nothing
/// ([`UiState::detail_click_guarded`], [`UiState::drawer_click_origin`]): it would
/// land on a button the user never saw (the menu of a row is never under such a click:
/// it opens on its own click). "Logs" shows the Logs tab of the detail, or opens the
/// drawer there from a row; "Shell" starts the exec flow
/// ([`crate::protected::exec_click`], [`crate::keys::start_exec`]); "Éditer" shows the
/// YAML tab in edit mode ([`crate::edit::start`]); "Mettre à l'échelle…" opens its
/// dialog ([`crate::protected::open_scale`]); "Redirection de port…", "Redémarrer…",
/// "Revenir en arrière…", "Cordonner…", "Décordonner…", "Drainer…", "Déclencher…", "Suspendre…",
/// "Reprendre…" and "Supprimer…" only ask the host ([`command`]). The commands of a row
/// carry the generation of its table ([`crate::row_menu::RowMenu::table`]).
pub fn click(
    ui: &mut UiState,
    surface: Surface,
    key: &ObjectKey,
    action: ObjectAction,
) -> Vec<Effect> {
    let table = match (surface, &ui.row_menu) {
        (Surface::Row, Some(menu)) => menu.table,
        _ => ui.active_table(),
    };
    if surface != Surface::Row
        && (ui.drawer_click_origin().is_some()
            || (surface == Surface::Detail && action.gate().is_some() && ui.detail_click_guarded()))
    {
        return Vec::new();
    }
    close_menus(ui);
    match action {
        ObjectAction::Logs => match surface {
            Surface::Detail => {
                let mut effects = select_tab(ui, table, DetailTab::Logs);
                ui.focus = Region::Detail;
                effects.push(Effect::Focus(FocusTarget::Detail));
                effects
            }
            Surface::Row => open_detail(ui, table, key.clone(), DetailTab::Logs),
        },
        ObjectAction::Shell => match surface {
            Surface::Row => crate::keys::start_exec(ui, table, key.clone()),
            Surface::Detail => crate::protected::exec_click(ui, key.clone()),
        },
        ObjectAction::Edit => crate::edit::start(ui, table, key.clone()),
        ObjectAction::Scale => crate::protected::open_scale(ui, key),
        ObjectAction::Upgrade => start(ui, table, key.clone(), Wanted::Upgrade),
        ObjectAction::Rollback if is_release(key.kind) => {
            start(ui, table, key.clone(), Wanted::Rollback { to: None })
        }
        _ => command(key, action, ui.language)
            .map(|command| vec![Effect::Send { table, command }])
            .unwrap_or_default(),
    }
}

/// A click on "Rediriger…" of the declared port `port` of `key` (the Ports section of
/// the detail, a container of a Pod): it asks the host for the port-forward dialog with
/// that remote port chosen, as "Redirection de port…" does without one. The menus
/// close. Ignored while the click guard of a detail just opened runs.
pub fn forward_port(ui: &mut UiState, key: &ObjectKey, port: u16) -> Vec<Effect> {
    if ui.drawer_click_origin().is_some() || ui.detail_click_guarded() {
        return Vec::new();
    }
    close_menus(ui);
    let table = ui.active_table();
    vec![Effect::Send {
        table,
        command: crate::port_forward::request(key, Some(port), None),
    }]
}

/// A click on "Arrêter" of a port whose forward `id` runs: the host stops it (as the
/// Stop button of its row on the page of the port-forwards,
/// [`crate::ui::port_forward::page`]). The menus close.
pub fn stop_forward(ui: &mut UiState, id: u64) -> Vec<Effect> {
    close_menus(ui);
    let table = ui.active_table();
    let mut effects = vec![Effect::Send {
        table,
        command: Command::StopPortForward { id },
    }];
    effects.extend(crate::keys::focus_back(ui));
    effects
}

/// Closes the "⋯" menus of the issue pane and of the drawer, and the menu of a row.
fn close_menus(ui: &mut UiState) {
    ui.row_menu = None;
    ui.pane.menu = false;
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu = false;
        detail.why_menu = false;
        detail.mode_menu = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::protected::ProtectedAction;
    use kd_api::resources::ResourceId;

    fn resource(group: &str, plural: &str, name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::Resource(ResourceId::of(group, plural)), "web", name)
    }

    #[test]
    fn each_kind_has_its_actions_in_order() {
        use ObjectAction::*;
        let pod = ObjectKey::namespaced(Kind::Pod, "web", "api-0");
        assert_eq!(
            of(&pod),
            vec![Logs, Shell, PortForward, Edit, Delete, CopyName, CopyChain]
        );
        assert_eq!(
            placed(&pod, Place::Bar),
            vec![Logs, Shell, PortForward, Edit, Delete]
        );
        assert_eq!(placed(&pod, Place::Menu), vec![CopyName, CopyChain]);
        let service = resource("", "services", "api");
        assert_eq!(
            placed(&service, Place::Bar),
            vec![PortForward, Edit, Delete]
        );
        assert_eq!(placed(&service, Place::Menu), vec![CopyName]);
        // The workloads: the logs of their Pods, scale and restart where kubectl has them, the
        // rollback of a Deployment only, Delete last.
        assert_eq!(
            placed(&resource("apps", "deployments", "api"), Place::Bar),
            vec![Logs, PortForward, Scale, Restart, Rollback, Edit, Delete]
        );
        assert_eq!(
            placed(&resource("apps", "statefulsets", "db"), Place::Bar),
            vec![Logs, PortForward, Scale, Restart, Edit, Delete]
        );
        let daemon_set = resource("apps", "daemonsets", "agent");
        assert_eq!(
            placed(&daemon_set, Place::Bar),
            vec![Logs, Restart, Edit, Delete]
        );
        let job = resource("batch", "jobs", "load-29384");
        assert_eq!(placed(&job, Place::Bar), vec![Logs, Edit, Delete]);
        let replica_set = resource("apps", "replicasets", "api-7d9f8c6b5");
        assert_eq!(
            placed(&replica_set, Place::Bar),
            vec![Logs, Scale, Edit, Delete]
        );
        // Another group with the same plural has neither.
        let other = resource("example.com", "deployments", "api");
        assert_eq!(placed(&other, Place::Bar), vec![Edit, Delete]);
        // A kind with no action of its own: Edit and Delete, on every listed kind (each
        // has a YAML tab).
        let config_map = ObjectKey::namespaced(Kind::ConfigMap, "web", "settings");
        assert_eq!(placed(&config_map, Place::Bar), vec![Edit, Delete]);
        // The built-in kinds the sidebar lists since step 12 are read-only lists with
        // the common actions: a ReplicationController has no Scale (kd-api scales the
        // `apps` workloads only), a cluster-scoped kind is the same.
        let cluster = |group: &str, plural: &str, name: &str| {
            ObjectKey::cluster(Kind::Resource(ResourceId::of(group, plural)), name)
        };
        for key in [
            resource("", "replicationcontrollers", "legacy"),
            resource("", "endpoints", "api"),
            resource("coordination.k8s.io", "leases", "kube-scheduler"),
            cluster(
                "certificates.k8s.io",
                "certificatesigningrequests",
                "csr-7x2",
            ),
            cluster(
                "admissionregistration.k8s.io",
                "validatingwebhookconfigurations",
                "cert-manager-webhook",
            ),
            cluster("flowcontrol.apiserver.k8s.io", "flowschemas", "exempt"),
        ] {
            assert_eq!(placed(&key, Place::Bar), vec![Edit, Delete], "{key:?}");
            assert_eq!(placed(&key, Place::Menu), vec![CopyName], "{key:?}");
        }
        // A Secret: its values in its Keys section, never on the bar.
        let secret = ObjectKey::namespaced(Kind::Secret, "web", "token");
        assert_eq!(placed(&secret, Place::Bar), vec![Edit, Delete]);
        assert_eq!(placed(&secret, Place::Body), vec![ShowValues]);
        // An ExternalSecret: its chain to copy.
        let es = ObjectKey::namespaced(Kind::ExternalSecret, "web", "token");
        assert_eq!(placed(&es, Place::Menu), vec![CopyName, CopyChain]);
        // An owner of the chain (no API path): nothing on the bar.
        let owner = ObjectKey::namespaced(Kind::Owner, "web", "api-7d9f8c6b5");
        assert!(placed(&owner, Place::Bar).is_empty());
        assert!(!has(&owner, Delete) && !has(&owner, Edit));
    }

    #[test]
    fn port_forward_and_delete_only_ask_the_host() {
        let service = resource("", "services", "api");
        let mut detail =
            crate::state::DetailUi::new(service.clone(), DetailTab::Overview, Region::Table);
        detail.menu = true;
        let mut ui = UiState {
            detail: Some(detail),
            ..UiState::default()
        };
        let table = ui.active_table();
        assert_eq!(
            click(
                &mut ui,
                Surface::Detail,
                &service,
                ObjectAction::PortForward
            ),
            vec![Effect::Send {
                table,
                command: Command::RequestPortForward {
                    object: service.clone(),
                    remote_port: None,
                    local_port: None,
                },
            }]
        );
        assert!(
            ui.detail.as_ref().is_some_and(|detail| !detail.menu),
            "the menu closed"
        );
        assert_eq!(
            click(&mut ui, Surface::Detail, &service, ObjectAction::Delete),
            vec![Effect::Send {
                table,
                command: Command::RequestProtectedAction {
                    action: ProtectedAction::Delete {
                        object: service.clone(),
                    },
                },
            }]
        );
    }

    #[test]
    fn restart_asks_the_host_and_scale_opens_its_dialog_first() {
        let deployment = resource("apps", "deployments", "api");
        let mut ui = UiState::default();
        let table = ui.active_table();
        assert_eq!(
            click(&mut ui, Surface::Row, &deployment, ObjectAction::Restart),
            vec![Effect::Send {
                table,
                command: Command::RequestProtectedAction {
                    action: ProtectedAction::Restart {
                        object: deployment.clone(),
                    },
                },
            }]
        );
        // The scale sends nothing: its dialog opens, empty until the replicas are known.
        assert!(click(&mut ui, Surface::Row, &deployment, ObjectAction::Scale).is_empty());
        let dialog = ui.protected.scale.clone().expect("the scale dialog");
        assert_eq!(dialog.object, deployment);
        assert_eq!(dialog.value, "");
        assert_eq!(command(&deployment, ObjectAction::Scale, Locale::Fr), None);
    }

    fn node() -> ObjectKey {
        ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "worker-1")
    }

    fn cron_job() -> ObjectKey {
        resource("batch", "cronjobs", "backup")
    }

    /// The summary of the detail of `key` with `fields` (label, value).
    fn detail_with(key: &ObjectKey, fields: &[(&str, &str)]) -> DetailView {
        let mut detail = crate::fixture::resource_detail(
            key.clone(),
            fields
                .iter()
                .map(|(label, value)| kd_api::resources::SummaryField {
                    label: label.to_string(),
                    value: value.to_string(),
                })
                .collect(),
            None,
        );
        detail.key = key.clone();
        detail
    }

    #[test]
    fn a_node_and_a_cron_job_show_the_action_of_their_state() {
        use ObjectAction::*;
        let cordoned = ObjectState {
            cordoned: true,
            ..ObjectState::default()
        };
        let suspended = ObjectState {
            suspended: true,
            ..ObjectState::default()
        };
        assert_eq!(
            placed(&node(), Place::Bar),
            vec![Cordon, Drain, Edit, Delete]
        );
        assert_eq!(
            of_in(&node(), cordoned),
            vec![Uncordon, Drain, Edit, Delete, CopyName]
        );
        assert_eq!(
            placed(&cron_job(), Place::Bar),
            vec![Trigger, Suspend, Edit, Delete]
        );
        assert_eq!(
            of_in(&cron_job(), suspended),
            vec![Trigger, Resume, Edit, Delete, CopyName]
        );
        // `has` knows both of a pair; a namespaced "Node", a cluster-scoped "CronJob" or
        // a CronJob of another group has none.
        assert!(has(&node(), Uncordon) && has(&node(), Cordon));
        assert!(has(&cron_job(), Resume) && !has(&node(), Trigger));
        let namespaced_node = resource("", "nodes", "worker-1");
        assert_eq!(placed(&namespaced_node, Place::Bar), vec![Edit, Delete]);
        let cluster_cron = ObjectKey::cluster(
            Kind::Resource(ResourceId::of("batch", "cronjobs")),
            "backup",
        );
        assert_eq!(placed(&cluster_cron, Place::Bar), vec![Edit, Delete]);
        assert_eq!(
            placed(&resource("example.com", "cronjobs", "backup"), Place::Bar),
            vec![Edit, Delete]
        );
        // The gates: each its own kind.
        assert_eq!(Cordon.gate(), Some(ActionKind::Cordon));
        assert_eq!(Uncordon.gate(), Some(ActionKind::Cordon));
        assert_eq!(Drain.gate(), Some(ActionKind::Drain));
        assert_eq!(Trigger.gate(), Some(ActionKind::Trigger));
        assert_eq!(Resume.gate(), Some(ActionKind::Suspend));
    }

    #[test]
    fn the_state_comes_from_the_detail_then_the_row() {
        use kd_api::resources::{ColumnDef, ColumnType, GenericRow, KindView};
        let mut frame = crate::source::Source::fixture(crate::fixture::screen_two()).frame();
        // Nothing held: the default state.
        assert_eq!(state_of(&frame, None, &node()), ObjectState::default());
        // The detail of the Node: its "SchedulingDisabled" field.
        let detail = detail_with(
            &node(),
            &[
                ("kinds.field.node_status", "Ready,SchedulingDisabled"),
                ("kinds.field.node_cordoned", "SchedulingDisabled"),
            ],
        );
        assert!(state_of(&frame, Some(&detail), &node()).cordoned);
        let plain = detail_with(&node(), &[("kinds.field.node_status", "Ready")]);
        assert!(!state_of(&frame, Some(&plain), &node()).cordoned);
        // The detail of another object says nothing about this one.
        assert!(!state_of(&frame, Some(&detail), &cron_job()).suspended);
        let detail = detail_with(&cron_job(), &[("kinds.field.suspend", "true")]);
        assert!(state_of(&frame, Some(&detail), &cron_job()).suspended);
        // Else the row of the list shown: `Status` of a Node, `Suspend` of a CronJob.
        let row = |key: ObjectKey, cell: CellValue| GenericRow {
            key: key.clone(),
            uid: None,
            resource_version: None,
            cells: vec![CellValue::Text(key.name.clone()), cell],
            primary_cells: 2,
            created_at: None,
            deleting_at: None,
            severity: kd_api::rows::Severity::Healthy,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        };
        let view_of = |column: &str, row: GenericRow| {
            let mut view = KindView::closed();
            view.columns = ["Name", column]
                .into_iter()
                .map(|name| ColumnDef {
                    name: name.to_string(),
                    column_type: ColumnType::String,
                    format: String::new(),
                    priority: 0,
                })
                .collect();
            view.table.rows.push_back_mut(row);
            std::sync::Arc::new(view)
        };
        frame.kind_view = view_of(
            "Status",
            row(
                node(),
                CellValue::Text("Ready,SchedulingDisabled".to_string()),
            ),
        );
        assert!(state_of(&frame, None, &node()).cordoned);
        assert_eq!(
            of_held(&frame, None, &node())[0],
            ObjectAction::Uncordon,
            "the button of its state"
        );
        frame.kind_view = view_of("Suspend", row(cron_job(), CellValue::Bool(true)));
        assert!(state_of(&frame, None, &cron_job()).suspended);
        frame.kind_view = view_of("Suspend", row(cron_job(), CellValue::Bool(false)));
        assert!(!state_of(&frame, None, &cron_job()).suspended);
    }

    #[test]
    fn cordon_drain_trigger_and_suspend_only_ask_the_host() {
        let mut ui = UiState {
            language: Locale::Fr,
            ..UiState::default()
        };
        let table = ui.active_table();
        let asked = |action: ProtectedAction| {
            vec![Effect::Send {
                table,
                command: Command::RequestProtectedAction { action },
            }]
        };
        let cases = [
            (
                node(),
                ObjectAction::Cordon,
                ProtectedAction::Cordon {
                    object: node(),
                    unschedulable: true,
                },
            ),
            (
                node(),
                ObjectAction::Uncordon,
                ProtectedAction::Cordon {
                    object: node(),
                    unschedulable: false,
                },
            ),
            (
                node(),
                ObjectAction::Drain,
                ProtectedAction::Drain {
                    object: node(),
                    language: "fr".to_string(),
                },
            ),
            (
                cron_job(),
                ObjectAction::Trigger,
                ProtectedAction::Trigger { object: cron_job() },
            ),
            (
                cron_job(),
                ObjectAction::Suspend,
                ProtectedAction::Suspend {
                    object: cron_job(),
                    suspend: true,
                },
            ),
            (
                cron_job(),
                ObjectAction::Resume,
                ProtectedAction::Suspend {
                    object: cron_job(),
                    suspend: false,
                },
            ),
        ];
        for (key, action, expected) in cases {
            // One request to the host, nothing else: the popup of the host comes
            // before anything reaches the cluster.
            assert_eq!(
                click(&mut ui, Surface::Row, &key, action),
                asked(expected.clone()),
                "{action:?}"
            );
            assert_eq!(
                command(&key, action, Locale::Fr),
                Some(Command::RequestProtectedAction { action: expected })
            );
        }
    }

    #[test]
    fn a_rollout_takes_the_orders_of_where_it_stands_before_edit_and_delete() {
        use crate::fixture::argo_rollout::{aborted, canary, detail, rollout};
        use kd_api::argo_rollout::RolloutOrder;
        let screen = crate::fixture::screen_two();
        let frame = crate::source::Source::fixture(screen).frame();
        let of = |depth| {
            of_in(
                &rollout(),
                state_of(&frame, Some(&detail(depth)), &rollout()),
            )
        };
        let moves = of(canary());
        let orders: Vec<RolloutOrder> = moves
            .iter()
            .filter_map(|action| match action {
                ObjectAction::Rollout(order) => Some(*order),
                _ => None,
            })
            .collect();
        assert_eq!(
            orders,
            [
                RolloutOrder::Promote,
                RolloutOrder::Abort,
                RolloutOrder::PromoteFull,
                RolloutOrder::Restart
            ]
        );
        let place = |action| moves.iter().position(|other| *other == action);
        let restart = place(ObjectAction::Rollout(RolloutOrder::Restart));
        assert!(restart < place(ObjectAction::Edit));
        assert!(place(ObjectAction::Edit) < place(ObjectAction::Delete));
        assert!(!of(aborted()).contains(&ObjectAction::Rollout(RolloutOrder::Promote)));
        // A click asks the host for its popup, and sends nothing else.
        let mut ui = UiState::default();
        let order = ObjectAction::Rollout(RolloutOrder::Abort);
        let effects = click(&mut ui, Surface::Row, &rollout(), order);
        assert_eq!(
            effects.iter().find_map(|effect| match effect {
                Effect::Send { command, .. } => Some(command.clone()),
                _ => None,
            }),
            Some(crate::argo_rollout::request(
                &rollout(),
                RolloutOrder::Abort
            ))
        );
    }

    #[test]
    fn the_drain_needs_no_connection_and_the_writes_do() {
        use kd_api::connection::ConnectionState;
        let live = || crate::protected::fixture::live_fixture(detail_with(&node(), &[]));
        let mut offline = live();
        offline.status.connection.state = ConnectionState::Offline;
        let frame = crate::source::Source::fixture(offline).frame();
        let data = ProtectedData::default();
        assert_eq!(block(&frame, &data, &node(), ObjectAction::Drain), None);
        for (key, action) in [
            (node(), ObjectAction::Cordon),
            (node(), ObjectAction::Uncordon),
            (cron_job(), ObjectAction::Trigger),
            (cron_job(), ObjectAction::Suspend),
        ] {
            assert_eq!(
                block(&frame, &data, &key, action).map(|(code, _)| code),
                Some(Code::ProtectedOffline),
                "{action:?}"
            );
        }
        // A refusal of the host disables that action of that object only.
        let frame = crate::source::Source::fixture(live()).frame();
        let mut data = ProtectedData {
            unavailable: Some(crate::protected::Unavailable {
                action: ProtectedAction::Drain {
                    object: node(),
                    language: "fr".to_string(),
                },
                code: Code::ExecKubectlNotFound,
                params: Params::new(),
            }),
            ..ProtectedData::default()
        };
        assert_eq!(
            block(&frame, &data, &node(), ObjectAction::Drain).map(|(code, _)| code),
            Some(Code::ExecKubectlNotFound)
        );
        assert_eq!(block(&frame, &data, &node(), ObjectAction::Cordon), None);
        data.unavailable = Some(crate::protected::Unavailable {
            action: ProtectedAction::Trigger { object: cron_job() },
            code: Code::ProtectedUidUnknown,
            params: Params::new(),
        });
        assert!(block(&frame, &data, &cron_job(), ObjectAction::Trigger).is_some());
        assert_eq!(
            block(&frame, &data, &cron_job(), ObjectAction::Suspend),
            None
        );
    }

    #[test]
    fn the_second_click_of_the_double_click_that_opened_the_detail_does_nothing() {
        let service = resource("", "services", "api");
        let t0 = std::time::Instant::now();
        let mut ui = UiState {
            clock: crate::state::Clock::Fixed(t0),
            ..UiState::default()
        };
        let mut detail =
            crate::state::DetailUi::new(service.clone(), DetailTab::Overview, Region::Table);
        detail.opened_at = Some(t0);
        ui.detail = Some(detail);
        assert!(click(&mut ui, Surface::Detail, &service, ObjectAction::Delete).is_empty());
        assert!(
            click(
                &mut ui,
                Surface::Detail,
                &service,
                ObjectAction::PortForward
            )
            .is_empty()
        );
        // "Rediriger…" of one port of the body too.
        assert!(forward_port(&mut ui, &service, 80).is_empty());
        ui.clock = crate::state::Clock::Fixed(t0 + crate::state::CLICK_GUARD);
        assert_eq!(
            click(&mut ui, Surface::Detail, &service, ObjectAction::Delete).len(),
            1
        );
        let table = ui.active_table();
        assert_eq!(
            forward_port(&mut ui, &service, 80),
            vec![Effect::Send {
                table,
                command: Command::RequestPortForward {
                    object: service.clone(),
                    remote_port: Some(80),
                    local_port: None,
                },
            }]
        );
        assert_eq!(
            stop_forward(&mut ui, 7),
            vec![
                Effect::Send {
                    table,
                    command: Command::StopPortForward { id: 7 },
                },
                Effect::Focus(FocusTarget::of_region(ui.focus)),
            ]
        );
    }
}
