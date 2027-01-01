//! The protected actions on the `kd-io` thread: the exec, the delete, the edit, the
//! scale, the restart, the cordon, the suspend, the trigger and the drain. (The values
//! of a Secret are read by `secret_values_io`.)
//!
//! - A delete runs as a tokio task over the session transport
//!   (`kd_core::delete::delete_object`: exactly one `DELETE` of that object, with the uid
//!   the popup showed as precondition). It cannot be cancelled; the end of the session
//!   answers one still running with `delete.no_answer` (it may have reached the server).
//!   Outside a session it fails at once with `protected.offline`, and nothing is sent.
//!   A 403 gets the `kubectl auth can-i delete` command and the user. Each answer writes
//!   exactly one log line: the context, kind, namespace, name, uid, status and code,
//!   never a body or a server message.
//! - An edit sends two requests as tokio tasks over the session transport
//!   (`kd_core::edit::send_edit`): the dry run of a review
//!   ([`ProtectedTask::EditCheck`], `dryRun=All`), then, after the confirmation, the
//!   one `PATCH` ([`ProtectedTask::Edit`]). A sent `PATCH` cannot be cancelled; the end
//!   of the session answers one still running with `edit.no_answer`, and a dry run still
//!   running with `protected.offline` (it is aborted: it changes nothing). Outside a
//!   session both fail at once with `protected.offline`, and nothing is sent. A 403 gets
//!   the `kubectl auth can-i patch` command and the user. Each answer writes exactly one
//!   log line: the context, kind, namespace, name, uid, whether it was the dry run, the
//!   status and the code, never the draft, the patch, a body or a server message.
//! - A scale or a restart sends one `PATCH` as a tokio task over the session transport
//!   (`kd_core::workload::send_workload`, with the uid the popup showed; a restart
//!   takes the time of the host now). It cannot be cancelled; the end of the session
//!   answers one still running with `scale.no_answer` or `restart.no_answer`. Outside a
//!   session it fails at once with `protected.offline`, and nothing is sent. A 403 gets
//!   the `kubectl auth can-i patch` command and the user. Each answer writes exactly one
//!   log line: the action, the context, kind, namespace, name, uid, the replicas of a
//!   scale, the status and the code, never a body or a server message.
//! - A cordon (or uncordon) and a suspend (or resume) go exactly as a scale: one
//!   `PATCH` of `spec.unschedulable` or `spec.suspend` (`cordon.no_answer`,
//!   `suspend.no_answer` at the end of the session). A trigger goes the same way with
//!   `kd_core::trigger::send_trigger`: the read of the CronJob, then the one `POST` of
//!   its Job (`trigger.no_answer`); a 403 of the read gets the `kubectl auth can-i get
//!   cronjobs.batch` command, of the `POST` `kubectl auth can-i create jobs.batch`. Its
//!   log line names the Job too; the CronJob read and the Job body are never logged.
//! - A refresh, a sync, a resync and a renewal go the same way with
//!   `kd_core::operate::send_operation` (see [`super::operator_io`]; `write.no_answer` at
//!   the end of the session). The popup of a sync also reads its Application
//!   ([`ProtectedTask::ReadFacts`]): that read is aborted at the end of the session and
//!   answered with `protected.offline` (it changes nothing).
//! - A rollback goes the same way with `kd_core::rollout::send_rollback` (see
//!   [`super::rollout_io`]); its popup reads the Deployment and its ReplicaSets. The one of
//!   an Application with `kd_core::application::send_rollback` (see
//!   [`super::application_io`]); its popup reads the Application.
//! - An exec runs on the blocking pool (`crate::exec_run::run_exec`: it writes a file
//!   and starts a process); it does not need the session, only the resolved
//!   environment. A drain too (`crate::exec_run::run_drain`): the app sends nothing to
//!   the cluster for it.
//! - A shell of the panel is opened by `shells_io`: it outlives the session.

use std::sync::Arc;

use crossbeam_channel::Sender;
use kd_api::application::ApplicationRollback;
use kd_api::argo_rollout::{RolloutFacts, RolloutOrder};
use kd_api::codes::param;
use kd_api::compliance::PolicyOrder;
use kd_api::debug_shell::{DebugEnd, DebugRead};
use kd_api::deletion::FinalizerFacts;
use kd_api::protected::{ExecShellChoice, ProtectedAction};
use kd_api::rollout::RollbackFacts;
use kd_api::text::display_safe;
use kd_api::{Code, ObjectKey, Params};
use kd_catalog::Locale;
use kd_core::argo_rollout::send_order;
use kd_core::delete::{DeleteOutcome, delete_object};
use kd_core::deletion::send_removal;
use kd_core::edit::{EditOutcome, send_edit};
use kd_core::identity::CanICheck;
use kd_core::operate::{OperatorChange, send_operation};
use kd_core::rollout::send_rollback;
use kd_core::trigger::{TriggerOutcome, TriggerRequest, TriggerStep, send_trigger};
use kd_core::workload::{
    WorkloadChange, WorkloadOutcome, WorkloadRequest, restart_time, send_workload,
};
use tokio::task::JoinHandle;

use super::create_target::CreateTarget;
use super::delete_target::DeleteTarget;
use super::deletion_io;
use super::edit_target::EditTarget;
use super::policy_io::PolicyWrite;
use super::shells_io::ShellTasks;
use super::write_target::WriteTarget;
use super::{
    ClusterSession, EngineInput, application_io, argo_runs_io, create_io, debug_io, operator_io,
    policy_io, rollout_io,
};
use crate::clock::system_now;
use crate::exec_run::{ExecEnvironment, ExecOutcome, run_drain, run_exec};
use crate::file_copies::Copies;
use crate::helm_changes::Changes;
use crate::protected::{DeleteResult, EditResult, ProtectedInput, ProtectedTask, ReadFacts};
use crate::terminal::LauncherHandle;

/// The deletes, edits and writes in flight and the launcher of the execs and drains.
pub(super) struct ProtectedTasks {
    inputs: Sender<EngineInput>,
    launcher: LauncherHandle,
    /// The deletes sent: their numbers and tasks (never aborted).
    deletes: Vec<(u64, JoinHandle<()>)>,
    /// The dry runs sent: their numbers and tasks (aborted at the end of the session).
    checks: Vec<(u64, JoinHandle<()>)>,
    /// The edits sent: their numbers and tasks (never aborted).
    edits: Vec<(u64, JoinHandle<()>)>,
    /// The writes sent (scales, restarts, cordons, suspends, triggers, rollbacks, and the
    /// requests of an operator): their numbers,
    /// the `*.no_answer` code of their action, and tasks (never aborted).
    writes: Vec<(u64, Code, JoinHandle<()>)>,
    /// The shells of the panel.
    pub(super) shells: ShellTasks,
    /// The files of the containers: a confirmed one goes with the other copies.
    pub(super) files: Arc<Copies>,
    /// The changes of the releases: a confirmed one is checked, then `helm` runs it.
    releases: Arc<Changes>,
    /// The reads of the popups of a sync and of a rollback: their numbers and tasks
    /// (aborted at the end of the session).
    facts_reads: Vec<(u64, JoinHandle<()>)>,
    /// The reads of the popups of a debug container (aborted at the end of the session too).
    debug_reads: Vec<(u64, JoinHandle<()>)>,
}

impl ProtectedTasks {
    /// Nothing in flight.
    pub(super) fn new(
        inputs: Sender<EngineInput>,
        launcher: LauncherHandle,
        shells: ShellTasks,
        files: Arc<Copies>,
        releases: Arc<Changes>,
    ) -> Self {
        ProtectedTasks {
            inputs,
            launcher,
            deletes: Vec::new(),
            checks: Vec::new(),
            edits: Vec::new(),
            writes: Vec::new(),
            shells,
            files,
            releases,
            facts_reads: Vec::new(),
            debug_reads: Vec::new(),
        }
    }

    /// Runs one task. `session` is the connected session, if any; `environment` what
    /// an exec needs, once the environment is read.
    pub(super) fn execute(
        &mut self,
        task: ProtectedTask,
        session: Option<&ClusterSession>,
        environment: Option<ExecEnvironment>,
    ) {
        match task {
            ProtectedTask::Exec {
                id,
                pod,
                container,
                shell,
                language,
            } => match environment {
                Some(environment) => self.exec(id, pod, container, shell, language, environment),
                None => refuse(
                    &self.inputs,
                    ProtectedTask::Exec {
                        id,
                        pod,
                        container,
                        shell,
                        language,
                    },
                ),
            },
            ProtectedTask::Shell {
                id,
                pod,
                container,
                program,
            } => match session {
                Some(session) => {
                    self.shells.open(session, pod, container, program);
                    let opened = ProtectedInput::Shell { id };
                    let _ = self.inputs.send(EngineInput::Protected(opened));
                }
                None => refuse(
                    &self.inputs,
                    ProtectedTask::Shell {
                        id,
                        pod,
                        container,
                        program,
                    },
                ),
            },
            ProtectedTask::ReadDebug { id, pod, container } => match session {
                Some(session) => {
                    self.debug_reads.retain(|(_, task)| !task.is_finished());
                    let inputs = self.inputs.clone();
                    let session = session.clone();
                    let task = tokio::spawn(async move {
                        let read = debug_io::read(&session, &pod, &container).await;
                        let read = ProtectedInput::DebugRead { id, read };
                        let _ = inputs.send(EngineInput::Protected(read));
                    });
                    self.debug_reads.push((id, task));
                }
                None => refuse(
                    &self.inputs,
                    ProtectedTask::ReadDebug { id, pod, container },
                ),
            },
            ProtectedTask::DebugShell { id, order } => match session {
                Some(session) => {
                    self.shells.open_debug(session, *order);
                    let opened = ProtectedInput::Shell { id };
                    let _ = self.inputs.send(EngineInput::Protected(opened));
                }
                None => refuse(&self.inputs, ProtectedTask::DebugShell { id, order }),
            },
            // The copy says the rest, that the app is offline too.
            ProtectedTask::SendFile {
                id,
                pod,
                container,
                file,
            } => {
                let sent = self.files.send(file, &pod, &container);
                let _ = self
                    .inputs
                    .send(EngineInput::Protected(ProtectedInput::FileSent {
                        id,
                        file,
                        sent,
                    }));
            }
            // The page of the release says the rest, that the app is offline too.
            ProtectedTask::ChangeRelease { id, action } => {
                let sent = match &action {
                    ProtectedAction::UpgradeRelease {
                        release,
                        change,
                        revert,
                    } => self.releases.confirm(*change, release, *revert),
                    ProtectedAction::RollBackRelease {
                        release, change, ..
                    } => self.releases.confirm(*change, release, false),
                    _ => false,
                };
                let _ = self
                    .inputs
                    .send(EngineInput::Protected(ProtectedInput::ReleaseSent {
                        id,
                        action,
                        sent,
                    }));
            }
            ProtectedTask::Delete { id, target } => match session {
                Some(session) => self.delete(id, target, session.clone()),
                None => refuse(&self.inputs, ProtectedTask::Delete { id, target }),
            },
            ProtectedTask::EditCheck { id, target } => match session {
                Some(session) => {
                    self.checks.retain(|(_, task)| !task.is_finished());
                    let task = self.edit(id, target, session.clone(), true);
                    self.checks.push((id, task));
                }
                None => refuse(&self.inputs, ProtectedTask::EditCheck { id, target }),
            },
            ProtectedTask::Edit { id, target } => match session {
                Some(session) => {
                    self.edits.retain(|(_, task)| !task.is_finished());
                    let task = self.edit(id, target, session.clone(), false);
                    self.edits.push((id, task));
                }
                None => refuse(&self.inputs, ProtectedTask::Edit { id, target }),
            },
            ProtectedTask::Write { id, action, target } => match session {
                Some(session) => self.write(id, action, target, session.clone()),
                None => refuse(&self.inputs, ProtectedTask::Write { id, action, target }),
            },
            ProtectedTask::ReadFacts { id, action, target } => match session {
                Some(session) => self.read_facts(id, action, target, session.clone()),
                None => refuse(
                    &self.inputs,
                    ProtectedTask::ReadFacts { id, action, target },
                ),
            },
            ProtectedTask::Create {
                id,
                target,
                dry_run,
            } => match session {
                Some(session) => self.create(id, target, session.clone(), dry_run),
                None => refuse(
                    &self.inputs,
                    ProtectedTask::Create {
                        id,
                        target,
                        dry_run,
                    },
                ),
            },
            ProtectedTask::Drain { id, node, language } => match environment {
                Some(environment) => self.drain(id, node, language, environment),
                None => refuse(&self.inputs, ProtectedTask::Drain { id, node, language }),
            },
        }
    }

    /// The session ended: a delete, an edit or a write still running is answered with
    /// `delete.no_answer`, `edit.no_answer` or the `*.no_answer` code of the write
    /// (`scale`, `restart`, `cordon`, `suspend`, `trigger`): it may have reached the
    /// server, and its own answer, if it comes, is ignored. A dry run still running is
    /// aborted and answered with `protected.offline`.
    pub(super) fn end_session(&mut self) {
        for (id, task) in std::mem::take(&mut self.checks) {
            if task.is_finished() {
                continue;
            }
            task.abort();
            let result = EditResult::Failed {
                code: Code::ProtectedOffline,
                params: Params::new(),
                causes: Vec::new(),
            };
            let _ = self
                .inputs
                .send(EngineInput::Protected(ProtectedInput::EditCheck {
                    id,
                    result,
                }));
        }
        for (id, task) in std::mem::take(&mut self.facts_reads) {
            if task.is_finished() {
                continue;
            }
            task.abort();
            let result = Err((Code::ProtectedOffline, Params::new()));
            let _ = self
                .inputs
                .send(EngineInput::Protected(ProtectedInput::FactsRead {
                    id,
                    result,
                }));
        }
        for (id, task) in std::mem::take(&mut self.debug_reads) {
            if task.is_finished() {
                continue;
            }
            task.abort();
            let read = DebugRead::Refused(DebugEnd::Unreachable);
            let read = ProtectedInput::DebugRead { id, read };
            let _ = self.inputs.send(EngineInput::Protected(read));
        }
        for (id, task) in std::mem::take(&mut self.edits) {
            if task.is_finished() {
                continue;
            }
            let result = EditResult::Failed {
                code: Code::EditNoAnswer,
                params: Params::new(),
                causes: Vec::new(),
            };
            let _ = self
                .inputs
                .send(EngineInput::Protected(ProtectedInput::Edit { id, result }));
        }
        for (id, code, task) in std::mem::take(&mut self.writes) {
            if task.is_finished() {
                continue;
            }
            let result = EditResult::Failed {
                code,
                params: Params::new(),
                causes: Vec::new(),
            };
            let _ = self
                .inputs
                .send(EngineInput::Protected(ProtectedInput::Write { id, result }));
        }
        for (id, task) in std::mem::take(&mut self.deletes) {
            if task.is_finished() {
                continue;
            }
            let result = DeleteResult::Failed {
                code: Code::DeleteNoAnswer,
                params: Params::new(),
            };
            let _ = self
                .inputs
                .send(EngineInput::Protected(ProtectedInput::Delete {
                    id,
                    result,
                }));
        }
    }

    fn delete(&mut self, id: u64, target: DeleteTarget, session: ClusterSession) {
        self.deletes.retain(|(_, task)| !task.is_finished());
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let outcome = delete_object(&*session.transport, &target.request()).await;
            let (status, result) = match outcome {
                DeleteOutcome::Requested { status } => (Some(status), DeleteResult::Requested),
                DeleteOutcome::Failed {
                    code,
                    mut params,
                    status,
                } => {
                    if code == Code::DeleteForbidden {
                        let namespace = target.namespace.as_deref();
                        add_can_i(
                            &mut params,
                            "delete",
                            &target.group,
                            &target.plural,
                            namespace,
                            &session,
                        );
                    }
                    (status, DeleteResult::Failed { code, params })
                }
            };
            let code = match &result {
                DeleteResult::Requested => "ok",
                DeleteResult::Failed { code, .. } => code.as_str(),
            };
            tracing::info!(
                context = %display_safe(&session.context),
                kind = %target.kind_name,
                namespace = target.namespace.as_deref(),
                name = %target.name,
                uid = %target.uid,
                status = ?status,
                code = %code,
                "delete answered"
            );
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Delete {
                id,
                result,
            }));
        });
        self.deletes.push((id, task));
    }

    /// Sends one `PATCH` of `target` (the dry run when `dry_run`) and answers it.
    fn edit(
        &self,
        id: u64,
        target: EditTarget,
        session: ClusterSession,
        dry_run: bool,
    ) -> JoinHandle<()> {
        let inputs = self.inputs.clone();
        tokio::spawn(async move {
            let outcome = send_edit(&*session.transport, &target.request(dry_run)).await;
            let (status, result) = match outcome {
                EditOutcome::Accepted { status } => (Some(status), EditResult::Accepted),
                EditOutcome::Failed {
                    code,
                    mut params,
                    status,
                    causes,
                } => {
                    if code == Code::EditForbidden {
                        let namespace = target.namespace.as_deref();
                        add_can_i(
                            &mut params,
                            "patch",
                            &target.group,
                            &target.plural,
                            namespace,
                            &session,
                        );
                    }
                    (
                        status,
                        EditResult::Failed {
                            code,
                            params,
                            causes,
                        },
                    )
                }
            };
            let code = match &result {
                EditResult::Accepted => "ok",
                EditResult::Failed { code, .. } => code.as_str(),
            };
            tracing::info!(
                context = %display_safe(&session.context),
                kind = %target.kind_name,
                namespace = target.namespace.as_deref(),
                name = %target.name,
                uid = %target.uid,
                dry_run,
                status = ?status,
                code = %code,
                "edit answered"
            );
            let input = if dry_run {
                ProtectedInput::EditCheck { id, result }
            } else {
                ProtectedInput::Edit { id, result }
            };
            let _ = inputs.send(EngineInput::Protected(input));
        })
    }

    /// Sends the one `PATCH` of a confirmed scale, restart, cordon or suspend, or the
    /// read and the one `POST` of a confirmed trigger, and answers it.
    fn write(
        &mut self,
        id: u64,
        action: ProtectedAction,
        target: WriteTarget,
        session: ClusterSession,
    ) {
        self.writes.retain(|(_, _, task)| !task.is_finished());
        let inputs = self.inputs.clone();
        let user = session.user.as_deref();
        let Some((verb, no_answer, sent)) = write_of(&action, &target, user) else {
            let result = EditResult::Failed {
                code: Code::ProtectedInvalidTarget,
                params: Params::new(),
                causes: Vec::new(),
            };
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Write { id, result }));
            return;
        };
        let replicas = match &action {
            ProtectedAction::Scale { replicas, .. } => Some(*replicas),
            _ => None,
        };
        let task = tokio::spawn(async move {
            let (status, result) = match sent {
                Sent::Patch(request) => patch_answer(
                    send_workload(&*session.transport, &request).await,
                    &target,
                    &session,
                ),
                Sent::Trigger(request) => trigger_answer(
                    send_trigger(&*session.transport, &request).await,
                    &target,
                    &session,
                ),
                Sent::Operation(change) => operator_io::answer(
                    send_operation(&*session.transport, &target.object(), &change).await,
                    &change,
                    &target,
                    &session,
                ),
                Sent::Rollback(shown) => rollout_io::rollback_answer(
                    send_rollback(&*session.transport, &target.object(), &shown).await,
                    &target,
                    &session,
                ),
                Sent::Finalizer(shown) => deletion_io::removal_answer(
                    send_removal(&*session.transport, &target.object(), &shown).await,
                    &target,
                    &session,
                ),
                Sent::Rollout { order, shown } => argo_runs_io::order_answer(
                    send_order(
                        &*session.transport,
                        &target.object(),
                        order,
                        &shown,
                        system_now(),
                    )
                    .await,
                    &target,
                    &session,
                ),
                Sent::Policy { order, write } => {
                    policy_io::order_send(&target, &order, &write, &session).await
                }
                Sent::Application { shown, prune, user } => application_io::rollback_answer(
                    kd_core::application::send_rollback(
                        &*session.transport,
                        &target.object(),
                        &shown,
                        prune,
                        &user,
                    )
                    .await,
                    &target,
                    &session,
                ),
            };
            let code = match &result {
                EditResult::Accepted => "ok",
                EditResult::Failed { code, .. } => code.as_str(),
            };
            tracing::info!(
                action = verb,
                context = %display_safe(&session.context),
                kind = %target.kind_name,
                namespace = target.namespace.as_deref(),
                name = %target.name,
                uid = %target.uid,
                replicas = ?replicas,
                job = target.job.as_deref(),
                status = ?status,
                code = %code,
                "write answered"
            );
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Write { id, result }));
        });
        self.writes.push((id, no_answer, task));
    }

    /// Sends the `POST` of an object to create. A dry run goes with the ones of the edits:
    /// the end of the session aborts it.
    fn create(
        &mut self,
        id: u64,
        target: Arc<CreateTarget>,
        session: ClusterSession,
        dry_run: bool,
    ) {
        let task = create_io::create(self.inputs.clone(), id, target, session, dry_run);
        if dry_run {
            self.checks.retain(|(_, task)| !task.is_finished());
            self.checks.push((id, task));
        } else {
            self.writes.retain(|(_, _, task)| !task.is_finished());
            self.writes.push((id, Code::CreateNoAnswer, task));
        }
    }

    /// Reads what the popup of `action` on `target` says, and answers it.
    fn read_facts(
        &mut self,
        id: u64,
        action: ProtectedAction,
        target: WriteTarget,
        session: ClusterSession,
    ) {
        self.facts_reads.retain(|(_, task)| !task.is_finished());
        let inputs = self.inputs.clone();
        let task = tokio::spawn(async move {
            let (status, result) = match action {
                ProtectedAction::Rollback { revision, .. } => {
                    let (status, facts) =
                        rollout_io::rollback_read(&target, revision, &session).await;
                    (status, facts.map(ReadFacts::Rollback))
                }
                ProtectedAction::RollBackApplication { version, .. } => {
                    let (status, facts) =
                        application_io::rollback_read(&target, version, &session).await;
                    (status, facts.map(ReadFacts::Application))
                }
                ProtectedAction::RemoveFinalizer { finalizer, .. } => {
                    let (status, facts) =
                        deletion_io::finalizer_read(&target, &finalizer, &session).await;
                    (status, facts.map(ReadFacts::Finalizer))
                }
                ProtectedAction::OrderRollout { order, .. } => {
                    let (status, facts) = argo_runs_io::order_read(&target, order, &session).await;
                    (status, facts.map(ReadFacts::Rollout))
                }
                ProtectedAction::OrderPolicy { order, .. } => {
                    let (status, facts) = policy_io::order_read(&target, &order, &session).await;
                    (status, facts.map(ReadFacts::Policy))
                }
                _ => {
                    let (status, facts) = operator_io::sync_read(&target, &session).await;
                    (status, facts.map(ReadFacts::Sync))
                }
            };
            tracing::debug!(
                context = %display_safe(&session.context),
                kind = %target.kind_name,
                namespace = target.namespace.as_deref(),
                name = %target.name,
                status = ?status,
                code = %result.as_ref().map_or_else(|(code, _)| code.as_str(), |_| "ok"),
                "popup read answered"
            );
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::FactsRead {
                id,
                result,
            }));
        });
        self.facts_reads.push((id, task));
    }

    fn drain(&self, id: u64, node: ObjectKey, language: Locale, environment: ExecEnvironment) {
        let inputs = self.inputs.clone();
        let launcher = self.launcher.clone();
        tokio::task::spawn_blocking(move || {
            let outcome = run_drain(&environment, &node, language, &*launcher.0);
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Exec { id, outcome }));
        });
    }

    fn exec(
        &self,
        id: u64,
        pod: ObjectKey,
        container: String,
        shell: ExecShellChoice,
        language: Locale,
        environment: ExecEnvironment,
    ) {
        let inputs = self.inputs.clone();
        let launcher = self.launcher.clone();
        tokio::task::spawn_blocking(move || {
            let outcome = run_exec(
                &environment,
                &pod,
                &container,
                shell,
                language,
                &*launcher.0,
            );
            let _ = inputs.send(EngineInput::Protected(ProtectedInput::Exec { id, outcome }));
        });
    }
}

/// What a confirmed write sends.
enum Sent {
    /// One `PATCH` (a scale, a restart, a cordon, a suspend).
    Patch(WorkloadRequest),
    /// The read of a CronJob and the `POST` of its Job.
    Trigger(TriggerRequest),
    /// The request an operator carries out (a refresh, a sync, a resync, a renewal).
    Operation(OperatorChange),
    /// The rollback of a Deployment, as its popup showed it.
    Rollback(Box<RollbackFacts>),
    /// One finalizer taken away, as its popup showed it.
    Finalizer(FinalizerFacts),
    /// An order to a Rollout, as its popup showed it.
    Rollout {
        /// The order.
        order: RolloutOrder,
        /// What the popup said.
        shown: Box<RolloutFacts>,
    },
    /// A change of a rule, as its popup showed it.
    Policy {
        /// The change.
        order: PolicyOrder,
        /// What it needs, and what the popup said.
        write: Box<PolicyWrite>,
    },
    /// The rollback of an Application, as its popup showed it.
    Application {
        /// The version that comes back, and the one in place.
        shown: Box<ApplicationRollback>,
        /// Whether Argo CD also deletes what is not in that version.
        prune: bool,
        /// Whom Argo CD writes as the one who asked.
        user: String,
    },
}

/// The verb of the log line of `action`, the `*.no_answer` code of its end of session,
/// and what it sends to `target`; `None` for an action that is not a write (or a
/// restart whose time is out of range). A sync and the rollback of an Application name `user`.
fn write_of(
    action: &ProtectedAction,
    target: &WriteTarget,
    user: Option<&str>,
) -> Option<(&'static str, Code, Sent)> {
    let patch = |change: WorkloadChange| Sent::Patch(target.request(change));
    Some(match action {
        ProtectedAction::Scale { replicas, .. } => (
            "scale",
            Code::ScaleNoAnswer,
            patch(WorkloadChange::Scale {
                replicas: *replicas,
            }),
        ),
        // The time of the host, when the restart is sent.
        ProtectedAction::Restart { .. } => (
            "restart",
            Code::RestartNoAnswer,
            patch(WorkloadChange::Restart {
                at: restart_time(system_now())?,
            }),
        ),
        ProtectedAction::Cordon { unschedulable, .. } => (
            if *unschedulable { "cordon" } else { "uncordon" },
            Code::CordonNoAnswer,
            patch(WorkloadChange::Cordon {
                unschedulable: *unschedulable,
            }),
        ),
        ProtectedAction::Suspend { suspend, .. } => (
            if *suspend { "suspend" } else { "resume" },
            Code::SuspendNoAnswer,
            patch(WorkloadChange::Suspend { suspend: *suspend }),
        ),
        ProtectedAction::Trigger { .. } => (
            "trigger",
            Code::TriggerNoAnswer,
            Sent::Trigger(target.trigger_request()?),
        ),
        ProtectedAction::Refresh { .. }
        | ProtectedAction::Sync { .. }
        | ProtectedAction::Resync { .. }
        | ProtectedAction::Renew { .. } => {
            let (verb, change) = operator_io::change_of(action, target, user)?;
            (verb, Code::WriteNoAnswer, Sent::Operation(change))
        }
        ProtectedAction::Rollback { .. } => (
            "rollback",
            Code::WriteNoAnswer,
            Sent::Rollback(target.rollback.clone()?),
        ),
        ProtectedAction::RemoveFinalizer { .. } => (
            "finalizer removal",
            Code::WriteNoAnswer,
            Sent::Finalizer(target.finalizer.clone()?),
        ),
        ProtectedAction::OrderRollout { order, .. } => (
            argo_runs_io::verb(*order),
            Code::WriteNoAnswer,
            Sent::Rollout {
                order: *order,
                shown: target.rollout.clone()?,
            },
        ),
        ProtectedAction::OrderPolicy { order, .. } => (
            policy_io::verb(order),
            Code::WriteNoAnswer,
            Sent::Policy {
                order: order.clone(),
                write: target.policy.clone()?,
            },
        ),
        ProtectedAction::RollBackApplication { prune, .. } => (
            if *prune {
                "application rollback with prune"
            } else {
                "application rollback"
            },
            Code::WriteNoAnswer,
            Sent::Application {
                shown: target.application.clone()?,
                prune: *prune,
                user: user.unwrap_or_default().to_string(),
            },
        ),
        ProtectedAction::Exec { .. }
        | ProtectedAction::SendFile { .. }
        | ProtectedAction::UpgradeRelease { .. }
        | ProtectedAction::RollBackRelease { .. }
        | ProtectedAction::Delete { .. }
        | ProtectedAction::ForceDelete { .. }
        | ProtectedAction::Edit { .. }
        | ProtectedAction::Drain { .. } => return None,
    })
}

/// The answer of the `PATCH` of a write: a 403 gets the `kubectl auth can-i patch`
/// command and the user.
fn patch_answer(
    outcome: WorkloadOutcome,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    match outcome {
        WorkloadOutcome::Applied { status } => (Some(status), EditResult::Accepted),
        WorkloadOutcome::Failed {
            code,
            mut params,
            status,
            causes,
        } => {
            if matches!(
                code,
                Code::ScaleForbidden
                    | Code::RestartForbidden
                    | Code::CordonForbidden
                    | Code::SuspendForbidden
            ) {
                add_can_i(
                    &mut params,
                    "patch",
                    &target.group,
                    &target.plural,
                    target.namespace.as_deref(),
                    session,
                );
            }
            (
                status,
                EditResult::Failed {
                    code,
                    params,
                    causes,
                },
            )
        }
    }
}

/// The answer of a trigger: a 403 gets the `kubectl auth can-i` command of the request
/// refused (`get cronjobs.batch`, or `create jobs.batch`) and the user.
fn trigger_answer(
    outcome: TriggerOutcome,
    target: &WriteTarget,
    session: &ClusterSession,
) -> (Option<u16>, EditResult) {
    match outcome {
        TriggerOutcome::Created { status } => (Some(status), EditResult::Accepted),
        TriggerOutcome::Failed {
            code,
            mut params,
            status,
            causes,
            step,
        } => {
            if matches!(code, Code::ReadForbidden | Code::TriggerForbidden) {
                let (verb, plural) = match step {
                    TriggerStep::Read => ("get", "cronjobs"),
                    TriggerStep::Create => ("create", "jobs"),
                };
                add_can_i(
                    &mut params,
                    verb,
                    "batch",
                    plural,
                    target.namespace.as_deref(),
                    session,
                );
            }
            (
                status,
                EditResult::Failed {
                    code,
                    params,
                    causes,
                },
            )
        }
    }
}

/// The `kubectl auth can-i <verb> <plural[.group]> [--namespace=<ns>] --context=<ctx>`
/// command and the user of a refused delete (`delete`), edit or write (`patch`; a
/// trigger: `get` or `create`).
pub(super) fn add_can_i(
    params: &mut Params,
    verb: &str,
    group: &str,
    plural: &str,
    namespace: Option<&str>,
    session: &ClusterSession,
) {
    let resource = if group.is_empty() {
        plural.to_string()
    } else {
        format!("{plural}.{group}")
    };
    let check = CanICheck {
        verb: verb.to_string(),
        resource,
        namespace: namespace.map(str::to_string),
    };
    if let Some(command) = check.command_line(Some(&session.context)) {
        // A cluster-scoped kind has no namespace to name.
        let command = if namespace.is_none() {
            command.replacen(" --all-namespaces", "", 1)
        } else {
            command
        };
        params.insert(param::COMMAND.to_string(), command);
    }
    if let Some(user) = &session.user {
        params.insert(param::USER.to_string(), user.clone());
    }
}

/// Answers a task that cannot run here: a shell, a delete, an edit or a write outside a
/// session, an exec or a drain before the environment is read (`protected.offline`; nothing is
/// sent).
pub(super) fn refuse(inputs: &Sender<EngineInput>, task: ProtectedTask) {
    let input = match task {
        ProtectedTask::Exec { id, .. }
        | ProtectedTask::Shell { id, .. }
        | ProtectedTask::DebugShell { id, .. }
        | ProtectedTask::Drain { id, .. } => ProtectedInput::Exec {
            id,
            outcome: ExecOutcome::Unavailable {
                code: Code::ProtectedOffline,
                params: Params::new(),
            },
        },
        ProtectedTask::SendFile { id, file, .. } => ProtectedInput::FileSent {
            id,
            file,
            sent: false,
        },
        ProtectedTask::ChangeRelease { id, action } => ProtectedInput::ReleaseSent {
            id,
            action,
            sent: false,
        },
        ProtectedTask::Delete { id, .. } => ProtectedInput::Delete {
            id,
            result: DeleteResult::Failed {
                code: Code::ProtectedOffline,
                params: Params::new(),
            },
        },
        ProtectedTask::EditCheck { id, .. } => ProtectedInput::EditCheck {
            id,
            result: offline_edit(),
        },
        ProtectedTask::Create {
            id, dry_run: true, ..
        } => ProtectedInput::EditCheck {
            id,
            result: offline_edit(),
        },
        ProtectedTask::Create { id, .. } => ProtectedInput::Write {
            id,
            result: offline_edit(),
        },
        ProtectedTask::Edit { id, .. } => ProtectedInput::Edit {
            id,
            result: offline_edit(),
        },
        ProtectedTask::Write { id, .. } => ProtectedInput::Write {
            id,
            result: offline_edit(),
        },
        ProtectedTask::ReadFacts { id, .. } => ProtectedInput::FactsRead {
            id,
            result: Err((Code::ProtectedOffline, Params::new())),
        },
        ProtectedTask::ReadDebug { id, .. } => ProtectedInput::DebugRead {
            id,
            read: DebugRead::Refused(DebugEnd::Unreachable),
        },
    };
    let _ = inputs.send(EngineInput::Protected(input));
}

/// The answer of an edit or a write that was not sent.
fn offline_edit() -> EditResult {
    EditResult::Failed {
        code: Code::ProtectedOffline,
        params: Params::new(),
        causes: Vec::new(),
    }
}
