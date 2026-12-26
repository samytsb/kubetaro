//! The host side of the protected actions: the confirmation, exec, delete, edit, scale,
//! restart, cordon, suspend, trigger and drain. Private: it uses kd-core.
//!
//! The live host owns one [`ProtectedHost`] on its engine thread. It decides whether an
//! action may run ([`Gate`]), builds the [`ConfirmationRequest`] the UI shows in its
//! popup, checks the confirmation it gets back (the pending request, still as shown,
//! still allowed: the UI never decides), hands the confirmed action to the I/O side as
//! a [`ProtectedTask`], and turns the answers into events. A host with no context has
//! no engine thread: it refuses every command.
//!
//! Rules:
//! - one confirmation pending at a time; a new request replaces it;
//! - a confirmation runs the action only when its request is the pending one
//!   (else `protected.request_stale`), when the context and the identity are still the
//!   ones the popup showed (for a delete, the object and the uid too), and when the
//!   gates still let the action run (they are checked again);
//! - every action stays disabled while the identity is not confirmed; only exec and
//!   drain wait for the kubectl lookup (no other action runs kubectl);
//! - a delete names its object: the request carries what deleting it does
//!   ([`DeleteFacts`]), and the one task carries the uid the popup showed (never
//!   resolved again: a newer object with the same name answers 409). A sent delete
//!   cannot be cancelled; the end of the session answers it with `delete.no_answer` (it
//!   may have reached the server).
//! - an edit starts with [`Command::ReviewEdit`]: its target ([`EditTarget`]: the
//!   object read, the patch of the draft) is resolved first; a refused draft is
//!   answered with [`Event::EditRejected`] and nothing is sent. Else one dry run goes
//!   to the I/O side ([`ProtectedTask::EditCheck`]); only when it passes does the popup
//!   open, with the changed paths ([`EditFacts`]). The confirmation sends the one
//!   `PATCH` with the patch, the uid and the resourceVersion the popup showed
//!   ([`ProtectedTask::Edit`]). A cancel (or a new request) forgets a dry run in
//!   flight. A sent edit cannot be cancelled; the end of the session answers it with
//!   `edit.no_answer`.
//! - a scale or a restart names its workload: its target ([`WriteTarget`]: the kind,
//!   the uid, the replicas held, the notes) is resolved before the popup opens, from
//!   what the app holds (no request); the popup shows it ([`kd_api::protected::WriteFacts`]). The
//!   confirmation sends the one `PATCH` with the uid the popup showed
//!   ([`ProtectedTask::Write`]); a restart takes the time of the host when it is sent.
//!   A sent scale or restart cannot be cancelled; the end of the session answers it
//!   with `scale.no_answer` or `restart.no_answer`.
//! - a cordon (or uncordon) of a Node and a suspend (or resume) of a CronJob go the
//!   same way: one `PATCH` of `spec.unschedulable` or `spec.suspend` with the uid the
//!   popup showed (`cordon.no_answer`, `suspend.no_answer` at the end of the session).
//!   A trigger of a CronJob too: its target also names the Job, fixed when the popup
//!   opens; the confirmation reads the CronJob (its uid must still be the one shown)
//!   and sends the one `POST` of that Job (`trigger.no_answer`).
//! - the refresh and the sync of an Argo CD Application, the resync of an ExternalSecret
//!   and the renewal of a Certificate go the same way too (`write.no_answer` at the end of
//!   the session). The popup of a sync opens at once, then the I/O side reads the
//!   Application ([`ProtectedTask::ReadFacts`]) and the popup comes again, with what the
//!   sync deploys and a new number; before that, its confirmation is refused.
//! - the rollback of a Deployment goes that way too: the read says the version it goes back
//!   to and what it changes, and the confirmed rollback sends that version. The one of an
//!   Argo CD Application too, with the prune as its option.
//! - a finalizer taken away from an object that is being deleted goes that way too: the read
//!   says what keeps the object after it, and the confirmed change takes that one away. It and
//!   the forced delete of a Pod (a delete with a grace period of 0) are answered only when the
//!   page of the deletion offers them ([`crate::deletion`]).
//! - [`Command::ChangeProtectedOption`] turns the hard refresh or the prune of the pending
//!   popup on or off: the same popup with a new number, and nothing is resolved again.
//! - a drain of a Node is an exec of `kubectl drain` in the system terminal
//!   ([`ProtectedTask::Drain`]): it needs no connection of the app, waits for the
//!   kubectl lookup, and answers with the exec events (`pod` is the Node, `container`
//!   is empty). The app sends nothing to the cluster for it.
//!
//! A group action (the same action on every checked row) has its own commands, popup and
//! report: see [`crate::group`]. It shares the ids and the outbox of this host, and there
//! is one pending popup for both: opening one drops the other.
//!
//! The values of a Secret ("Afficher les valeurs") are not a protected action: see
//! `crate::secret_values`.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use kd_api::application::ApplicationRollback;
use kd_api::argo_rollout::RolloutFacts;
use kd_api::codes::{CodeFamily, param};
use kd_api::compliance::PolicyFacts;
use kd_api::connection::IdentityStatus;
use kd_api::create::CreateProblem;
use kd_api::debug_shell::{DebugChoice, DebugRead};
use kd_api::deletion::FinalizerFacts;
use kd_api::edit::{EditCause, EditFacts};
use kd_api::group::GroupAction;
use kd_api::protected::{
    ConfirmationRequest, DeleteFacts, ExecFacts, ExecShellChoice, ProtectedAction, SyncFacts,
};
use kd_api::rollout::RollbackFacts;
use kd_api::view::TableId;
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params, UnixMillis};
use kd_catalog::Locale;
use kd_core::exec_script::ExecProgram;

pub(crate) use self::debug_shell::DebugTask;
use crate::create::CreateHost;
use crate::detail::EventSink;
use crate::exec_run::{
    ExecOutcome, drain_missing_params, kubectl_missing_params, program_for, target_for,
};
use crate::group::GroupHost;
use crate::live_runtime::create_target::{CreateTarget, ResolvedCreate};
use crate::live_runtime::delete_target::DeleteTarget;
use crate::live_runtime::edit_target::EditTarget;
use crate::live_runtime::group_target::ResolvedGroup;
use crate::live_runtime::write_target::WriteTarget;
use crate::settings::Settings;

/// What decides whether an action may run now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gate<'a> {
    /// The session is connected (a delete needs the cluster).
    pub(crate) connected: bool,
    /// The identity of the session.
    pub(crate) identity: &'a IdentityStatus,
    /// The full name of the context of the host (`None`: no context, every action is
    /// `protected.offline`).
    pub(crate) context: Option<&'a str>,
    /// What exec needs.
    pub(crate) exec: ExecGate<'a>,
    /// The target of a delete request, resolved before it (`None` for any other
    /// command).
    pub(crate) delete: Option<&'a Result<DeleteTarget, (Code, Params)>>,
    /// The target of an edit review, resolved before it (`None` for any other
    /// command).
    pub(crate) edit: Option<&'a Result<EditTarget, (Code, Params)>>,
    /// The target of a scale, restart, cordon, suspend or trigger request, resolved
    /// before it (`None` for any other command).
    pub(crate) write: Option<&'a Result<WriteTarget, (Code, Params)>>,
}

/// What exec needs: kubectl, and what the command to copy is made of.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ExecGate<'a> {
    /// Whether kubectl is on the resolved PATH; `None` before the environment is read.
    pub(crate) kubectl_found: Option<bool>,
    /// How the PATH was read.
    pub(crate) path_source: Option<&'a str>,
    /// The kubeconfig files of the app.
    pub(crate) kubeconfig: &'a [PathBuf],
    /// The settings (the shell).
    pub(crate) settings: Option<&'a Settings>,
}

/// A confirmed action for the I/O side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProtectedTask {
    /// Open a shell; answer [`ProtectedInput::Exec`] with `id`.
    Exec {
        /// Number of the exec.
        id: u64,
        /// The Pod.
        pod: ObjectKey,
        /// The container.
        container: String,
        /// The shell.
        shell: ExecShellChoice,
        /// The language of the lines the script prints (the language of the UI that
        /// asked).
        language: Locale,
    },
    /// Open a shell in the panel of the app; answer [`ProtectedInput::Shell`] with `id`
    /// ([`ProtectedInput::Exec`] when it cannot).
    Shell {
        /// Number of the shell (shared with the execs; not the one of its tab).
        id: u64,
        /// The Pod.
        pod: ObjectKey,
        /// The container.
        container: String,
        /// The program.
        program: String,
    },
    /// Read the Pod for the popup of a debug container beside `container`; answer
    /// [`ProtectedInput::DebugRead`] with `id`.
    ReadDebug {
        /// Number of the read.
        id: u64,
        /// The Pod.
        pod: ObjectKey,
        /// The container aimed at.
        container: String,
    },
    /// Open a debug shell in the panel of the app; answered as [`ProtectedTask::Shell`] is.
    DebugShell {
        /// Number of the shell (shared with the execs).
        id: u64,
        /// What the popup showed, and its button.
        order: Box<DebugTask>,
    },
    /// Send a confirmed file into a container; answer [`ProtectedInput::FileSent`] with
    /// `id`.
    SendFile {
        /// Number of the request.
        id: u64,
        /// The Pod.
        pod: ObjectKey,
        /// The container.
        container: String,
        /// The number of the file prepared.
        file: kd_api::pod_files::CopyId,
    },
    /// Let the confirmed change of a Helm release go; answer
    /// [`ProtectedInput::ReleaseSent`] with `id`.
    ChangeRelease {
        /// Number of the request.
        id: u64,
        /// The action confirmed.
        action: ProtectedAction,
    },
    /// Send the one `DELETE` of an object; answer [`ProtectedInput::Delete`] with `id`.
    Delete {
        /// Number of the delete.
        id: u64,
        /// The object, its kind and the uid the popup showed.
        target: DeleteTarget,
    },
    /// Send the dry run of an edit (`dryRun=All`: nothing changes); answer
    /// [`ProtectedInput::EditCheck`] with `id`.
    EditCheck {
        /// Number of the review.
        id: u64,
        /// The object and the patch.
        target: EditTarget,
    },
    /// Send the one `PATCH` of a confirmed edit; answer [`ProtectedInput::Edit`] with
    /// `id`.
    Edit {
        /// Number of the edit.
        id: u64,
        /// The object and the patch the popup showed.
        target: EditTarget,
    },
    /// Send the one `PATCH` of a confirmed scale, restart, cordon or suspend, or the
    /// read and the one `POST` of a confirmed trigger; answer [`ProtectedInput::Write`]
    /// with `id`.
    Write {
        /// Number of the write.
        id: u64,
        /// The action confirmed (the replicas of a scale, the value of a cordon or a
        /// suspend).
        action: ProtectedAction,
        /// The object and the uid the popup showed (the name of the Job of a trigger).
        target: WriteTarget,
    },
    /// Read what the popup of `action` (a sync, a rollback) says; answer
    /// [`ProtectedInput::FactsRead`] with `id`.
    ReadFacts {
        /// Number of the read.
        id: u64,
        /// The action of the popup.
        action: ProtectedAction,
        /// The object and its uid.
        target: WriteTarget,
    },
    /// Send the one `POST` of an object to create; answer [`ProtectedInput::EditCheck`]
    /// with `id` for a dry run, [`ProtectedInput::Write`] for the real one.
    Create {
        /// Number of the request.
        id: u64,
        /// The object, as the popup shows it.
        target: Arc<CreateTarget>,
        /// `dryRun=All`: nothing changes.
        dry_run: bool,
    },
    /// Run `kubectl drain` of a Node in a terminal; answer [`ProtectedInput::Exec`]
    /// with `id`.
    Drain {
        /// Number of the drain (shared with the execs).
        id: u64,
        /// The Node.
        node: ObjectKey,
        /// The language of the lines the script prints.
        language: Locale,
    },
}

/// What the I/O side answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProtectedInput {
    /// The answer of an exec or a drain.
    Exec {
        /// Number of the exec or the drain.
        id: u64,
        /// What happened.
        outcome: ExecOutcome,
    },
    /// A shell has its tab in the panel of the app, which says the rest.
    Shell {
        /// Number of the shell.
        id: u64,
    },
    /// A confirmed file is with the copies of the app (`sent`), or is no longer the one the
    /// popup showed.
    FileSent {
        /// Number of the request.
        id: u64,
        /// The number of the file prepared.
        file: kd_api::pod_files::CopyId,
        /// Whether it goes.
        sent: bool,
    },
    /// A confirmed change of a Helm release goes (`sent`), or is no longer the one the popup
    /// showed.
    ReleaseSent {
        /// Number of the request.
        id: u64,
        /// The action confirmed.
        action: ProtectedAction,
        /// Whether it goes.
        sent: bool,
    },
    /// The answer of a delete.
    Delete {
        /// Number of the delete.
        id: u64,
        /// What the server answered.
        result: DeleteResult,
    },
    /// The answer of the dry run of an edit.
    EditCheck {
        /// Number of the review.
        id: u64,
        /// What the server answered.
        result: EditResult,
    },
    /// The answer of the `PATCH` of a confirmed edit.
    Edit {
        /// Number of the edit.
        id: u64,
        /// What the server answered.
        result: EditResult,
    },
    /// The answer of a confirmed scale, restart, cordon, suspend (its `PATCH`) or
    /// trigger (its read and its `POST`).
    Write {
        /// Number of the write.
        id: u64,
        /// What the server answered.
        result: EditResult,
    },
    /// The answer of the read of the popup of a sync or of a rollback.
    FactsRead {
        /// Number of the read.
        id: u64,
        /// What the action does, or why the popup cannot say it.
        result: Result<ReadFacts, (Code, Params)>,
    },
    /// The answer of the read of the popup of a debug container.
    DebugRead {
        /// Number of the read.
        id: u64,
        /// The Pod, or why it cannot take one.
        read: DebugRead,
    },
}

/// What the popup of an action needs from the cluster before it can be confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadFacts {
    /// What a sync deploys.
    Sync(SyncFacts),
    /// The version a rollback puts back, and what it changes.
    Rollback(RollbackFacts),
    /// The version an Application goes back to, and the one in place.
    Application(ApplicationRollback),
    /// The finalizer taken away, and what keeps the object after it.
    Finalizer(FinalizerFacts),
    /// What an order does to a Rollout.
    Rollout(RolloutFacts),
    /// What a change of a rule does.
    Policy(PolicyFacts),
}

/// Whether the popup of `action` is filled by a read.
fn needs_facts(action: &ProtectedAction) -> bool {
    matches!(
        action,
        ProtectedAction::Sync { .. }
            | ProtectedAction::Rollback { .. }
            | ProtectedAction::RollBackApplication { .. }
            | ProtectedAction::RemoveFinalizer { .. }
            | ProtectedAction::OrderRollout { .. }
            | ProtectedAction::OrderPolicy { .. }
    )
}

/// The answer of a `PATCH` (the dry run or the real one of an edit; a scale, a
/// restart, a cordon, a suspend) or of a trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EditResult {
    /// The server accepted it (2xx).
    Accepted,
    /// The failure (or no answer).
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (never a body).
        params: Params,
        /// The causes of a 400 or a 422.
        causes: Vec<EditCause>,
    },
}

/// The answer of a delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeleteResult {
    /// The server accepted it (the object goes, now or after its finalizers).
    Requested,
    /// The failure (or no answer).
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (never a body).
        params: Params,
    },
}

/// Whether a command is a protected-action command.
pub(crate) fn is_protected_command(command: &Command) -> bool {
    matches!(
        command,
        Command::RequestProtectedAction { .. }
            | Command::ConfirmProtectedAction { .. }
            | Command::OpenShell { .. }
            | Command::OpenDebugShell { .. }
            | Command::ChangeProtectedOption { .. }
            | Command::CancelProtectedAction
            | Command::ReviewEdit { .. }
            | Command::RequestGroupAction { .. }
            | Command::ConfirmGroupAction { .. }
            | Command::CancelGroupAction
            | Command::StopGroupAction { .. }
            | Command::ReviewCreate { .. }
            | Command::ConfirmCreate { .. }
            | Command::CancelCreate
    )
}

/// Whether a protected command only stops something: handled whatever its generation.
pub(crate) fn is_protected_stop_command(command: &Command) -> bool {
    matches!(
        command,
        Command::CancelProtectedAction
            | Command::CancelGroupAction
            | Command::StopGroupAction { .. }
            | Command::CancelCreate
    )
}

/// The confirmation, the execs and drains, the deletes, the edits and the writes
/// (scales, restarts, cordons, suspends, triggers) of one host.
#[derive(Debug, Default)]
pub(crate) struct ProtectedHost {
    pending: Option<ConfirmationRequest>,
    /// The execs and drains in flight: number to Pod and container (a drain: the Node,
    /// no container).
    execs: BTreeMap<u64, (ObjectKey, String)>,
    /// The target of the pending delete confirmation, as its popup shows it.
    pending_target: Option<DeleteTarget>,
    /// The deletes in flight: number to object and kind name.
    deletes: BTreeMap<u64, (ObjectKey, String)>,
    /// The edit whose dry run is in flight: its popup opens when it passes.
    reviewing: Option<Review>,
    /// The target of the pending edit confirmation, as its popup shows it.
    pending_edit: Option<EditTarget>,
    /// The edits in flight: number to object and kind name.
    edits: BTreeMap<u64, (ObjectKey, String)>,
    /// The target of the pending write confirmation, as its popup shows it.
    pending_write: Option<WriteTarget>,
    /// The number of the read the pending popup of a sync or of a rollback waits for.
    reading_facts: Option<u64>,
    /// The writes in flight: number to action, kind name and the Job of a trigger.
    writes: BTreeMap<u64, (ProtectedAction, String, Option<String>)>,
    /// The group popup and the group running.
    group: GroupHost,
    /// The objects of a text: their check, their popup and their creation.
    create: CreateHost,
    last_id: u64,
    outbox: VecDeque<Event>,
}

/// An edit whose dry run is in flight, and the situation it was asked in.
#[derive(Debug)]
struct Review {
    id: u64,
    object: ObjectKey,
    target: EditTarget,
    context: String,
    identity: String,
}

impl ProtectedHost {
    /// Nothing pending.
    pub(crate) fn new() -> Self {
        ProtectedHost::default()
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// Handles a protected command (its generation already checked); returns what the
    /// I/O side must do.
    pub(crate) fn handle(&mut self, command: &Command, gate: &Gate<'_>) -> Vec<ProtectedTask> {
        match command {
            Command::RequestProtectedAction { action } => self.request(action, gate),
            Command::ChangeProtectedOption { request, on } => {
                self.change_option(*request, *on);
                Vec::new()
            }
            Command::ConfirmProtectedAction { request } => {
                self.confirm(*request, ExecPlace::Terminal, gate)
            }
            Command::OpenShell { request } => self.confirm(*request, ExecPlace::App, gate),
            Command::OpenDebugShell { request, choice } => {
                self.confirm(*request, ExecPlace::Debug(choice), gate)
            }
            Command::CancelProtectedAction => {
                // A sent delete, edit or write is not cancelled: only the popup goes
                // (and the dry run in flight opens none).
                self.clear_pending();
                Vec::new()
            }
            Command::ReviewEdit { object, .. } => self.review(object, gate),
            Command::ConfirmGroupAction { request } => {
                // Its requests go with `pump_group`.
                self.group.confirm(*request, gate, &mut self.outbox);
                Vec::new()
            }
            Command::CancelGroupAction => {
                self.group.drop_pending();
                Vec::new()
            }
            Command::StopGroupAction { request } => {
                self.group.stop(*request);
                Vec::new()
            }
            Command::ConfirmCreate { request } => {
                // Its requests go with `pump_create`.
                self.create.confirm(*request, gate, &mut self.outbox);
                Vec::new()
            }
            Command::CancelCreate => {
                self.create.cancel();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Opens the popup of a group action on what is checked in `table`, resolved before
    /// it, or says why there is none.
    pub(crate) fn request_group(
        &mut self,
        table: TableId,
        action: GroupAction,
        resolved: Result<ResolvedGroup, (Code, Params)>,
        gate: &Gate<'_>,
    ) {
        self.clear_pending();
        let request = self.next_id();
        self.group
            .request(request, table, action, resolved, gate, &mut self.outbox);
    }

    /// Checks what a text creates, resolved before it, or says why it cannot be created.
    pub(crate) fn review_create(
        &mut self,
        resolved: Result<ResolvedCreate, Vec<CreateProblem>>,
        gate: &Gate<'_>,
    ) {
        self.clear_pending();
        self.create.review(resolved, gate, &mut self.outbox);
    }

    /// Whether a check or a creation has requests to send, or its end to say.
    pub(crate) fn create_runs(&self) -> bool {
        self.create.is_busy()
    }

    /// Whether the check or the creation still has requests to send.
    pub(crate) fn create_sends(&self) -> bool {
        self.create.sends()
    }

    /// The next request of the check or of the creation.
    pub(crate) fn pump_create(&mut self, gate: &Gate<'_>) -> Vec<ProtectedTask> {
        let last_id = &mut self.last_id;
        self.create
            .pump(
                gate,
                || {
                    *last_id += 1;
                    *last_id
                },
                &mut self.outbox,
            )
            .into_iter()
            .collect()
    }

    /// Whether a confirmed group is not finished.
    pub(crate) fn group_runs(&self) -> bool {
        self.group.is_running()
    }

    /// Whether the running group still has requests to send.
    pub(crate) fn group_sends(&self) -> bool {
        self.group.sends()
    }

    /// The session changed: stops a group, or a creation, that was confirmed for another
    /// one.
    pub(crate) fn watch_group(&mut self, gate: &Gate<'_>) {
        self.group.watch(gate);
        self.create.watch(gate);
    }

    /// The next requests of the running group, or its report when it ends.
    pub(crate) fn pump_group(&mut self, gate: &Gate<'_>) -> Vec<ProtectedTask> {
        let last_id = &mut self.last_id;
        self.group.pump(
            gate,
            || {
                *last_id += 1;
                *last_id
            },
            &mut self.outbox,
        )
    }

    /// Queues the progress of the running group when it is due.
    pub(crate) fn tick_group(&mut self, now: UnixMillis) {
        self.group.tick(now, &mut self.outbox);
    }

    /// The objects a finished group was accepted for, once, with their table.
    pub(crate) fn take_group_accepted(&mut self) -> Option<(TableId, Vec<ObjectKey>)> {
        self.group.take_accepted()
    }

    /// Forgets the pending popup (the one of a group too) and the dry run in flight.
    fn clear_pending(&mut self) {
        self.group.drop_pending();
        self.create.drop_pending();
        self.pending = None;
        self.pending_target = None;
        self.pending_edit = None;
        self.pending_write = None;
        self.reading_facts = None;
        self.reviewing = None;
    }

    /// Why `action` cannot run now, if it cannot.
    fn refusal(&self, action: &ProtectedAction, gate: &Gate<'_>) -> Option<(Code, Params)> {
        let object = action.object();
        if !action.has_valid_target() {
            return Some((Code::ProtectedInvalidTarget, target_params(object)));
        }
        // Only exec and drain run kubectl: they alone wait for the lookup of the PATH.
        let runs_kubectl = matches!(
            action,
            ProtectedAction::Exec { .. } | ProtectedAction::Drain { .. }
        );
        if !gate.identity.is_confirmed() || (runs_kubectl && gate.exec.kubectl_found.is_none()) {
            return Some((Code::ProtectedIdentityUnconfirmed, Params::new()));
        }
        let Some(context) = gate.context else {
            return Some((Code::ProtectedOffline, Params::new()));
        };
        let context_params = || Params::from([(param::CONTEXT.to_string(), context.to_string())]);
        match action {
            ProtectedAction::Delete { .. } | ProtectedAction::ForceDelete { .. }
                if !gate.connected =>
            {
                Some((Code::ProtectedOffline, context_params()))
            }
            ProtectedAction::SendFile { .. }
            | ProtectedAction::UpgradeRelease { .. }
            | ProtectedAction::RollBackRelease { .. }
                if !gate.connected =>
            {
                Some((Code::ProtectedOffline, context_params()))
            }
            ProtectedAction::SendFile { .. }
            | ProtectedAction::UpgradeRelease { .. }
            | ProtectedAction::RollBackRelease { .. } => None,
            // Resolved only for a request: a confirm sends the target its popup showed.
            ProtectedAction::Delete { .. } | ProtectedAction::ForceDelete { .. } => {
                match gate.delete {
                    Some(Err((code, params))) => Some((*code, params.clone())),
                    _ => None,
                }
            }
            ProtectedAction::Edit { .. } if !gate.connected => {
                Some((Code::ProtectedOffline, context_params()))
            }
            // Only a target the edit can never have disables the action; a refused
            // draft is answered with `EditRejected` (the draft stays).
            ProtectedAction::Edit { .. } => match gate.edit {
                Some(Err((code, params))) if *code == Code::ProtectedInvalidTarget => {
                    Some((*code, params.clone()))
                }
                _ => None,
            },
            ProtectedAction::Scale { .. }
            | ProtectedAction::Restart { .. }
            | ProtectedAction::Cordon { .. }
            | ProtectedAction::Suspend { .. }
            | ProtectedAction::Trigger { .. }
            | ProtectedAction::Refresh { .. }
            | ProtectedAction::Sync { .. }
            | ProtectedAction::Resync { .. }
            | ProtectedAction::Renew { .. }
            | ProtectedAction::Rollback { .. }
            | ProtectedAction::RollBackApplication { .. }
            | ProtectedAction::RemoveFinalizer { .. }
            | ProtectedAction::OrderRollout { .. }
            | ProtectedAction::OrderPolicy { .. }
                if !gate.connected =>
            {
                Some((Code::ProtectedOffline, context_params()))
            }
            // Resolved only for a request: a confirm sends the target its popup showed.
            ProtectedAction::Scale { .. }
            | ProtectedAction::Restart { .. }
            | ProtectedAction::Cordon { .. }
            | ProtectedAction::Suspend { .. }
            | ProtectedAction::Trigger { .. }
            | ProtectedAction::Refresh { .. }
            | ProtectedAction::Sync { .. }
            | ProtectedAction::Resync { .. }
            | ProtectedAction::Renew { .. }
            | ProtectedAction::Rollback { .. }
            | ProtectedAction::RollBackApplication { .. }
            | ProtectedAction::RemoveFinalizer { .. }
            | ProtectedAction::OrderRollout { .. }
            | ProtectedAction::OrderPolicy { .. } => match gate.write {
                Some(Err((code, params))) => Some((*code, params.clone())),
                _ => None,
            },
            // Like a shell: kubectl talks to the cluster, not the app.
            ProtectedAction::Drain { object, .. } => {
                if context.starts_with('-')
                    || kd_core::exec_script::drain_args(context, &object.name).is_err()
                {
                    return Some((Code::ExecInvalidArgument, Params::new()));
                }
                if gate.exec.kubectl_found == Some(false) {
                    let params = drain_missing_params(
                        gate.exec.kubeconfig,
                        gate.exec.path_source,
                        context,
                        &object.name,
                    );
                    return Some((Code::ExecKubectlNotFound, params));
                }
                None
            }
            ProtectedAction::Exec {
                pod,
                container,
                shell,
                ..
            } => {
                if target_for(context, pod, container).is_none() {
                    return Some((Code::ExecInvalidArgument, Params::new()));
                }
                // The app opens a shell without kubectl.
                if exec_facts(*shell, gate).in_app() {
                    return None;
                }
                exec_refusal(action, ExecPlace::Terminal, gate)
            }
        }
    }

    /// Opens the popup of `action`, or says why there is none; a sync and a
    /// rollback also read what they do, for a second popup that says it.
    fn request(&mut self, action: &ProtectedAction, gate: &Gate<'_>) -> Vec<ProtectedTask> {
        // A new request replaces the popup, and the dry run in flight.
        self.reviewing = None;
        self.reading_facts = None;
        self.group.drop_pending();
        let opened = self.ask(action, gate);
        if opened && matches!(action, ProtectedAction::Exec { .. }) {
            return self.read_debug();
        }
        if !opened || !needs_facts(action) {
            return Vec::new();
        }
        let Some(target) = self.pending_write.clone() else {
            return Vec::new();
        };
        let id = self.next_id();
        self.reading_facts = Some(id);
        vec![ProtectedTask::ReadFacts {
            id,
            action: action.clone(),
            target,
        }]
    }

    /// Turns the option of the pending popup `request` on or off: the same popup, with a
    /// new number.
    fn change_option(&mut self, request: u64, on: bool) {
        let shown = self
            .pending
            .take_if(|pending| pending.request == request && pending.action.option().is_some());
        match shown {
            Some(mut pending) => {
                pending.action = pending.action.with_option(on);
                self.show(pending);
            }
            None => self.outbox.push_back(Event::ConfirmationRejected {
                request,
                code: Code::ProtectedRequestStale,
                params: Params::new(),
            }),
        }
    }

    /// The popup `pending`, with a new number and what is known of its target now.
    fn show(&mut self, mut pending: ConfirmationRequest) {
        pending.request = self.next_id();
        pending.write = self.pending_write.as_ref().map(WriteTarget::facts);
        self.pending = Some(pending.clone());
        self.outbox.push_back(Event::ConfirmationRequired {
            request: Box::new(pending),
        });
    }

    /// The popup of `action`, or why there is none; whether it opened.
    fn ask(&mut self, action: &ProtectedAction, gate: &Gate<'_>) -> bool {
        if let ProtectedAction::Edit { object } = action {
            // An edit is asked with `ReviewEdit`: it needs its draft.
            self.outbox.push_back(Event::ActionUnavailable {
                action: action.clone(),
                code: Code::ProtectedInvalidTarget,
                params: target_params(object),
            });
            return false;
        }
        if let Some((code, params)) = self.refusal(action, gate) {
            self.outbox.push_back(Event::ActionUnavailable {
                action: action.clone(),
                code,
                params,
            });
            return false;
        }
        let (Some(context), Some(user)) = (gate.context, gate.identity.user()) else {
            return false;
        };
        let target = match (action, gate.delete) {
            (action, Some(Ok(target))) if action.is_delete() => Some(target.clone()),
            (ProtectedAction::Delete { object } | ProtectedAction::ForceDelete { object }, _) => {
                self.outbox.push_back(Event::ActionUnavailable {
                    action: action.clone(),
                    code: Code::ProtectedInvalidTarget,
                    params: target_params(object),
                });
                return false;
            }
            _ => None,
        };
        let write = match (action.is_write(), gate.write) {
            (true, Some(Ok(write))) => Some(write.clone()),
            (true, _) => {
                self.outbox.push_back(Event::ActionUnavailable {
                    action: action.clone(),
                    code: Code::ProtectedInvalidTarget,
                    params: target_params(action.object()),
                });
                return false;
            }
            (false, _) => None,
        };
        let request = ConfirmationRequest {
            request: self.next_id(),
            context: context.to_string(),
            namespace: action.namespace().map(str::to_string),
            object: action.object().clone(),
            action: action.clone(),
            identity: user.to_string(),
            delete: target.as_ref().map(|target| DeleteFacts {
                kind_name: target.kind_name.clone(),
                uid: target.uid.clone(),
                consequences: target.consequences.clone(),
            }),
            edit: None,
            write: write.as_ref().map(WriteTarget::facts),
            exec: match action {
                ProtectedAction::Exec { shell, .. } => Some(exec_facts(*shell, gate)),
                _ => None,
            },
        };
        self.pending = Some(request.clone());
        self.pending_target = target;
        self.pending_edit = None;
        self.pending_write = write;
        self.outbox.push_back(Event::ConfirmationRequired {
            request: Box::new(request),
        });
        true
    }

    /// "Vérifier…" in the YAML tab of `object`: the draft is planned (in `gate.edit`),
    /// then checked by one dry run; its popup opens when the dry run passes.
    fn review(&mut self, object: &ObjectKey, gate: &Gate<'_>) -> Vec<ProtectedTask> {
        let action = ProtectedAction::Edit {
            object: object.clone(),
        };
        // A new review replaces the popup and the dry run in flight.
        self.clear_pending();
        if let Some((code, params)) = self.refusal(&action, gate) {
            self.outbox.push_back(Event::ActionUnavailable {
                action,
                code,
                params,
            });
            return Vec::new();
        }
        let (Some(context), Some(user)) = (gate.context, gate.identity.user()) else {
            return Vec::new();
        };
        let target = match gate.edit {
            Some(Ok(target)) => target.clone(),
            Some(Err((code, params))) => {
                self.reject(object.clone(), *code, params.clone(), Vec::new());
                return Vec::new();
            }
            None => {
                self.reject(object.clone(), Code::EditNotRead, Params::new(), Vec::new());
                return Vec::new();
            }
        };
        let id = self.next_id();
        self.reviewing = Some(Review {
            id,
            object: object.clone(),
            target: target.clone(),
            context: context.to_string(),
            identity: user.to_string(),
        });
        vec![ProtectedTask::EditCheck { id, target }]
    }

    /// The draft of `object` is refused before its popup: nothing was changed.
    fn reject(&mut self, object: ObjectKey, code: Code, params: Params, causes: Vec<EditCause>) {
        self.outbox.push_back(Event::EditRejected {
            object,
            code,
            params,
            causes,
        });
    }

    /// The dry run of the review `id` passed: its popup opens with the changed paths.
    fn reviewed(&mut self, review: Review) {
        let Review {
            object,
            target,
            context,
            identity,
            ..
        } = review;
        let request = ConfirmationRequest {
            request: self.next_id(),
            context,
            namespace: object.namespace.clone(),
            object: object.clone(),
            action: ProtectedAction::Edit { object },
            identity,
            delete: None,
            edit: Some(EditFacts {
                kind_name: target.kind_name.clone(),
                uid: target.uid.clone(),
                resource_version: target.resource_version.clone(),
                changes: target.plan.changes.clone(),
                more: target.plan.more,
            }),
            write: None,
            exec: None,
        };
        self.pending = Some(request.clone());
        self.pending_target = None;
        self.pending_edit = Some(target);
        self.pending_write = None;
        self.outbox.push_back(Event::ConfirmationRequired {
            request: Box::new(request),
        });
    }

    /// The action button of the popup of `request` was pressed: for an exec, the one that
    /// opens the shell in `place`.
    fn confirm(
        &mut self,
        request: u64,
        place: ExecPlace<'_>,
        gate: &Gate<'_>,
    ) -> Vec<ProtectedTask> {
        let Some(pending) = self
            .pending
            .as_ref()
            .filter(|pending| pending.request == request)
            // The app opens shells, and nothing else; each kind of popup has its own button.
            .filter(|pending| match place {
                ExecPlace::Terminal => !adds_a_container(pending),
                ExecPlace::App => pending.exec.is_some() && !adds_a_container(pending),
                ExecPlace::Debug(choice) => debug_shell::offers(pending, choice),
            })
        else {
            self.outbox.push_back(Event::ConfirmationRejected {
                request,
                code: Code::ProtectedRequestStale,
                params: Params::new(),
            });
            return Vec::new();
        };
        let action = pending.action.clone();
        let debug = match place {
            ExecPlace::Debug(choice) => debug_shell::task(pending, choice),
            ExecPlace::App | ExecPlace::Terminal => None,
        };
        // The situation may have changed while the popup was open: the action runs only
        // in the context and as the identity the popup showed (a delete: on the object
        // and the uid it showed).
        let as_shown = still_as_shown(
            pending,
            self.pending_target.as_ref(),
            self.pending_edit.as_ref(),
            self.pending_write.as_ref(),
            gate,
        );
        self.pending = None;
        let target = self.pending_target.take();
        let edit = self.pending_edit.take();
        let write = self.pending_write.take();
        let refusal = self
            .refusal(&action, gate)
            .or_else(|| exec_refusal(&action, place, gate));
        let refusal = match refusal {
            None if !as_shown => Some((Code::ProtectedRequestStale, Params::new())),
            other => other,
        };
        if let Some((code, params)) = refusal {
            self.outbox.push_back(Event::ActionUnavailable {
                action,
                code,
                params,
            });
            return Vec::new();
        }
        match action {
            ProtectedAction::Exec {
                pod,
                container,
                shell,
                language,
            } => {
                let id = self.next_id();
                self.execs.insert(id, (pod.clone(), container.clone()));
                if let Some(order) = debug {
                    let order = Box::new(order);
                    return vec![ProtectedTask::DebugShell { id, order }];
                }
                if let (ExecPlace::App, Some(program)) = (place, exec_facts(shell, gate).program) {
                    return vec![ProtectedTask::Shell {
                        id,
                        pod,
                        container,
                        program,
                    }];
                }
                vec![ProtectedTask::Exec {
                    id,
                    pod,
                    container,
                    shell,
                    language: Locale::from_code(&language).unwrap_or_default(),
                }]
            }
            ProtectedAction::SendFile {
                pod,
                container,
                file,
            } => {
                let id = self.next_id();
                self.execs.insert(id, (pod.clone(), container.clone()));
                vec![ProtectedTask::SendFile {
                    id,
                    pod,
                    container,
                    file,
                }]
            }
            action @ (ProtectedAction::UpgradeRelease { .. }
            | ProtectedAction::RollBackRelease { .. }) => {
                let id = self.next_id();
                vec![ProtectedTask::ChangeRelease { id, action }]
            }
            ProtectedAction::Delete { object } | ProtectedAction::ForceDelete { object } => {
                // The uid sent is the one the popup showed (`still_as_shown` checked it).
                let Some(target) = target.filter(|target| {
                    target.name == object.name && target.namespace == object.namespace
                }) else {
                    self.outbox.push_back(Event::ConfirmationRejected {
                        request,
                        code: Code::ProtectedRequestStale,
                        params: Params::new(),
                    });
                    return Vec::new();
                };
                let id = self.next_id();
                self.deletes.insert(id, (object, target.kind_name.clone()));
                vec![ProtectedTask::Delete { id, target }]
            }
            ProtectedAction::Edit { object } => {
                // The patch sent is the one the popup showed (`still_as_shown` checked
                // its object, uid and resourceVersion).
                let Some(target) = edit.filter(|target| {
                    target.name == object.name && target.namespace == object.namespace
                }) else {
                    self.outbox.push_back(Event::ConfirmationRejected {
                        request,
                        code: Code::ProtectedRequestStale,
                        params: Params::new(),
                    });
                    return Vec::new();
                };
                let id = self.next_id();
                self.edits.insert(id, (object, target.kind_name.clone()));
                vec![ProtectedTask::Edit { id, target }]
            }
            ProtectedAction::Scale { ref object, .. }
            | ProtectedAction::Restart { ref object }
            | ProtectedAction::Cordon { ref object, .. }
            | ProtectedAction::Suspend { ref object, .. }
            | ProtectedAction::Trigger { ref object }
            | ProtectedAction::Refresh { ref object, .. }
            | ProtectedAction::Sync { ref object, .. }
            | ProtectedAction::Resync { ref object }
            | ProtectedAction::Renew { ref object }
            | ProtectedAction::Rollback { ref object, .. }
            | ProtectedAction::RollBackApplication { ref object, .. }
            | ProtectedAction::RemoveFinalizer { ref object, .. }
            | ProtectedAction::OrderRollout { ref object, .. }
            | ProtectedAction::OrderPolicy { ref object, .. } => {
                // The uid sent is the one the popup showed (`still_as_shown` checked it).
                let Some(target) = write.filter(|target| {
                    target.name == object.name && object.namespace == target.namespace
                }) else {
                    self.outbox.push_back(Event::ConfirmationRejected {
                        request,
                        code: Code::ProtectedRequestStale,
                        params: Params::new(),
                    });
                    return Vec::new();
                };
                let id = self.next_id();
                self.writes.insert(
                    id,
                    (action.clone(), target.kind_name.clone(), target.job.clone()),
                );
                vec![ProtectedTask::Write { id, action, target }]
            }
            ProtectedAction::Drain { object, language } => {
                let id = self.next_id();
                self.execs.insert(id, (object.clone(), String::new()));
                vec![ProtectedTask::Drain {
                    id,
                    node: object,
                    language: Locale::from_code(&language).unwrap_or_default(),
                }]
            }
        }
    }

    /// Takes what the I/O side answered.
    pub(crate) fn apply(&mut self, input: ProtectedInput) {
        // The answers of a group go to its report: no event per object.
        let Some(input) = self.group.answer(input) else {
            return;
        };
        let Some(input) = self.create.answer(input, &mut self.outbox) else {
            return;
        };
        match input {
            ProtectedInput::Exec { id, outcome } => {
                let Some((pod, container)) = self.execs.remove(&id) else {
                    return;
                };
                let event = match outcome {
                    ExecOutcome::Launched { terminal } => Event::ExecLaunched {
                        pod,
                        container,
                        terminal,
                    },
                    ExecOutcome::Copied {
                        command,
                        copied,
                        code,
                    } => Event::ExecCopied {
                        pod,
                        container,
                        command,
                        copied,
                        code,
                    },
                    ExecOutcome::Unavailable { code, params } => Event::ExecUnavailable {
                        pod,
                        container,
                        code,
                        params,
                    },
                    ExecOutcome::Failed { code, params } => Event::ExecFailed {
                        pod,
                        container,
                        code,
                        params,
                    },
                };
                self.outbox.push_back(event);
            }
            ProtectedInput::Shell { id } => {
                if let Some((pod, _)) = self.execs.remove(&id) {
                    self.outbox.push_back(Event::ShellOpened { pod });
                }
            }
            ProtectedInput::FileSent { id, file, sent } => {
                if let Some((pod, container)) = self.execs.remove(&id) {
                    self.outbox.push_back(if sent {
                        Event::FileSending { pod }
                    } else {
                        Event::ActionUnavailable {
                            action: ProtectedAction::SendFile {
                                pod,
                                container,
                                file,
                            },
                            code: Code::ProtectedRequestStale,
                            params: Params::new(),
                        }
                    });
                }
            }
            ProtectedInput::ReleaseSent { action, sent, .. } => {
                self.outbox.push_back(if sent {
                    Event::ReleaseChanging {
                        release: action.object().clone(),
                    }
                } else {
                    Event::ActionUnavailable {
                        action,
                        code: Code::ProtectedRequestStale,
                        params: Params::new(),
                    }
                });
            }
            ProtectedInput::Delete { id, result } => {
                let Some((object, kind_name)) = self.deletes.remove(&id) else {
                    return;
                };
                let event = match result {
                    DeleteResult::Requested => Event::DeleteRequested { object, kind_name },
                    DeleteResult::Failed { code, mut params } => {
                        if code.family() == CodeFamily::Delete {
                            add_object_params(&mut params, &object, &kind_name);
                        }
                        Event::DeleteFailed {
                            object,
                            kind_name,
                            code,
                            params,
                        }
                    }
                };
                self.outbox.push_back(event);
            }
            ProtectedInput::EditCheck { id, result } => {
                let Some(review) = self.reviewing.take_if(|review| review.id == id) else {
                    // A cancelled or replaced review: its answer opens nothing.
                    return;
                };
                match result {
                    EditResult::Accepted => self.reviewed(review),
                    EditResult::Failed {
                        code,
                        mut params,
                        causes,
                    } => {
                        if code.family() == CodeFamily::Edit {
                            add_object_params(
                                &mut params,
                                &review.object,
                                &review.target.kind_name,
                            );
                        }
                        self.reject(review.object, code, params, causes);
                    }
                }
            }
            ProtectedInput::Edit { id, result } => {
                let Some((object, kind_name)) = self.edits.remove(&id) else {
                    return;
                };
                let event = match result {
                    EditResult::Accepted => Event::EditApplied { object, kind_name },
                    EditResult::Failed {
                        code,
                        mut params,
                        causes,
                    } => {
                        if code.family() == CodeFamily::Edit {
                            add_object_params(&mut params, &object, &kind_name);
                        }
                        Event::EditFailed {
                            object,
                            kind_name,
                            code,
                            params,
                            causes,
                        }
                    }
                };
                self.outbox.push_back(event);
            }
            ProtectedInput::Write { id, result } => {
                let Some((action, kind_name, job)) = self.writes.remove(&id) else {
                    return;
                };
                let event = match result {
                    EditResult::Accepted => Event::WriteApplied {
                        action,
                        kind_name,
                        job,
                    },
                    EditResult::Failed {
                        code,
                        mut params,
                        causes,
                    } => {
                        if matches!(
                            code.family(),
                            CodeFamily::Scale
                                | CodeFamily::Restart
                                | CodeFamily::Cordon
                                | CodeFamily::Suspend
                                | CodeFamily::Trigger
                                | CodeFamily::Write
                        ) {
                            add_object_params(&mut params, action.object(), &kind_name);
                        }
                        Event::WriteFailed {
                            action,
                            kind_name,
                            code,
                            params,
                            causes,
                        }
                    }
                };
                self.outbox.push_back(event);
            }
            ProtectedInput::FactsRead { id, result } => self.facts_read(id, result),
            ProtectedInput::DebugRead { id, read } => self.debug_read(id, read),
        }
    }

    /// What the pending popup waits for was read: it comes again and says it. When it cannot
    /// be read, or the action cannot run (an operation that runs already, a version that is
    /// gone), the popup goes.
    fn facts_read(&mut self, id: u64, result: Result<ReadFacts, (Code, Params)>) {
        if self.reading_facts != Some(id) {
            // The popup was closed or replaced: its answer opens nothing.
            return;
        }
        self.reading_facts = None;
        let (Some(pending), Some(target)) = (self.pending.take(), self.pending_write.as_mut())
        else {
            return;
        };
        match result {
            Ok(facts) => {
                match facts {
                    ReadFacts::Sync(facts) => target.sync = Some(facts),
                    ReadFacts::Rollback(facts) => target.rollback = Some(Box::new(facts)),
                    ReadFacts::Application(facts) => target.application = Some(Box::new(facts)),
                    ReadFacts::Finalizer(facts) => target.finalizer = Some(facts),
                    ReadFacts::Rollout(facts) => target.rollout = Some(Box::new(facts)),
                    ReadFacts::Policy(facts) => {
                        target.policy.get_or_insert_default().shown = Some(facts);
                    }
                }
                self.show(pending);
            }
            Err((code, params)) => {
                self.pending_write = None;
                self.outbox.push_back(Event::ActionUnavailable {
                    action: pending.action,
                    code,
                    params,
                });
            }
        }
    }

    /// The pending confirmation (tests).
    #[cfg(test)]
    pub(crate) fn pending(&self) -> Option<&ConfirmationRequest> {
        self.pending.as_ref()
    }

    /// Sends what waits to `sink`, tagged with `generation`, while it has room.
    /// Returns whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        while let Some(event) = self.outbox.pop_front() {
            let message = EventMessage {
                generation,
                body: event,
            };
            if let Some(kept) = sink.try_send(message) {
                self.outbox.push_front(kept.body);
                break;
            }
            sent = true;
        }
        sent
    }
}

/// Where the user wants the shell of an exec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExecPlace<'a> {
    /// In the panel of the app.
    App,
    /// In the panel of the app, in a debug container.
    Debug(&'a DebugChoice),
    /// In the terminal of the system.
    Terminal,
}

/// What runs in the container for `shell`, with the settings of the gate.
fn exec_program(shell: ExecShellChoice, gate: &Gate<'_>) -> ExecProgram {
    match gate.exec.settings {
        Some(settings) => program_for(shell, settings),
        None => program_for(shell, &Settings::default()),
    }
}

/// Whether the popup of `pending` is the one of a debug container the app adds.
fn adds_a_container(pending: &ConfirmationRequest) -> bool {
    pending
        .exec
        .as_ref()
        .is_some_and(|exec| exec.debug.is_some())
}

/// Where a shell can open now.
fn exec_facts(shell: ExecShellChoice, gate: &Gate<'_>) -> ExecFacts {
    let program = exec_program(shell, gate);
    ExecFacts {
        // Someone with a template of their own keeps it: only kubectl knows what it says.
        debug: (gate.connected && program == ExecProgram::KubectlDebug(None))
            .then(|| debug_shell::facts(shell)),
        program: match program {
            ExecProgram::Shell(program) => Some(program),
            ExecProgram::KubectlDebug(_) => None,
        },
        connected: gate.connected,
        kubectl: gate.exec.kubectl_found == Some(true),
    }
}

/// Why the shell of `action` cannot open in `place`, if it is an exec and it cannot.
fn exec_refusal(
    action: &ProtectedAction,
    place: ExecPlace<'_>,
    gate: &Gate<'_>,
) -> Option<(Code, Params)> {
    let ProtectedAction::Exec {
        pod,
        container,
        shell,
        ..
    } = action
    else {
        return None;
    };
    let context = gate.context?;
    match place {
        ExecPlace::Debug(choice) if !debug_shell::is_valid(choice) => {
            Some((Code::ExecInvalidArgument, Params::new()))
        }
        ExecPlace::App | ExecPlace::Debug(_) if exec_facts(*shell, gate).in_app() => None,
        ExecPlace::App | ExecPlace::Debug(_) => Some((
            Code::ProtectedOffline,
            Params::from([(param::CONTEXT.to_string(), context.to_string())]),
        )),
        ExecPlace::Terminal if gate.exec.kubectl_found == Some(false) => {
            let params = kubectl_missing_params(
                gate.exec.kubeconfig,
                gate.exec.path_source,
                &target_for(context, pod, container)?,
                &exec_program(*shell, gate),
            );
            Some((Code::ExecKubectlNotFound, params))
        }
        ExecPlace::Terminal => None,
    }
}

/// Whether the gate is still what the popup of `pending` showed: the same full context
/// name and the same confirmed identity; for a delete or a write (scale, restart,
/// cordon, suspend, trigger), the target kept with it is still the object and the uid
/// the popup showed (a trigger: and the name of its Job); for an edit, the object, the
/// uid and the resourceVersion.
fn still_as_shown(
    pending: &ConfirmationRequest,
    target: Option<&DeleteTarget>,
    edit: Option<&EditTarget>,
    write: Option<&WriteTarget>,
    gate: &Gate<'_>,
) -> bool {
    let same_context = gate.context == Some(pending.context.as_str());
    let same_identity = gate.identity.user() == Some(pending.identity.as_str());
    let same_object = match (&pending.action, &pending.delete) {
        (
            ProtectedAction::Delete { object } | ProtectedAction::ForceDelete { object },
            Some(facts),
        ) => target.is_some_and(|target| {
            target.name == object.name
                && target.namespace == object.namespace
                && target.uid == facts.uid
                && target.force == matches!(pending.action, ProtectedAction::ForceDelete { .. })
        }),
        (ProtectedAction::Delete { .. } | ProtectedAction::ForceDelete { .. }, None) => false,
        (ProtectedAction::Edit { object }, _) => match (&pending.edit, edit) {
            (Some(facts), Some(edit)) => {
                edit.name == object.name
                    && edit.namespace == object.namespace
                    && edit.uid == facts.uid
                    && edit.resource_version == facts.resource_version
            }
            _ => false,
        },
        (
            ProtectedAction::Scale { object, .. }
            | ProtectedAction::Restart { object }
            | ProtectedAction::Cordon { object, .. }
            | ProtectedAction::Suspend { object, .. }
            | ProtectedAction::Trigger { object }
            | ProtectedAction::Refresh { object, .. }
            | ProtectedAction::Sync { object, .. }
            | ProtectedAction::Resync { object }
            | ProtectedAction::Renew { object }
            | ProtectedAction::Rollback { object, .. }
            | ProtectedAction::RollBackApplication { object, .. }
            | ProtectedAction::RemoveFinalizer { object, .. }
            | ProtectedAction::OrderRollout { object, .. }
            | ProtectedAction::OrderPolicy { object, .. },
            _,
        ) => match (&pending.write, write) {
            (Some(facts), Some(write)) => {
                // A popup that does not say yet what its action does is not confirmed.
                let said = !needs_facts(&pending.action)
                    || facts.sync.is_some()
                    || facts.rollback.is_some()
                    || facts.application.is_some()
                    || facts.finalizer.is_some()
                    || facts.rollout.is_some()
                    || facts.policy.is_some();
                said && write.name == object.name
                    && object.namespace == write.namespace
                    && write.uid == facts.uid
                    && write.job == facts.job
                    && write.sync == facts.sync
                    && write.rollback == facts.rollback
                    && write.application == facts.application
                    && write.finalizer == facts.finalizer
                    && write.rollout == facts.rollout
                    && write.policy.as_ref().and_then(|own| own.shown.as_ref())
                        == facts.policy.as_deref()
            }
            _ => false,
        },
        // The file or the change is still the one prepared under this number: checked when
        // it goes.
        (
            ProtectedAction::Exec { .. }
            | ProtectedAction::SendFile { .. }
            | ProtectedAction::UpgradeRelease { .. }
            | ProtectedAction::RollBackRelease { .. }
            | ProtectedAction::Drain { .. },
            _,
        ) => true,
    };
    same_context && same_identity && same_object
}

/// The `kind`, `namespace` and `name` of a failed delete, edit or write, when its answer
/// lacks them.
pub(crate) fn add_object_params(params: &mut Params, object: &ObjectKey, kind_name: &str) {
    params
        .entry(param::KIND.to_string())
        .or_insert_with(|| kind_name.to_string());
    params
        .entry(param::NAME.to_string())
        .or_insert_with(|| object.name.clone());
    if let Some(namespace) = &object.namespace {
        params
            .entry(param::NAMESPACE.to_string())
            .or_insert_with(|| namespace.clone());
    }
}

/// The `kind` and `name` of an object, for `protected.invalid_target`.
pub(crate) fn target_params(object: &ObjectKey) -> Params {
    Params::from([
        (param::KIND.to_string(), object.kind.as_str().to_string()),
        (param::NAME.to_string(), object.name.clone()),
    ])
}

mod debug_shell;

#[cfg(test)]
mod tests;
