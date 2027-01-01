//! The protected actions in the UI, as plain data.
//!
//! These actions ask for a confirmation: exec (`s`, like k9s), delete ("Supprimer…",
//! ⌘⌫), edit ("Vérifier…" of the editor of the YAML tab, [`crate::edit`]), scale
//! ("Mettre à l'échelle…": a small dialog with the number of replicas first,
//! [`ScaleDialog`]), restart ("Redémarrer…"), cordon and uncordon of a Node
//! ("Cordonner…", "Décordonner…"), drain of a Node ("Drainer…": `kubectl drain` in a
//! terminal, like an exec), trigger of a CronJob ("Déclencher…": a Job now), suspend
//! and resume of a CronJob ("Suspendre…", "Reprendre…"). The host decides everything (kd-api
//! `protected`): the UI asks
//! ([`Command::RequestProtectedAction`], [`Command::ReviewEdit`]), shows the popup the
//! host sends, and sends its action button ([`Command::ConfirmProtectedAction`]). The
//! values of a Secret are not a protected action: "Afficher les valeurs" reads them
//! with no popup ([`crate::secret_values`]).
//!
//! The popup ([`ConfirmPopup`]) is safe from the keyboard: "Annuler" has the focus when
//! it opens, Enter only activates the button that has the focus (Enter right after ⌘⌫
//! cancels), Escape cancels, Tab and Shift+Tab move between its two buttons. Its action
//! button ignores every activation for [`CLICK_GUARD`] after the popup opened, and
//! after it was pressed once ([`press_action`]). A delete, an edit or a write (scale,
//! restart, cordon, suspend, trigger) sent cannot be cancelled: its popup stays,
//! "Annuler" disabled, until the host answers.
//!
//! The popup of a group ([`crate::group`]) has the same state, the same guard and the
//! same keys: "Annuler" gives its place to "Arrêter" while the requests go, then to
//! "Fermer".
//!
//! What lives where:
//! - [`ProtectedUi`] (in [`crate::state::UiState`]): what the UI owns: the exec waiting
//!   for the detail of its Pod, the container chooser, the scale dialog, the
//!   confirmation popup (when it opened, its focused button, its action sent).
//! - [`ProtectedData`] (in [`crate::source::HostData`]): what the host said: the popup,
//!   the reasons an action is unavailable, the toast or banner of an exec, a drain, a
//!   delete or a write, the answer of an edit (taken by its editor,
//!   [`crate::edit::reconcile`]; with no editor left, the banner of a failed write,
//!   [`ProtectedData::edit_not_shown`]), the Job a trigger created (opened by the next
//!   wake-up, [`open_triggered_job`]).

#[cfg(any(test, feature = "fixtures"))]
pub mod fixture;

use std::time::Instant;

use kd_api::codes::param;
use kd_api::connection::{ConnectionState, LoginTerminalOutcome};
use kd_api::detail::{DetailPresence, DetailSummary, DetailTab, DetailView};
use kd_api::edit::EditCause;
use kd_api::group::GroupAction;
use kd_api::protected::{
    ConfirmationRequest, ExecFacts, ExecShellChoice, MAX_REPLICAS, ProtectedAction, is_node,
};
use kd_api::resources::{KindList, ResourceId};
use kd_api::{Code, Command, Event, Kind, ObjectKey, Params, UnixMillis};

use kd_catalog::Locale;

use crate::compliance::order::PolicyDialog;
use crate::create::{CreateData, CreateStage, CreateUi};
use crate::debug_shell::{DebugAsk, Stage as DebugStage};
use crate::group::{GroupData, GroupScale, GroupStep, GroupUi};
use crate::keys::{Effect, KeyInput, KeyName};
use crate::source::Frame;
use crate::state::{CLICK_GUARD, Region, UiState};

/// How long a toast stays on screen.
pub const TOAST_MILLIS: i64 = 5_000;

/// The id of the command of the exec banner ("Copier la commande").
pub const EXEC_COMMAND_ID: &str = "kd-exec-command";

// ------------------------------------------------------------------ what the UI owns

/// What the UI owns about the protected actions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtectedUi {
    /// `s` was pressed on this Pod: the container chooser opens once its detail is
    /// there (the default container comes from the detail).
    pub exec_pending: Option<ObjectKey>,
    /// The container chooser of an exec.
    pub chooser: Option<ContainerChooser>,
    /// The dialog of a scale: the number of replicas, before the popup of the host.
    pub scale: Option<ScaleDialog>,
    /// The confirmation popup, of one object or of a group.
    pub popup: ConfirmPopup,
    /// The group actions: the dialog of the replicas, the request that waits.
    pub group: GroupUi,
    /// The form of an exception or of a new rule ([`crate::compliance::order`]).
    pub policy: Option<Box<PolicyDialog>>,
    /// The editor of "Créer depuis un YAML…", while it is open.
    pub create: Option<CreateUi>,
    /// The image of a debug container that failed, for the field of the next popup
    /// ("Changer d'image…").
    pub debug_retry: Option<String>,
}

/// The dialog of "Mettre à l'échelle…": one number field, prefilled with the replicas
/// the app holds for the workload (its detail, else its row). Enter (or "Continuer…")
/// asks the host for the popup "3 → 5"; Escape closes it. Nothing is sent before the
/// button of that popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScaleDialog {
    /// The workload (a Deployment, a StatefulSet, a ReplicaSet).
    pub object: ObjectKey,
    /// The text of the field.
    pub value: String,
    /// The replicas the app holds for it, once known.
    pub current: Option<u32>,
    /// The user typed in the field: it is no longer prefilled.
    pub typed: bool,
}

impl ScaleDialog {
    /// The replicas typed, when the text is a number from 0 to [`MAX_REPLICAS`].
    pub fn replicas(&self) -> Option<u32> {
        parse_replicas(&self.value)
    }
}

/// `text` as a number of replicas: digits only (spaces around allowed), from 0 to
/// [`MAX_REPLICAS`].
pub fn parse_replicas(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>()
        .ok()
        .filter(|replicas| *replicas <= MAX_REPLICAS)
}

/// What takes the focus in the confirmation popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfirmButton {
    /// "Annuler": it has the focus when the popup opens. "Arrêter", then "Fermer", in
    /// the popup of a group once it was sent.
    Cancel,
    /// The action: "Supprimer" or "Ouvrir le shell".
    Action,
    /// "Dans mon terminal": the other place of a shell that can open in the app too.
    Terminal,
    /// The box of the names of a group: the arrows scroll it.
    Names,
    /// The box to tick of a refresh or a sync ([`crate::operate::option`]).
    Option,
    /// The field of the image of a debug container ([`crate::debug_shell`]).
    Image,
    /// "En ajouter un autre", when a debug container runs already.
    Another,
}

/// The confirmation popup of a request of the host.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConfirmPopup {
    /// The request on screen (a new request starts a new popup).
    pub request: Option<u64>,
    /// When the popup opened (the first change after the host sent it). Until
    /// [`CLICK_GUARD`] after that, its action button ignores every activation; a popup
    /// not stamped yet counts as just opened.
    pub opened_at: Option<Instant>,
    /// The button that has the focus ("Annuler" when the popup opens); `None` when the
    /// focus left both. Enter activates this button only.
    pub focus: Option<ConfirmButton>,
    /// The action button was pressed: the confirmation was sent and the popup waits for
    /// the host; a second press sends nothing.
    pub sent: bool,
    /// What the popup of a group shows.
    pub step: Option<GroupStep>,
    /// Since when. "Arrêter" and "Fermer" come under the pointer and the focus: until
    /// [`CLICK_GUARD`] after that, the press meant for the button before does nothing.
    pub step_at: Option<Instant>,
    /// "Arrêter" was pressed: a second press sends nothing.
    pub stop_sent: bool,
    /// What the popup asks, its option aside ([`crate::operate::asked`]): a new request
    /// about the same thing is the same popup, which keeps its focus.
    pub asked: Option<crate::operate::Asked>,
    /// Its first request, and when it opened.
    pub first: Option<(u64, Instant)>,
    /// What the user changed in the popup of a debug container.
    pub debug: DebugAsk,
}

/// The container chooser of an exec: the containers of the Pod, the keyboard row on
/// the default one (the first that is not ready, from the detail).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerChooser {
    /// The Pod.
    pub pod: ObjectKey,
    /// Its containers, in the order of the detail.
    pub containers: Vec<String>,
    /// The keyboard row.
    pub cursor: usize,
    /// Those a debug container can be beside: not an init container, nor a debug one.
    pub debuggable: Vec<String>,
}

impl ContainerChooser {
    /// The container of the keyboard row.
    pub fn selected(&self) -> Option<&str> {
        self.containers.get(self.cursor).map(String::as_str)
    }
}

// ------------------------------------------------------------------ what the host said

/// An action the host refused to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unavailable {
    /// The action.
    pub action: ProtectedAction,
    /// Why.
    pub code: Code,
    /// Its parameters.
    pub params: Params,
}

/// A short message after an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Toast {
    /// "Shell ouvert dans Terminal".
    Launched {
        /// The terminal.
        terminal: String,
    },
    /// "Commande copiée : collez-la dans un terminal".
    Copied,
    /// Why an action did not run.
    Reason {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// How the change of a Helm release ended ([`crate::release_changes::tell`]).
    Release {
        /// The key of its text.
        text: &'static str,
        /// The name of the release.
        name: String,
        /// The number of the revision it made.
        revision: u32,
        /// The revision that came back, for a roll back.
        to: u32,
    },
    /// "Suppression demandée : Pod api-0".
    DeleteRequested {
        /// The Kubernetes kind.
        kind: String,
        /// The name of the object.
        name: String,
    },
    /// "Modification appliquée : Deployment api".
    EditApplied {
        /// The Kubernetes kind.
        kind: String,
        /// The name of the object.
        name: String,
    },
    /// "Mise à l'échelle demandée : Deployment api à 5".
    Scaled {
        /// The Kubernetes kind.
        kind: String,
        /// The name of the workload.
        name: String,
        /// The replicas asked for.
        replicas: u32,
    },
    /// "Redémarrage demandé : Deployment api".
    Restarted {
        /// The Kubernetes kind.
        kind: String,
        /// The name of the workload.
        name: String,
    },
    /// "Cordonné : Node worker-1" (or "Décordonné : …").
    Cordoned {
        /// The Kubernetes kind.
        kind: String,
        /// The name of the Node.
        name: String,
        /// Cordoned (`true`) or uncordoned.
        unschedulable: bool,
    },
    /// "Suspendu : CronJob backup" (or "Repris : …").
    Suspended {
        /// The Kubernetes kind.
        kind: String,
        /// The name of the CronJob.
        name: String,
        /// Suspended (`true`) or resumed.
        suspend: bool,
    },
    /// "Job backup-manual-tq6nvk créé depuis CronJob backup".
    Triggered {
        /// The name of the Job created.
        job: String,
        /// The Kubernetes kind.
        kind: String,
        /// The name of the CronJob.
        name: String,
    },
    /// "Suppression demandée : 12 Pods": every object of a group was accepted.
    Group {
        /// The action.
        action: GroupAction,
        /// The Kubernetes kind of the objects.
        kind: String,
        /// How many.
        count: u32,
    },
    /// "Synchronisation demandée : Application shop": what an operator carries out.
    Requested {
        /// The text, with its `{kind}` and its `{name}` ([`kd_catalog::operate`]).
        text: &'static str,
        /// The Kubernetes kind.
        kind: String,
        /// The name of the object.
        name: String,
    },
    /// "Créé : Deployment api", or "4 objets créés" ([`crate::create`]).
    Created {
        /// The Kubernetes kind of the first one.
        kind: String,
        /// Its name.
        name: String,
        /// How many.
        count: u32,
    },
    /// "Copié dans le presse-papiers", of a copy with no place of its own to say it.
    TextCopied,
    /// "12 noms copiés".
    NamesCopied {
        /// How many.
        count: usize,
    },
    /// "Rien n'a été copié : le presse-papiers n'a pas accepté le texte".
    CopyFailed,
    /// "Drainage ouvert dans Terminal".
    DrainLaunched {
        /// The terminal.
        terminal: String,
    },
    /// "2 redirections de port de prod arrêtées": a context switch stopped the
    /// port-forwards of the previous context.
    ForwardsStopped {
        /// How many were running.
        count: usize,
        /// The previous context.
        context: String,
    },
}

/// The banner of an exec that did not open a terminal: what failed and the command to
/// run by hand. Also the banner of a failed delete or write (scale, restart, cordon,
/// suspend, trigger).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecBanner {
    /// Why.
    pub code: Code,
    /// Its parameters.
    pub params: Params,
    /// The command to copy, if there is one.
    pub command: Option<String>,
    /// No terminal opened and the command is not on the clipboard: the UI offers to
    /// copy it.
    pub manual: bool,
    /// The causes the server gave for a refused write (400, 422).
    pub causes: Vec<EditCause>,
}

/// What the UI shows after an action: a toast for a while, or a banner until closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtectedNotice {
    /// A toast; `shown_at` is set by the first wake-up after it arrived.
    Toast {
        /// The message.
        toast: Toast,
        /// When it was first shown.
        shown_at: Option<UnixMillis>,
    },
    /// A banner, until "Fermer".
    Banner(ExecBanner),
}

/// What the host answered about an edit, for the editor of its object
/// ([`crate::edit::reconcile`] takes it).
#[derive(Debug, Clone, PartialEq)]
pub enum EditAnswer {
    /// The draft was refused before its popup (`edit.no_change`, `edit.invalid_yaml`, a
    /// refused dry run…), or its `PATCH` failed (`edit.conflict`, `edit.forbidden`…):
    /// the editor shows why and keeps the draft.
    Refused {
        /// The object.
        object: ObjectKey,
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
        /// The causes the server gave (field and reason; no message for a Secret).
        causes: Vec<EditCause>,
    },
    /// The API server accepted the `PATCH`: the editor closes and the YAML is read
    /// again.
    Applied {
        /// The object.
        object: ObjectKey,
    },
}

impl EditAnswer {
    /// The object the answer is about.
    pub fn object(&self) -> &ObjectKey {
        match self {
            EditAnswer::Refused { object, .. } | EditAnswer::Applied { object } => object,
        }
    }
}

/// What the host said about the protected actions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProtectedData {
    /// The popup to show.
    pub confirmation: Option<Box<ConfirmationRequest>>,
    /// The last action the host refused, shown disabled with its reason.
    pub unavailable: Option<Unavailable>,
    /// The object of the detail, once it left the cluster: its actions are disabled.
    pub gone: Option<ObjectKey>,
    /// The toast or banner of the last action.
    pub notice: Option<ProtectedNotice>,
    /// The toast of a copy made while a banner shows, and when it was first shown: the banner
    /// stays, with its command.
    pub copy_toast: Option<(Toast, Option<UnixMillis>)>,
    /// The object whose delete the host accepted: its detail, if open, goes back to its
    /// list (taken by the next wake-up).
    pub deleted: Option<ObjectKey>,
    /// The CronJob a trigger came from and the Job the host created: the drawer, if it
    /// still shows the CronJob, opens the Job (taken by the next wake-up,
    /// [`open_triggered_job`]).
    pub triggered: Option<(ObjectKey, ObjectKey)>,
    /// The last answer about an edit, until its editor takes it.
    pub edit_answer: Option<EditAnswer>,
    /// How many answers of the host about a protected action arrived: a check of an
    /// edit under way ends at the next one ([`crate::edit::EditUi::checking`]).
    pub answers: u64,
    /// The popup of a group action, its progress, its result.
    pub group: GroupData,
    /// What the host said about a text to create.
    pub create: CreateData,
}

impl ProtectedData {
    /// Notes whether the object of `detail` is gone; `None`: no detail is shown.
    pub fn note_detail(&mut self, detail: Option<&DetailView>) {
        self.gone = detail
            .filter(|detail| matches!(detail.presence, DetailPresence::Deleted { .. }))
            .map(|detail| detail.key.clone());
    }

    /// Folds one event of the host about a protected action (each one counts in
    /// [`ProtectedData::answers`]). Other events are ignored.
    pub fn apply(&mut self, event: Event) {
        self.answers += 1;
        match event {
            Event::ConfirmationRequired { request } => {
                // The host forgot the popup of a group for this one.
                if !self.group.runs() {
                    self.group.close();
                }
                self.confirmation = Some(request);
            }
            Event::ConfirmationRejected {
                request,
                code,
                params,
            } => self.rejected(request, code, params),
            Event::ActionUnavailable {
                action,
                code,
                params,
            } => self.refused(action, code, params),
            // Its tab in the panel says the rest ([`crate::shell_panel`]).
            Event::ShellOpened { pod } => self.close_dialog_of(&pod),
            // The Files tab shows how it goes ([`crate::pod_files`]).
            Event::FileSending { pod } => self.close_dialog_of(&pod),
            // The page of the release shows how it goes ([`crate::release_changes`]).
            Event::ReleaseChanging { release } => self.close_dialog_of(&release),
            Event::ExecLaunched { pod, terminal, .. } => {
                self.close_dialog_of(&pod);
                // A drain answers with the exec events: its "pod" is the Node.
                if is_node(pod.kind) {
                    self.toast(Toast::DrainLaunched { terminal });
                } else {
                    self.toast(Toast::Launched { terminal });
                }
            }
            Event::ExecCopied {
                pod,
                command,
                copied,
                code,
                ..
            } => {
                self.close_dialog_of(&pod);
                if copied {
                    self.toast(Toast::Copied);
                } else {
                    self.notice = Some(ProtectedNotice::Banner(ExecBanner {
                        code,
                        params: Params::new(),
                        command: Some(command),
                        manual: true,
                        causes: Vec::new(),
                    }));
                }
            }
            Event::ExecUnavailable {
                pod, code, params, ..
            }
            | Event::ExecFailed {
                pod, code, params, ..
            } => {
                self.close_dialog_of(&pod);
                self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params)));
            }
            Event::DeleteRequested { object, kind_name } => {
                self.close_dialog_of(&object);
                self.toast(Toast::DeleteRequested {
                    kind: kind_name,
                    name: object.name.clone(),
                });
                self.deleted = Some(object);
            }
            Event::DeleteFailed {
                object,
                code,
                params,
                ..
            } => {
                self.close_dialog_of(&object);
                if code == Code::DeleteNotFound {
                    // The object is gone either way.
                    self.toast(Toast::Reason { code, params });
                } else {
                    self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params)));
                }
            }
            // The editor of the object shows why, the draft kept: no toast. With no
            // editor to take it, it becomes the banner ([`Self::edit_not_shown`]).
            Event::EditRejected {
                object,
                code,
                params,
                causes,
            }
            | Event::EditFailed {
                object,
                code,
                params,
                causes,
                ..
            } => {
                self.close_dialog_of(&object);
                self.edit_answer = Some(EditAnswer::Refused {
                    object,
                    code,
                    params,
                    causes,
                });
            }
            Event::EditApplied { object, kind_name } => {
                self.close_dialog_of(&object);
                self.toast(Toast::EditApplied {
                    kind: kind_name,
                    name: object.name.clone(),
                });
                self.edit_answer = Some(EditAnswer::Applied { object });
            }
            Event::WriteApplied {
                action,
                kind_name,
                job,
            } => {
                self.close_dialog_of(action.object());
                let name = action.object().name.clone();
                if let Some(texts) = kd_catalog::operate::texts(&action) {
                    self.toast(Toast::Requested {
                        text: texts.applied,
                        kind: kind_name,
                        name,
                    });
                    return;
                }
                let toast = match &action {
                    ProtectedAction::Scale { replicas, .. } => Toast::Scaled {
                        kind: kind_name,
                        name,
                        replicas: *replicas,
                    },
                    ProtectedAction::Cordon { unschedulable, .. } => Toast::Cordoned {
                        kind: kind_name,
                        name,
                        unschedulable: *unschedulable,
                    },
                    ProtectedAction::Suspend { suspend, .. } => Toast::Suspended {
                        kind: kind_name,
                        name,
                        suspend: *suspend,
                    },
                    ProtectedAction::Trigger { object } => {
                        let job = job.unwrap_or_default();
                        if let (Some(namespace), false) = (&object.namespace, job.is_empty()) {
                            self.triggered = Some((object.clone(), job_key(namespace, &job)));
                        }
                        Toast::Triggered {
                            job,
                            kind: kind_name,
                            name,
                        }
                    }
                    _ => Toast::Restarted {
                        kind: kind_name,
                        name,
                    },
                };
                self.toast(toast);
            }
            Event::WriteFailed {
                action,
                code,
                params,
                causes,
                ..
            } => {
                self.close_dialog_of(action.object());
                self.write_refused(code, params, causes);
            }
            _ => {}
        }
    }

    /// A write that did not go through: a banner with what the cluster answered. A toast
    /// when there is nothing to do but know it: the object or its version is gone, its
    /// operator already works on it or would undo it, it runs that version already.
    fn write_refused(&mut self, code: Code, params: Params, causes: Vec<EditCause>) {
        if matches!(
            code,
            Code::ScaleNotFound
                | Code::RestartNotFound
                | Code::CordonNotFound
                | Code::SuspendNotFound
                | Code::TriggerNotFound
                | Code::WriteNotFound
                | Code::WriteSyncRunning
                | Code::WriteRenewRunning
                | Code::WriteRevisionGone
                | Code::WriteRevisionCurrent
                | Code::WriteRevisionNoSource
                | Code::WriteAutoSync
                | Code::WriteBeingDeleted
                | Code::WriteNotDeleting
                | Code::WriteFinalizerGone
                | Code::WriteRolloutIdle
                | Code::WriteRolloutAborted
                | Code::WriteRolloutNotAborted
                | Code::WriteRolloutNoStep
                | Code::WriteRolloutHeld
                | Code::WriteRolloutNoPods
                | Code::WriteRolloutUndone
                | Code::WritePolicyNotApplied
                | Code::WritePolicyModeSame
                | Code::WritePolicyModeFixed
                | Code::WriteExceptionsOff
                | Code::WriteExceptionsNoNamespace
                | Code::WriteExceptionExists
                | Code::WriteExceptionGone
        ) {
            self.toast(Toast::Reason { code, params });
        } else {
            let mut banner = exec_banner(code, params);
            banner.causes = causes;
            self.notice = Some(ProtectedNotice::Banner(banner));
        }
    }

    /// Folds one event of the host about a group action.
    pub fn apply_group(&mut self, event: Event) {
        // To answer a request of a group, the host forgot the popup of one object and the
        // check of an edit: both end here too. A progress is no answer.
        if let Event::GroupConfirmationRequired { .. } | Event::GroupUnavailable { .. } = &event {
            self.answers += 1;
            self.confirmation = None;
        }
        if let Some(toast) = self.group.apply(event) {
            self.toast(toast);
        }
    }

    /// Folds one event of the host about a text to create.
    pub fn apply_create(&mut self, event: Event) {
        // To check the text, the host forgot the check of an edit: it ends here too.
        if let Event::CreateRejected { .. } | Event::CreateConfirmationRequired { .. } = &event {
            self.answers += 1;
        }
        if let Some(toast) = self.create.apply(event) {
            self.toast(toast);
        }
    }

    /// The request is no longer pending (`protected.request_stale`): its popup closes
    /// with a toast.
    fn rejected(&mut self, request: u64, code: Code, params: Params) {
        let current = self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.request == request);
        if !current {
            return;
        }
        self.confirmation = None;
        self.toast(Toast::Reason { code, params });
    }

    /// The host refused to start `action`, and the reason is said. It stays on the action, shown
    /// disabled, only when it is about the object itself: the network, the identity, the session,
    /// a uid not read yet or kubectl may be there at the next try.
    fn refused(&mut self, action: ProtectedAction, code: Code, params: Params) {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.action == action)
        {
            self.confirmation = None;
        }
        // The read before a popup failed: that says nothing about the next try, so the
        // action stays enabled.
        use kd_api::codes::CodeFamily;
        if matches!(code.family(), CodeFamily::Read | CodeFamily::Write) {
            self.write_refused(code, params, Vec::new());
            return;
        }
        if code == Code::ExecKubectlNotFound {
            self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params.clone())));
        } else {
            self.toast(Toast::Reason {
                code,
                params: params.clone(),
            });
        }
        if !matches!(
            code,
            Code::ProtectedInvalidTarget | Code::ExecInvalidArgument
        ) {
            return;
        }
        self.unavailable = Some(Unavailable {
            action,
            code,
            params,
        });
    }

    /// Closes the popups that wait for an answer: what they tell was read by the user before.
    pub(crate) fn close_questions(&mut self) {
        self.confirmation = None;
        if self.group.progress.is_none() && self.group.report.is_none() {
            self.group.confirmation = None;
        }
    }

    /// Closes the popup once its action answered.
    fn close_dialog_of(&mut self, object: &ObjectKey) {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|pending| &pending.object == object)
        {
            self.confirmation = None;
        }
    }

    /// The toast to show.
    pub fn shown_toast(&self) -> Option<&Toast> {
        match (&self.copy_toast, &self.notice) {
            (Some((toast, _)), _) | (None, Some(ProtectedNotice::Toast { toast, .. })) => {
                Some(toast)
            }
            _ => None,
        }
    }

    /// How a copy ended.
    pub(crate) fn copy_said(&mut self, toast: Toast) {
        if matches!(self.notice, Some(ProtectedNotice::Banner(_))) {
            self.copy_toast = Some((toast, None));
        } else {
            self.toast(toast);
        }
    }

    pub(crate) fn toast(&mut self, toast: Toast) {
        self.copy_toast = None;
        self.notice = Some(ProtectedNotice::Toast {
            toast,
            shown_at: None,
        });
    }

    /// An answer about an edit that no editor took ([`crate::edit::reconcile`]): its
    /// editor went (the object deleted, its read failed, the YAML tab left), or it is
    /// about another object. A refused check or a failed `PATCH` is then the banner of a
    /// failed write: the code, what the cluster answered, its causes, and the
    /// `kubectl auth can-i` command of a 403 to copy. A 404 is a toast (the object is
    /// gone either way). An applied edit already has its toast.
    pub fn edit_not_shown(&mut self, answer: Option<EditAnswer>) {
        let Some(EditAnswer::Refused {
            code,
            params,
            causes,
            ..
        }) = answer
        else {
            return;
        };
        if code == Code::EditNotFound {
            self.toast(Toast::Reason { code, params });
        } else {
            let mut banner = exec_banner(code, params);
            banner.causes = causes;
            self.notice = Some(ProtectedNotice::Banner(banner));
        }
    }

    /// Shows `code` as a toast (an action the UI knows is unavailable, such as `s`
    /// while the identity is not confirmed).
    pub fn show_reason(&mut self, code: Code, params: Params) {
        self.toast(Toast::Reason { code, params });
    }

    /// "Lancer dans un terminal" opened no terminal: exactly what an exec shows. The
    /// command copied is the toast "Commande copiée : collez-la dans un terminal"; not
    /// copied, or a script that could not be written, is the exec banner (rule L6,
    /// priority 1) until "Fermer". A terminal that opened is the note next to the
    /// button ([`crate::source::HostData::login_opened`]), not here.
    pub fn login_not_opened(&mut self, outcome: LoginTerminalOutcome) {
        match outcome {
            LoginTerminalOutcome::Launched { .. } => {}
            LoginTerminalOutcome::Copied { copied: true, .. } => self.toast(Toast::Copied),
            LoginTerminalOutcome::Copied { command, code, .. } => {
                self.notice = Some(ProtectedNotice::Banner(ExecBanner {
                    code,
                    params: Params::new(),
                    command: Some(command),
                    manual: true,
                    causes: Vec::new(),
                }));
            }
            LoginTerminalOutcome::Failed { code, params } => {
                self.notice = Some(ProtectedNotice::Banner(exec_banner(code, params)));
            }
        }
    }

    /// The host refused a port-forward request: kubectl missing is a banner with what
    /// to do (as for an exec), any other reason a toast.
    pub fn forward_unavailable(&mut self, code: Code, params: Params) {
        if code == Code::PortForwardKubectlNotFound {
            self.notice = Some(ProtectedNotice::Banner(ExecBanner {
                code,
                params,
                command: None,
                manual: false,
                causes: Vec::new(),
            }));
        } else {
            self.toast(Toast::Reason { code, params });
        }
    }

    /// "Copier les noms" copied `count` names.
    pub fn names_copied(&mut self, count: usize) {
        self.copy_said(Toast::NamesCopied { count });
    }

    /// A context switch stopped `count` running port-forwards of `context`.
    pub fn forwards_stopped(&mut self, count: usize, context: String) {
        self.toast(Toast::ForwardsStopped { count, context });
    }

    /// Time goes by: a toast gets its first time, then goes after [`TOAST_MILLIS`].
    pub fn tick(&mut self, now: UnixMillis) {
        let ends = |shown_at: &mut Option<UnixMillis>| {
            let since = *shown_at.get_or_insert(now);
            now - since >= TOAST_MILLIS
        };
        if let Some(ProtectedNotice::Toast { shown_at, .. }) = self.notice.as_mut()
            && ends(shown_at)
        {
            self.notice = None;
        }
        if let Some((_, shown_at)) = self.copy_toast.as_mut()
            && ends(shown_at)
        {
            self.copy_toast = None;
        }
    }
}

/// The banner of an exec, drain, delete or write failure: the command of
/// `exec.kubectl_not_found`, or the `kubectl auth can-i` command of a refused delete or
/// write, is in its parameters.
fn exec_banner(code: Code, params: Params) -> ExecBanner {
    let command = params.get(param::COMMAND).cloned();
    ExecBanner {
        code,
        params,
        command,
        manual: false,
        causes: Vec::new(),
    }
}

// ------------------------------------------------------------------ rules

/// Which action that needs the cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// Exec (`s`, "Terminal", "Shell").
    Exec,
    /// "Supprimer…" (⌘⌫).
    Delete,
    /// "Éditer" (⌘E): the editor of the YAML tab, then "Vérifier…".
    Edit,
    /// "Redirection de port…" (`⇧F`).
    PortForward,
    /// "Mettre à l'échelle…": its dialog, then the popup of the host.
    Scale,
    /// "Redémarrer…": the popup of the host.
    Restart,
    /// "Cordonner…" or "Décordonner…": the popup of the host.
    Cordon,
    /// "Suspendre…" or "Reprendre…": the popup of the host.
    Suspend,
    /// "Déclencher…": the popup of the host.
    Trigger,
    /// "Drainer…": the popup of the host, then kubectl in a terminal.
    Drain,
    /// "Actualiser…": the popup of the host.
    Refresh,
    /// "Synchroniser…": the popup of the host.
    Sync,
    /// "Resynchroniser…": the popup of the host.
    Resync,
    /// "Renouveler…": the popup of the host.
    Renew,
    /// "Revenir en arrière…": the popup of the host.
    Rollback,
    /// "Mettre à jour…" of a Helm release: its page, then the popup of the host.
    Upgrade,
    /// An order of a Rollout of Argo Rollouts: the popup of the host.
    Rollout,
    /// The mode or an exception of a rule: the popup of the host.
    Policy,
}

/// Why an action is disabled before the host is even asked: an identity not confirmed,
/// and for any action but the exec and the drain (kubectl talks to the cluster) no
/// connection. `None`: enabled.
pub fn block_reason(frame: &Frame, kind: ActionKind) -> Option<(Code, Params)> {
    if !frame.status.connection.identity.is_confirmed() {
        return Some((Code::ProtectedIdentityUnconfirmed, Params::new()));
    }
    if matches!(kind, ActionKind::Exec | ActionKind::Drain) {
        return None;
    }
    offline(frame)
}

/// Why nothing can be asked of the cluster: there is no connection. `None`: there is one.
pub fn offline(frame: &Frame) -> Option<(Code, Params)> {
    if *frame.status.connection.shown_state() == ConnectionState::Connected {
        return None;
    }
    let context = frame.context_name().unwrap_or_default().to_string();
    let params = Params::from([(param::CONTEXT.to_string(), context)]);
    Some((Code::ProtectedOffline, params))
}

/// Why nothing can be done to `object`: it left the cluster while its detail was open, or with
/// its row in a list whose order is frozen.
pub fn gone_block(
    frame: &Frame,
    data: &ProtectedData,
    object: &ObjectKey,
) -> Option<(Code, Params)> {
    let gone = data.gone.as_ref() == Some(object)
        || frame.pods.is_greyed(object)
        || frame.external_secrets.is_greyed(object)
        || frame.kind_view.table.is_greyed(object);
    gone.then(|| (Code::ProtectedObjectGone, Params::new()))
}

/// Why the action button of the popup on screen is off: the connection changed under it, and
/// what opened it would be off too ([`block_reason`]). A popup whose button hands over to
/// kubectl does not wait for the network.
pub fn confirm_block(frame: &Frame, data: &ProtectedData) -> Option<(Code, Params)> {
    let kind = match &data.confirmation {
        Some(request) => match (&request.action, &request.exec) {
            (ProtectedAction::Exec { .. }, exec)
                if !exec.as_ref().is_some_and(ExecFacts::in_app) =>
            {
                ActionKind::Exec
            }
            (ProtectedAction::Drain { .. }, _) => ActionKind::Drain,
            _ => ActionKind::Edit,
        },
        None => ActionKind::Edit,
    };
    block_reason(frame, kind)
}

/// Why an exec into `pod` is disabled: [`gone_block`], [`block_reason`], or the host refused one.
pub fn exec_block(frame: &Frame, data: &ProtectedData, pod: &ObjectKey) -> Option<(Code, Params)> {
    if let Some(reason) =
        gone_block(frame, data, pod).or_else(|| block_reason(frame, ActionKind::Exec))
    {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match &unavailable.action {
        ProtectedAction::Exec { pod: refused, .. } if refused == pod => {
            Some((unavailable.code, unavailable.params.clone()))
        }
        _ => None,
    }
}

/// Why the drain of `node` is disabled: [`block_reason`] (not offline: kubectl talks
/// to the cluster), or the host refused it (kubectl missing, a name read as an option).
pub fn drain_block(
    frame: &Frame,
    data: &ProtectedData,
    node: &ObjectKey,
) -> Option<(Code, Params)> {
    if let Some(reason) = block_reason(frame, ActionKind::Drain) {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match &unavailable.action {
        ProtectedAction::Drain {
            object: refused, ..
        } if refused == node => Some((unavailable.code, unavailable.params.clone())),
        _ => None,
    }
}

/// Why the delete of `object` is disabled: [`block_reason`], or the host refused it.
pub fn delete_block(
    frame: &Frame,
    data: &ProtectedData,
    object: &ObjectKey,
) -> Option<(Code, Params)> {
    if let Some(reason) = block_reason(frame, ActionKind::Delete) {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match &unavailable.action {
        ProtectedAction::Delete { object: refused } if refused == object => {
            Some((unavailable.code, unavailable.params.clone()))
        }
        _ => None,
    }
}

/// Why the edit of `object` is disabled: [`gone_block`], [`block_reason`], or the host refused
/// it (the same gate on the action bar, the menu of a row, the palette, ⌘E and "Vérifier…").
pub fn edit_block(
    frame: &Frame,
    data: &ProtectedData,
    object: &ObjectKey,
) -> Option<(Code, Params)> {
    if let Some(reason) =
        gone_block(frame, data, object).or_else(|| block_reason(frame, ActionKind::Edit))
    {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match &unavailable.action {
        ProtectedAction::Edit { object: refused } if refused == object => {
            Some((unavailable.code, unavailable.params.clone()))
        }
        _ => None,
    }
}

/// Why the write `kind` of `object` (a scale, a restart, a cordon or an uncordon, a
/// suspend or a resume, a trigger, a rollback, a request of [`crate::operate`]) is
/// disabled: [`gone_block`], [`block_reason`], or the host refused it (the same gate on the
/// action bar, the menu of a row and the palette). Any other
/// `kind` is not gated here.
pub fn write_block(
    frame: &Frame,
    data: &ProtectedData,
    object: &ObjectKey,
    kind: ActionKind,
) -> Option<(Code, Params)> {
    if let Some(reason) = gone_block(frame, data, object).or_else(|| block_reason(frame, kind)) {
        return Some(reason);
    }
    let unavailable = data.unavailable.as_ref()?;
    match (&unavailable.action, kind) {
        (
            ProtectedAction::Scale {
                object: refused, ..
            },
            ActionKind::Scale,
        )
        | (ProtectedAction::Restart { object: refused }, ActionKind::Restart)
        | (
            ProtectedAction::Cordon {
                object: refused, ..
            },
            ActionKind::Cordon,
        )
        | (
            ProtectedAction::Suspend {
                object: refused, ..
            },
            ActionKind::Suspend,
        )
        | (ProtectedAction::Trigger { object: refused }, ActionKind::Trigger)
            if refused == object =>
        {
            Some((unavailable.code, unavailable.params.clone()))
        }
        (refused, kind)
            if refused.object() == object && crate::operate::kind_of(refused) == Some(kind) =>
        {
            Some((unavailable.code, unavailable.params.clone()))
        }
        _ => None,
    }
}

/// Drops a refusal about an object the detail no longer shows.
pub fn forget_on_navigation(ui: &UiState, data: &mut ProtectedData) {
    let open = ui.detail.as_ref().map(|detail| &detail.key);
    if data
        .unavailable
        .as_ref()
        .is_some_and(|unavailable| Some(unavailable.action.object()) != open)
    {
        data.unavailable = None;
    }
}

/// Whether a delete, an edit or a write (scale, restart, cordon, suspend, trigger) was
/// confirmed and waits for the host: it cannot be cancelled any more ("Annuler"
/// disabled, Escape held).
pub fn write_in_flight(ui: &ProtectedUi, data: &ProtectedData) -> bool {
    data.confirmation.as_ref().is_some_and(|pending| {
        (matches!(
            pending.action,
            ProtectedAction::Delete { .. }
                | ProtectedAction::ForceDelete { .. }
                | ProtectedAction::Edit { .. }
        ) || pending.action.is_write())
            && ui.popup.sent
            && ui.popup.request == Some(pending.request)
    })
}

/// What "Annuler", Escape or Enter on "Annuler" sends while a popup is open: the
/// cancel. Nothing for a delete, an edit or a write already sent: it cannot be
/// cancelled, the popup waits for the host.
pub fn cancel_commands(ui: &ProtectedUi, data: &ProtectedData) -> Vec<Command> {
    if data.confirmation.is_none() || write_in_flight(ui, data) {
        return Vec::new();
    }
    vec![Command::CancelProtectedAction]
}

/// The request of the popup on screen: a text to create, a group, else one object. The host
/// numbers them all with one counter.
pub fn pending_request(data: &ProtectedData) -> Option<u64> {
    let several = data.create.request().or_else(|| data.group.request());
    several.or_else(|| {
        data.confirmation
            .as_ref()
            .map(|confirmation| confirmation.request)
    })
}

/// Whether a dialog of a protected action is open, be it under the context picker: its popup,
/// its form or the chooser. The editor of "Créer depuis un YAML…" counts by what it holds
/// ([`crate::create::holds`]).
pub fn dialog_waits(ui: &ProtectedUi, data: &ProtectedData) -> bool {
    pending_request(data).is_some()
        || ui.policy.is_some()
        || ui.scale.is_some()
        || ui.group.scale.is_some()
        || ui.chooser.is_some()
}

/// Keeps the popup state with the request of the host: a new request opens a new
/// popup at `now`, "Annuler" focused, nothing sent; no request closes it. A new request
/// about the same thing (its box was ticked, what it reads came) is the same popup: the
/// focus stays, the guard of the action starts again. In the popup of a group, "Arrêter"
/// then "Fermer" take the focus as they come. A popup that was hidden ([`hide_popup`]) is
/// stamped again at `now`.
pub fn reconcile_popup(ui: &mut ProtectedUi, data: &ProtectedData, now: Instant) {
    let request = pending_request(data);
    if ui.popup.request != request {
        let asked = crate::operate::asked(data);
        let same = asked.is_some() && ui.popup.asked == asked && !ui.popup.sent;
        ui.popup = match request {
            Some(_) if same => ConfirmPopup {
                request,
                opened_at: Some(now),
                ..std::mem::take(&mut ui.popup)
            },
            Some(first) => ConfirmPopup {
                request,
                opened_at: Some(now),
                focus: Some(ConfirmButton::Cancel),
                asked,
                first: Some((first, now)),
                debug: crate::debug_shell::first_ask(ui.debug_retry.take(), data),
                ..ConfirmPopup::default()
            },
            None => ConfirmPopup::default(),
        };
    }
    if request.is_some() {
        ui.popup.opened_at.get_or_insert(now);
    }
    let step = crate::group::step(ui, data);
    if ui.popup.step != step || (step.is_some() && ui.popup.step_at.is_none()) {
        ui.popup.step = step;
        ui.popup.step_at = Some(now);
        if step.is_some_and(|step| step != GroupStep::Asking) {
            ui.popup.focus = Some(ConfirmButton::Cancel);
        }
    }
}

/// The context picker or a dialog of live mode covers the popup, which comes back as it
/// opened: "Annuler" takes the focus, and the guard of its buttons starts again
/// ([`reconcile_popup`]). The second click on what covered it would fall on them.
pub fn hide_popup(ui: &mut ProtectedUi) {
    ui.popup.opened_at = None;
    ui.popup.step_at = None;
    ui.popup.focus = ui.popup.request.map(|_| ConfirmButton::Cancel);
}

/// When the guard of the popup ends, while one runs: of its action button after it
/// opened, of "Arrêter" and "Fermer" after they came. A popup not stamped yet
/// ([`reconcile_popup`]) has no end yet: [`action_guarded`] holds it.
pub fn popup_guard_end(ui: &UiState, data: &ProtectedData) -> Option<Instant> {
    let request = pending_request(data)?;
    let popup = &ui.protected.popup;
    if popup.request != Some(request) {
        return None;
    }
    let since = match popup.step {
        Some(GroupStep::Sending | GroupStep::Result) => popup.step_at?,
        Some(GroupStep::Asking) | None => popup.opened_at?,
    };
    let end = since.checked_add(CLICK_GUARD)?;
    (ui.clock.now() < end).then_some(end)
}

/// Whether the action button of the popup ignores activations now (for a group,
/// "Arrêter" and "Fermer" too): its guard runs, or the popup is not stamped yet (it just
/// arrived).
pub fn action_guarded(ui: &UiState, data: &ProtectedData) -> bool {
    let Some(request) = pending_request(data) else {
        return false;
    };
    let popup = &ui.protected.popup;
    popup.request != Some(request)
        || popup.opened_at.is_none()
        || popup.step != crate::group::step(&ui.protected, data)
        || popup_guard_end(ui, data).is_some()
}

/// The action button of the popup pressed (a click, or Enter or Space while it has the
/// focus): the confirmation to send, marked sent. The button is then disabled and has
/// the focus no more: Enter activates nothing. `None` while its guard runs, once it was
/// sent (no double send), while the popup reads what it asks about, or without a popup.
pub fn press_action(ui: &mut UiState, data: &ProtectedData) -> Option<Command> {
    if let Some(ProtectedModal::Debug(_)) = modal(ui, data) {
        return crate::debug_shell::press(ui, data);
    }
    let request = take_press(ui, data)?;
    let in_app = data
        .confirmation
        .as_ref()
        .and_then(|confirmation| confirmation.exec.as_ref())
        .is_some_and(ExecFacts::in_app);
    Some(if data.create.request().is_some() {
        Command::ConfirmCreate { request }
    } else if data.group.request().is_some() {
        Command::ConfirmGroupAction { request }
    } else if in_app {
        Command::OpenShell { request }
    } else {
        Command::ConfirmProtectedAction { request }
    })
}

/// "Dans mon terminal" pressed, with the rules of [`press_action`]: the shell opens in the
/// terminal of the user. `None` when the popup does not offer it ([`offers_terminal`]).
pub fn press_terminal(ui: &mut UiState, data: &ProtectedData) -> Option<Command> {
    if !data.confirmation.as_deref().is_some_and(offers_terminal) {
        return None;
    }
    let request = take_press(ui, data)?;
    Some(Command::ConfirmProtectedAction { request })
}

/// Whether the popup has the second button: the shell can open in the app, which is what
/// its action button does, and in the terminal of the user. Never for a debug container of the
/// app: kubectl would add another one, that nothing ends.
pub fn offers_terminal(request: &ConfirmationRequest) -> bool {
    request
        .exec
        .as_ref()
        .is_some_and(|facts| facts.in_app() && facts.in_terminal() && facts.debug.is_none())
}

/// Takes the one press of the popup, for its request; `None` while its guard runs, once
/// it was sent, or without a popup.
pub(crate) fn take_press(ui: &mut UiState, data: &ProtectedData) -> Option<u64> {
    let request = pending_request(data)?;
    if action_guarded(ui, data) || ui.protected.popup.sent || crate::operate::reads(data) {
        return None;
    }
    ui.protected.popup.sent = true;
    ui.protected.popup.focus = None;
    Some(request)
}

/// What the safe button of the popup of a group does.
#[derive(Debug, Clone, PartialEq)]
pub enum GroupLeave {
    /// Nothing: its guard runs, or everything is sent.
    Stay,
    /// "Annuler": this command, and the popup closes.
    Cancel(Command),
    /// "Arrêter": this command. The popup stays until the last answer.
    Stop(Command),
    /// "Fermer": the popup closes. Nothing is sent.
    Close,
}

/// The safe button of the popup of a group: pressed, or Escape (`escape`). Escape
/// stops a group at once, with no guard: it is never the end of the press that sent it.
/// It does not close a result that just came: it was meant for "Arrêter".
pub fn leave_group(ui: &mut UiState, data: &ProtectedData, escape: bool) -> GroupLeave {
    let Some(request) = data.group.request() else {
        return GroupLeave::Stay;
    };
    let guarded = action_guarded(ui, data);
    match crate::group::step(&ui.protected, data) {
        Some(GroupStep::Asking) => GroupLeave::Cancel(Command::CancelGroupAction),
        Some(GroupStep::Sending)
            if crate::group::can_stop(&ui.protected, data) && (escape || !guarded) =>
        {
            ui.protected.popup.stop_sent = true;
            GroupLeave::Stop(Command::StopGroupAction { request })
        }
        Some(GroupStep::Result) if !guarded => GroupLeave::Close,
        _ => GroupLeave::Stay,
    }
}

/// The container chooser of the Pod of `detail`: its containers, the keyboard row on the one
/// the tab "Fichiers" starts with. `None` for another kind or a Pod without container.
pub fn chooser_for(detail: &DetailView) -> Option<ContainerChooser> {
    let DetailSummary::Pod(pod) = &detail.summary else {
        return None;
    };
    let containers: Vec<String> = pod
        .containers
        .iter()
        .filter(|container| crate::debug_shell::can_enter(container))
        .map(|container| container.name.clone())
        .collect();
    if containers.is_empty() {
        return None;
    }
    let cursor = crate::pod_files::first_container(detail)
        .and_then(|name| containers.iter().position(|candidate| *candidate == name))
        .unwrap_or(0);
    Some(ContainerChooser {
        pod: detail.key.clone(),
        containers,
        cursor,
        debuggable: crate::debug_shell::debuggable(&pod.containers),
    })
}

/// Opens the container chooser of the exec waiting for its detail, once the detail is
/// there. An exec waiting for a detail that is no longer open is dropped.
pub fn open_pending_exec(ui: &mut UiState, detail: Option<&DetailView>) {
    let Some(pod) = ui.protected.exec_pending.clone() else {
        return;
    };
    let open = ui.detail.as_ref().map(|state| &state.key);
    if open != Some(&pod) {
        ui.protected.exec_pending = None;
        return;
    }
    let Some(detail) = detail.filter(|detail| detail.key == pod) else {
        return;
    };
    ui.protected.exec_pending = None;
    ui.protected.chooser = chooser_for(detail);
}

/// The request of an exec into the container of the chooser. The script it opens prints
/// its lines in `language`, the language the UI shows.
pub fn exec_request(chooser: &ContainerChooser, language: Locale) -> Option<Command> {
    let container = chooser.selected()?.to_string();
    Some(Command::RequestProtectedAction {
        action: ProtectedAction::Exec {
            pod: chooser.pod.clone(),
            container,
            shell: ExecShellChoice::Settings,
            language: language.code().to_string(),
        },
    })
}

/// The request of a debug container beside the container of row `index` of the chooser.
/// `None` beside one that cannot have it.
pub fn debug_request(
    chooser: &ContainerChooser,
    index: usize,
    language: Locale,
) -> Option<Command> {
    let container = chooser.containers.get(index)?;
    if !chooser.debuggable.contains(container) {
        return None;
    }
    Some(Command::RequestProtectedAction {
        action: ProtectedAction::Exec {
            pod: chooser.pod.clone(),
            container: container.clone(),
            shell: ExecShellChoice::KubectlDebug,
            language: language.code().to_string(),
        },
    })
}

/// The request of "Supprimer…" of `object`: the host answers with its confirmation popup
/// or why it cannot run. Nothing is deleted before "Supprimer" of that popup.
pub fn delete_request(object: &ObjectKey) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Delete {
            object: object.clone(),
        },
    }
}

/// The request of "Redémarrer…" of `object`: the host answers with its confirmation
/// popup or why it cannot run. Nothing is restarted before "Redémarrer" of that popup.
pub fn restart_request(object: &ObjectKey) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Restart {
            object: object.clone(),
        },
    }
}

/// The request of "Cordonner…" (`unschedulable`) or "Décordonner…" of the Node `node`:
/// the host answers with its confirmation popup or why it cannot run. Nothing is sent
/// before "Cordonner" or "Décordonner" of that popup.
pub fn cordon_request(node: &ObjectKey, unschedulable: bool) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Cordon {
            object: node.clone(),
            unschedulable,
        },
    }
}

/// The request of "Suspendre…" (`suspend`) or "Reprendre…" of the CronJob `cron_job`:
/// the host answers with its confirmation popup or why it cannot run. Nothing is sent
/// before "Suspendre" or "Reprendre" of that popup.
pub fn suspend_request(cron_job: &ObjectKey, suspend: bool) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Suspend {
            object: cron_job.clone(),
            suspend,
        },
    }
}

/// The request of "Déclencher…" of the CronJob `cron_job`: the host answers with its
/// confirmation popup (the name of the Job) or why it cannot run. No Job is created
/// before "Créer le Job" of that popup.
pub fn trigger_request(cron_job: &ObjectKey) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Trigger {
            object: cron_job.clone(),
        },
    }
}

/// The request of "Drainer…" of the Node `node`: the host answers with its confirmation
/// popup or why it cannot run. No terminal opens before "Drainer dans un terminal" of
/// that popup; its script prints its lines in `language`, the language the UI shows.
pub fn drain_request(node: &ObjectKey, language: Locale) -> Command {
    Command::RequestProtectedAction {
        action: ProtectedAction::Drain {
            object: node.clone(),
            language: language.code().to_string(),
        },
    }
}

/// The key of the Job `job` of `namespace` (a trigger created it).
fn job_key(namespace: &str, job: &str) -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("batch", "jobs")),
        namespace,
        job,
    )
}

/// The host created the Job of a trigger: when the drawer still shows its CronJob, the
/// Job opens as a related object does, over the list of the Jobs (⌘[ goes back to the
/// CronJob). Taken once; nothing else moves. The editor of the YAML of the CronJob, if
/// open, stays with its draft: the toast names the Job (this move skips the question
/// "Abandonner les modifications ?").
pub fn open_triggered_job(
    ui: &mut UiState,
    data: &mut ProtectedData,
    kinds: &KindList,
) -> Vec<Effect> {
    let Some((cron_job, job)) = data.triggered.take() else {
        return Vec::new();
    };
    if ui.detail.as_ref().map(|detail| &detail.key) != Some(&cron_job)
        || crate::edit::editor(ui).is_some()
    {
        return Vec::new();
    }
    // No key asked for it: what stands beside the page keeps the keyboard.
    let in_sidebar = ui.focus == Region::Sidebar;
    let beside = in_sidebar || ui.assistant.focused || ui.picker.open;
    let list = crate::palette::list_screen(&job, kinds);
    let mut effects = crate::drawer::open_object(ui, list, job, DetailTab::Overview);
    if beside {
        effects.retain(|effect| !matches!(effect, Effect::Focus(_)));
    }
    if in_sidebar {
        ui.focus = Region::Sidebar;
    }
    effects
}

/// "Mettre à l'échelle…" of `object`: its dialog opens, empty until the replicas the app
/// holds are known ([`prefill_scale`]). Nothing is sent.
pub fn open_scale(ui: &mut UiState, object: &ObjectKey) -> Vec<Effect> {
    ui.protected.scale = Some(ScaleDialog {
        object: object.clone(),
        value: String::new(),
        current: None,
        typed: false,
    });
    Vec::new()
}

/// The label of the `spec.replicas` field of the summary of a workload (the hook of
/// kd-core names its fields by their catalog key).
const DESIRED_FIELD: &str = "kinds.field.desired";

/// The replicas the app holds for `object`: the `spec.replicas` of its detail, else its
/// row of the generic list shown (`Desired` of a ReplicaSet, the total of `Ready`
/// "2/3" of a Deployment or a StatefulSet). No request is made for it.
pub fn held_replicas(
    frame: &Frame,
    detail: Option<&DetailView>,
    object: &ObjectKey,
) -> Option<u32> {
    let from_detail =
        detail
            .filter(|detail| &detail.key == object)
            .and_then(|detail| match &detail.summary {
                DetailSummary::Resource(summary) => summary
                    .fields
                    .iter()
                    .find(|field| field.label == DESIRED_FIELD)
                    .and_then(|field| field.value.trim().parse().ok()),
                _ => None,
            });
    from_detail.or_else(|| {
        let view = &frame.kind_view;
        let row = view.table.rows.iter().find(|row| &row.key == object)?;
        match row.cell_named(&view.columns, "Desired") {
            Some(kd_api::resources::CellValue::Integer(desired)) => u32::try_from(*desired).ok(),
            _ => match row.cell_named(&view.columns, "Ready") {
                Some(kd_api::resources::CellValue::Text(ready)) => {
                    let (_, total) = ready.split_once('/')?;
                    total.trim().parse().ok()
                }
                _ => None,
            },
        }
    })
}

/// Keeps the scale dialog with the replicas the app holds (`held`): the field is
/// prefilled with them until the user types.
pub fn prefill_scale(ui: &mut ProtectedUi, held: Option<u32>) {
    let Some(dialog) = ui.scale.as_mut() else {
        return;
    };
    if held.is_none() || dialog.current == held {
        return;
    }
    dialog.current = held;
    if !dialog.typed
        && let Some(replicas) = held
    {
        dialog.value = replicas.to_string();
    }
}

/// The text of the field of the scale dialog changed.
pub fn type_scale(ui: &mut ProtectedUi, text: String) {
    if let Some(dialog) = ui.scale.as_mut() {
        dialog.value = text;
        dialog.typed = true;
    }
}

/// Enter or "Continuer…" in the scale dialog: the request of the scale to the replicas
/// typed (the host answers with its popup "3 → 5", or why it cannot run), and the
/// dialog closes. `None` (the dialog stays) while the field is not a number from 0 to
/// [`MAX_REPLICAS`].
pub fn submit_scale(ui: &mut ProtectedUi) -> Option<Command> {
    let dialog = ui.scale.as_ref()?;
    let replicas = dialog.replicas()?;
    let object = dialog.object.clone();
    ui.scale = None;
    Some(Command::RequestProtectedAction {
        action: ProtectedAction::Scale { object, replicas },
    })
}

/// "Shell" or "Terminal" clicked: starts an exec into `pod`
/// ([`crate::keys::start_exec`]), unless a click guard runs: the click is the second
/// half of the double click that opened the detail, or the chain drawer.
pub fn exec_click(ui: &mut UiState, pod: ObjectKey) -> Vec<Effect> {
    if ui.detail_click_guarded() || ui.drawer_click_origin().is_some() {
        return Vec::new();
    }
    let table = ui.active_table();
    crate::keys::start_exec(ui, table, pod)
}

// ------------------------------------------------------------------ dialogs and keys

/// The dialog of a protected action on screen.
#[derive(Debug, Clone, PartialEq)]
pub enum ProtectedModal {
    /// The container chooser of an exec.
    Chooser(ContainerChooser),
    /// The dialog of a scale.
    Scale(ScaleDialog),
    /// The confirmation popup of the host.
    Confirm(Box<ConfirmationRequest>),
    /// The one of a debug container, in one of its forms ([`crate::debug_shell`]).
    Debug(DebugStage),
    /// The dialog of the replicas of a group.
    GroupScale(GroupScale),
    /// The popup of a group action, at its step, with a box to tick (`option`) or not.
    Group {
        /// The step.
        step: GroupStep,
        /// It has a box to tick.
        option: bool,
    },
    /// "Créer depuis un YAML…": its editor, or its popup.
    Create(CreateStage),
    /// The form of an exception or of a new rule.
    Policy(Box<PolicyDialog>),
}

/// The protected dialog to show: the confirmation popup comes over the scale dialog
/// and the chooser, and the open context picker over all of them.
pub fn modal(ui: &UiState, data: &ProtectedData) -> Option<ProtectedModal> {
    if ui.picker.open {
        return None;
    }
    if let Some(step) = crate::create::step(&ui.protected, data) {
        return Some(ProtectedModal::Create(CreateStage::Popup(step)));
    }
    if let Some(step) = crate::group::step(&ui.protected, data) {
        let option = crate::operate::option(data).is_some();
        return Some(ProtectedModal::Group { step, option });
    }
    if let Some(request) = &data.confirmation {
        let debug = crate::debug_shell::stage(request, &ui.protected.popup);
        return Some(debug.map_or_else(
            || ProtectedModal::Confirm(request.clone()),
            ProtectedModal::Debug,
        ));
    }
    if let Some(stage) = crate::create::editor_stage(&ui.protected) {
        return Some(ProtectedModal::Create(stage));
    }
    if let Some(form) = &ui.protected.policy {
        return Some(ProtectedModal::Policy(form.clone()));
    }
    if let Some(dialog) = &ui.protected.scale {
        return Some(ProtectedModal::Scale(dialog.clone()));
    }
    if let Some(dialog) = &ui.protected.group.scale {
        return Some(ProtectedModal::GroupScale(dialog.clone()));
    }
    ui.protected.chooser.clone().map(ProtectedModal::Chooser)
}

/// What a key does while a protected dialog is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedKey {
    /// Escape, "Annuler", or Enter while "Annuler" has the focus: close without running
    /// anything. Escape in the popup of a group: [`leave_group`].
    Cancel,
    /// Enter while "Annuler", "Arrêter" or "Fermer" of the popup of a group has the
    /// focus: press it ([`leave_group`]).
    Leave,
    /// Enter while the action button of the popup has the focus: press it
    /// ([`press_action`]: nothing while its guard runs or once it was sent).
    Press,
    /// Enter while "Dans mon terminal" has the focus: press it ([`press_terminal`]).
    PressTerminal,
    /// Enter while "En ajouter un autre" has the focus: press it
    /// ([`crate::debug_shell::add_another`]).
    PressAnother,
    /// Tab or Shift+Tab in the popup: the focus goes to this button (it stays in the
    /// popup).
    Focus(ConfirmButton),
    /// Enter in the chooser: ask for the exec into the selected container.
    Choose,
    /// `d` in the chooser: ask for a debug container beside the selected one
    /// ([`debug_request`]).
    ChooseDebug,
    /// Enter in the scale dialog: ask for the popup of the scale ([`submit_scale`]).
    Submit,
    /// j/k or the arrows in the chooser.
    Move(isize),
    /// The key is the dialog's (prevent the window shortcut and the default action).
    Hold,
    /// The key keeps its default action (Space on a focused button, Tab in the chooser,
    /// every key but Enter and Escape in the scale dialog: its field types them).
    Pass,
}

/// The key `input` while `modal` is open; `focus` is the button of the popup that has
/// the focus ([`ConfirmPopup::focus`]).
///
/// In the popup, Enter activates only the focused button and nothing when the focus
/// left both; Tab and Shift+Tab go from one button to the other, and to the box to tick
/// when there is one; Space keeps its default action (a click on the focused button, a tick
/// of the box); every other key is held. A key held
/// down never acts: its auto-repeats are held (Escape still cancels), so an Enter kept
/// down on the action button through the click guard confirms nothing.
pub fn modal_key(
    modal: &ProtectedModal,
    focus: Option<ConfirmButton>,
    input: &KeyInput,
) -> ProtectedKey {
    let key = &input.key;
    match (modal, key) {
        (ProtectedModal::Group { .. } | ProtectedModal::Create(_), KeyName::Escape)
            if input.repeat =>
        {
            ProtectedKey::Hold
        }
        (_, KeyName::Escape) => ProtectedKey::Cancel,
        (ProtectedModal::Create(CreateStage::Popup(step)), _) => {
            group_key(*step, false, focus, input)
        }
        // The field types every key, and Tab goes round what is not inert.
        (ProtectedModal::Create(_), _) => ProtectedKey::Pass,
        // The models of a new rule are a list; the rest of both forms is the webview's.
        (ProtectedModal::Policy(form), _) => policy_key(form, input),
        (ProtectedModal::Group { step, option }, _) => group_key(*step, *option, focus, input),
        // The list of what a new mode would refuse: its arrows scroll it.
        (ProtectedModal::Confirm(request), _)
            if focus == Some(ConfirmButton::Names) && lists(&request.action) && scrolls(input) =>
        {
            ProtectedKey::Pass
        }
        (ProtectedModal::Confirm(_), _) if input.repeat => ProtectedKey::Hold,
        (ProtectedModal::Confirm(_), KeyName::Enter) => match focus {
            Some(ConfirmButton::Cancel) => ProtectedKey::Cancel,
            Some(ConfirmButton::Action) => ProtectedKey::Press,
            Some(ConfirmButton::Terminal) => ProtectedKey::PressTerminal,
            Some(
                ConfirmButton::Names
                | ConfirmButton::Option
                | ConfirmButton::Image
                | ConfirmButton::Another,
            )
            | None => ProtectedKey::Hold,
        },
        (ProtectedModal::Confirm(request), KeyName::Tab) => {
            use ConfirmButton::{Action, Cancel, Names, Option, Terminal};
            let stops: &[ConfirmButton] = if lists(&request.action) {
                &[Names, Cancel, Action]
            } else if request.action.option().is_some() {
                &[Option, Cancel, Action]
            } else if offers_terminal(request) {
                &[Cancel, Terminal, Action]
            } else {
                &[Cancel, Action]
            };
            let lost = if input.shift { Action } else { Cancel };
            ProtectedKey::Focus(next_stop(stops, focus, input.shift).unwrap_or(lost))
        }
        (ProtectedModal::Confirm(_), KeyName::Char(text)) if text == " " => ProtectedKey::Pass,
        (ProtectedModal::Confirm(_), _) => ProtectedKey::Hold,
        (ProtectedModal::Debug(stage), _) => crate::debug_shell::key(*stage, focus, input),
        (ProtectedModal::Chooser(_), KeyName::Char(text)) if text == "d" => {
            ProtectedKey::ChooseDebug
        }
        (ProtectedModal::Chooser(_), KeyName::Enter) => ProtectedKey::Choose,
        (ProtectedModal::Chooser(_), KeyName::ArrowDown) => ProtectedKey::Move(1),
        (ProtectedModal::Chooser(_), KeyName::ArrowUp) => ProtectedKey::Move(-1),
        (ProtectedModal::Chooser(_), KeyName::Char(text)) if text == "j" => ProtectedKey::Move(1),
        (ProtectedModal::Chooser(_), KeyName::Char(text)) if text == "k" => ProtectedKey::Move(-1),
        (ProtectedModal::Chooser(_), KeyName::Tab) => ProtectedKey::Pass,
        (ProtectedModal::Chooser(_), _) => ProtectedKey::Hold,
        // A held Enter never sends twice: the dialog closes at the first.
        (ProtectedModal::Scale(_) | ProtectedModal::GroupScale(_), KeyName::Enter)
            if input.repeat =>
        {
            ProtectedKey::Hold
        }
        (ProtectedModal::Scale(_) | ProtectedModal::GroupScale(_), KeyName::Enter) => {
            ProtectedKey::Submit
        }
        (ProtectedModal::Scale(_) | ProtectedModal::GroupScale(_), _) => ProtectedKey::Pass,
    }
}

/// Whether the popup of `action` lists what breaks the rule now: a rule that will refuse.
fn lists(action: &ProtectedAction) -> bool {
    use kd_api::compliance::{PolicyMode, PolicyOrder};
    let ProtectedAction::OrderPolicy { order, .. } = action else {
        return false;
    };
    let mode = PolicyMode::Block;
    *order == PolicyOrder::SetMode { mode }
}

/// Whether `input` scrolls a box of the popup that has the focus.
fn scrolls(input: &KeyInput) -> bool {
    matches!(
        input.key,
        KeyName::ArrowUp
            | KeyName::ArrowDown
            | KeyName::PageUp
            | KeyName::PageDown
            | KeyName::Home
            | KeyName::End
    )
}

/// The key `input`, but Escape, in the form of an exception or of a new rule.
fn policy_key(form: &PolicyDialog, input: &KeyInput) -> ProtectedKey {
    match (form, &input.key) {
        (PolicyDialog::New(_), KeyName::ArrowDown) => ProtectedKey::Move(1),
        (PolicyDialog::New(_), KeyName::ArrowUp) => ProtectedKey::Move(-1),
        (PolicyDialog::New(_), KeyName::Char(text)) if text == "j" => ProtectedKey::Move(1),
        (PolicyDialog::New(_), KeyName::Char(text)) if text == "k" => ProtectedKey::Move(-1),
        _ => ProtectedKey::Pass,
    }
}

/// The stop after `focus` in `stops` (before it with `back`), round and round. None when
/// the focus is on none of them.
pub(crate) fn next_stop(
    stops: &[ConfirmButton],
    focus: Option<ConfirmButton>,
    back: bool,
) -> Option<ConfirmButton> {
    let at = stops.iter().position(|stop| Some(*stop) == focus)?;
    let step = if back { stops.len() - 1 } else { 1 };
    stops.get((at + step) % stops.len()).copied()
}

/// The key `input`, but Escape, in the popup of a group at `step`: the keys of the popup
/// of one object (with its box to tick when it has an `option`), with one more stop for
/// Tab, the box of the names, which its arrows scroll. The result has buttons of its own ("Copier la commande"): Tab and Enter are
/// the webview's there, but on "Fermer".
fn group_key(
    step: GroupStep,
    option: bool,
    focus: Option<ConfirmButton>,
    input: &KeyInput,
) -> ProtectedKey {
    if scrolls(input) && (focus == Some(ConfirmButton::Names) || step == GroupStep::Result) {
        return ProtectedKey::Pass;
    }
    if input.repeat {
        return ProtectedKey::Hold;
    }
    let stops: &[ConfirmButton] = match step {
        GroupStep::Asking if option => &[
            ConfirmButton::Names,
            ConfirmButton::Option,
            ConfirmButton::Cancel,
            ConfirmButton::Action,
        ],
        GroupStep::Asking => &[
            ConfirmButton::Names,
            ConfirmButton::Cancel,
            ConfirmButton::Action,
        ],
        _ => &[ConfirmButton::Names, ConfirmButton::Cancel],
    };
    match (&input.key, focus) {
        (KeyName::Enter, Some(ConfirmButton::Cancel)) => ProtectedKey::Leave,
        (KeyName::Enter, Some(ConfirmButton::Action)) => ProtectedKey::Press,
        (KeyName::Enter | KeyName::Tab, _) if step == GroupStep::Result => ProtectedKey::Pass,
        // Lost: "Annuler" first, as in the popup of one object.
        (KeyName::Tab, _) => ProtectedKey::Focus(
            next_stop(stops, focus, input.shift).unwrap_or(ConfirmButton::Cancel),
        ),
        (KeyName::Char(text), _) if text == " " => ProtectedKey::Pass,
        // The names and the commands of a result can be copied.
        (KeyName::Char(text), _) if step == GroupStep::Result && input.command && text == "c" => {
            ProtectedKey::Pass
        }
        _ => ProtectedKey::Hold,
    }
}

/// Moves the keyboard row of the chooser, staying at both ends.
pub fn move_chooser(ui: &mut ProtectedUi, step: isize) {
    if ui.policy.is_some() {
        crate::compliance::order::move_model(ui, step);
        return;
    }
    if let Some(chooser) = ui.chooser.as_mut() {
        let last = chooser.containers.len().saturating_sub(1);
        chooser.cursor = chooser.cursor.saturating_add_signed(step).min(last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Screen;
    use kd_api::TableId;

    #[test]
    fn no_action_is_offered_while_no_watch_reaches_the_cluster() {
        let offered = |unreachable: bool, kind: ActionKind| {
            let mut fixture = crate::fixture::screen_two();
            fixture.status.connection.state = ConnectionState::Connected;
            fixture.status.connection.unreachable = unreachable;
            let frame = crate::source::Source::fixture(fixture).frame();
            block_reason(&frame, kind).map(|(code, _)| code)
        };
        assert_eq!(offered(false, ActionKind::Edit), None);
        assert_eq!(
            offered(true, ActionKind::Edit),
            Some(Code::ProtectedOffline)
        );
        assert_eq!(offered(true, ActionKind::Exec), None, "kubectl says it");
    }

    #[test]
    fn a_stale_request_closes_the_popup_with_a_toast() {
        let mut data = ProtectedData::default();
        data.apply(Event::ConfirmationRequired {
            request: Box::new(fixture::exec_confirmation(3)),
        });
        data.apply(Event::ConfirmationRejected {
            request: 3,
            code: Code::ProtectedRequestStale,
            params: Params::new(),
        });
        assert!(data.confirmation.is_none());
        assert!(matches!(
            data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Reason {
                    code: Code::ProtectedRequestStale,
                    ..
                },
                ..
            })
        ));
        data.tick(1_000);
        data.tick(1_000 + TOAST_MILLIS - 1);
        assert!(data.notice.is_some());
        data.tick(1_000 + TOAST_MILLIS);
        assert!(data.notice.is_none());
    }

    /// The banner of a write that failed has its command: a copy does not close it.
    #[test]
    fn a_copy_leaves_the_banner_of_a_write_that_failed() {
        let banner = ProtectedNotice::Banner(exec_banner(Code::DeleteForbidden, Params::new()));
        let mut data = ProtectedData {
            notice: Some(banner.clone()),
            ..ProtectedData::default()
        };
        data.names_copied(2);
        assert_eq!(data.notice, Some(banner.clone()));
        assert_eq!(data.shown_toast(), Some(&Toast::NamesCopied { count: 2 }));
        data.tick(1_000);
        assert!(data.shown_toast().is_some());
        data.tick(1_000 + TOAST_MILLIS);
        assert_eq!(data.shown_toast(), None);
        assert_eq!(data.notice, Some(banner));
        // One toast at a time.
        data.names_copied(2);
        data.toast(Toast::CopyFailed);
        assert_eq!(data.shown_toast(), Some(&Toast::CopyFailed));
    }

    #[test]
    fn exec_answers_become_a_toast_or_a_banner() {
        let pod = fixture::exec_pod();
        let mut data = ProtectedData::default();
        data.apply(Event::ExecLaunched {
            pod: pod.clone(),
            container: "app".to_string(),
            terminal: "Terminal".to_string(),
        });
        assert!(matches!(
            data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Launched { .. },
                ..
            })
        ));
        data.apply(Event::ExecCopied {
            pod: pod.clone(),
            container: "app".to_string(),
            command: "kubectl exec".to_string(),
            copied: false,
            code: Code::ExecTerminalNotFound,
        });
        let Some(ProtectedNotice::Banner(banner)) = &data.notice else {
            panic!("a banner: {:?}", data.notice);
        };
        assert!(banner.manual);
        assert_eq!(banner.command.as_deref(), Some("kubectl exec"));
    }

    /// The network, the session and the search for kubectl come back: the button does too.
    #[test]
    fn a_refusal_about_the_moment_is_said_and_stays_on_no_button() {
        let pod = fixture::exec_pod();
        let node = ObjectKey::cluster(Kind::Resource(ResourceId::of("", "nodes")), "worker-1");
        let actions = [
            ProtectedAction::Delete {
                object: pod.clone(),
            },
            ProtectedAction::Exec {
                pod: pod.clone(),
                container: "app".to_string(),
                shell: ExecShellChoice::Settings,
                language: "fr".to_string(),
            },
            ProtectedAction::Drain {
                object: node.clone(),
                language: "fr".to_string(),
            },
        ];
        let frame = crate::source::Source::fixture(crate::fixture::screen_two()).frame();
        let said = |action: &ProtectedAction, code: Code| {
            let mut data = ProtectedData::default();
            data.apply(Event::ActionUnavailable {
                action: action.clone(),
                code,
                params: Params::new(),
            });
            let dimmed = match action {
                ProtectedAction::Exec { .. } => exec_block(&frame, &data, &pod),
                ProtectedAction::Drain { .. } => drain_block(&frame, &data, &node),
                _ => delete_block(&frame, &data, &pod),
            };
            (data.notice.is_some(), dimmed.map(|(code, _)| code))
        };
        for action in &actions {
            for code in [
                Code::ProtectedOffline,
                Code::ProtectedRequestStale,
                Code::ProtectedIdentityUnconfirmed,
                Code::ExecKubectlNotFound,
            ] {
                assert_eq!(said(action, code), (true, None), "{action:?}: {code}");
            }
            // The object itself: it stays.
            let code = Code::ProtectedInvalidTarget;
            assert_eq!(said(action, code), (true, Some(code)), "{action:?}");
        }
    }

    #[test]
    fn navigation_drops_a_refusal_about_another_object() {
        let pod = fixture::exec_pod();
        let mut ui = crate::fixture::detail_ui(pod.clone(), kd_api::detail::DetailTab::Overview);
        let mut data = ProtectedData {
            unavailable: Some(Unavailable {
                action: ProtectedAction::Delete {
                    object: pod.clone(),
                },
                code: Code::ProtectedInvalidTarget,
                params: Params::new(),
            }),
            ..ProtectedData::default()
        };
        forget_on_navigation(&ui, &mut data);
        assert!(data.unavailable.is_some(), "its object is open");
        ui.detail = None;
        forget_on_navigation(&ui, &mut data);
        assert!(data.unavailable.is_none());
    }

    #[test]
    fn the_chooser_starts_on_the_container_of_the_files() {
        let mut detail = crate::fixture::pod_detail();
        let chooser = chooser_for(&detail).expect("a Pod has containers");
        assert_eq!(chooser.containers, ["migrate", "envoy", "app"]);
        // `app` waits: `envoy` is the one that runs.
        assert_eq!(chooser.selected(), Some("envoy"));
        let DetailSummary::Pod(pod) = &mut detail.summary else {
            panic!("not a Pod");
        };
        for container in &mut pod.containers {
            container.state = kd_api::detail::ContainerStateView::Running;
        }
        let of = |detail: &DetailView| {
            let chooser = chooser_for(detail).expect("a Pod has containers");
            chooser.selected().map(str::to_string)
        };
        assert_eq!(of(&detail).as_deref(), Some("app"), "the first regular one");
        let named = kd_api::detail::DEFAULT_CONTAINER.to_string();
        (detail.metadata.annotations).push((named, "envoy".to_string()));
        assert_eq!(of(&detail).as_deref(), Some("envoy"), "the one it names");
        let mut ui = ProtectedUi {
            chooser: Some(chooser),
            ..ProtectedUi::default()
        };
        move_chooser(&mut ui, 5);
        assert_eq!(ui.chooser.as_ref().map(|chooser| chooser.cursor), Some(2));
        move_chooser(&mut ui, -5);
        assert_eq!(ui.chooser.as_ref().map(|chooser| chooser.cursor), Some(0));
    }

    #[test]
    fn the_replicas_typed_are_a_number_from_zero_to_the_maximum() {
        assert_eq!(parse_replicas("0"), Some(0));
        assert_eq!(parse_replicas(" 5 "), Some(5));
        assert_eq!(parse_replicas("1000"), Some(MAX_REPLICAS));
        for refused in [
            "",
            " ",
            "1001",
            "-1",
            "+3",
            "3.0",
            "2e3",
            "trois",
            "99999999999",
        ] {
            assert_eq!(parse_replicas(refused), None, "{refused:?}");
        }
    }

    #[test]
    fn the_scale_dialog_starts_from_the_replicas_held_until_the_user_types() {
        let deployment = fixture::deployment();
        // The replicas of the detail first, then the row of the list shown.
        let fields = |desired: &str| {
            vec![kd_api::resources::SummaryField {
                label: DESIRED_FIELD.to_string(),
                value: desired.to_string(),
            }]
        };
        let detail = crate::fixture::resource_detail(deployment.clone(), fields("4"), None);
        let frame = crate::source::Source::fixture(crate::fixture::screen_two()).frame();
        assert_eq!(held_replicas(&frame, Some(&detail), &deployment), Some(4));
        let other = crate::fixture::resource_detail(
            ObjectKey::namespaced(deployment.kind, "payments", "web"),
            fields("9"),
            None,
        );
        assert_eq!(held_replicas(&frame, Some(&other), &deployment), None);
        let mut held = crate::fixture::screen_two();
        let mut view = kd_api::resources::KindView::closed();
        view.columns = vec![kd_api::resources::ColumnDef {
            name: "Ready".to_string(),
            column_type: kd_api::resources::ColumnType::String,
            format: String::new(),
            priority: 0,
        }];
        view.table
            .rows
            .push_back_mut(kd_api::resources::GenericRow {
                key: deployment.clone(),
                uid: None,
                resource_version: None,
                cells: vec![kd_api::resources::CellValue::Text("2/3".to_string())],
                primary_cells: 1,
                created_at: None,
                deleting_at: None,
                severity: kd_api::rows::Severity::Healthy,
                marks: Default::default(),
                labels: Vec::new(),
                owners: Vec::new(),
                volume: None,
                meters: Default::default(),
                deleted: false,
            });
        held.kind_view = std::sync::Arc::new(view);
        let frame = crate::source::Source::fixture(held).frame();
        assert_eq!(held_replicas(&frame, None, &deployment), Some(3));

        let mut ui = UiState::default();
        assert!(
            open_scale(&mut ui, &deployment).is_empty(),
            "nothing is sent"
        );
        prefill_scale(&mut ui.protected, None);
        assert_eq!(
            ui.protected.scale.as_ref().map(|d| d.value.as_str()),
            Some("")
        );
        prefill_scale(&mut ui.protected, Some(3));
        let dialog = ui.protected.scale.clone().expect("the dialog");
        assert_eq!((dialog.value.as_str(), dialog.current), ("3", Some(3)));
        // Once the user typed, a new count only changes "Actuellement".
        type_scale(&mut ui.protected, "5".to_string());
        prefill_scale(&mut ui.protected, Some(4));
        let dialog = ui.protected.scale.clone().expect("the dialog");
        assert_eq!((dialog.value.as_str(), dialog.current), ("5", Some(4)));
    }

    #[test]
    fn enter_asks_the_host_for_the_popup_only_with_a_valid_count() {
        let deployment = fixture::deployment();
        let mut ui = UiState::default();
        let _ = open_scale(&mut ui, &deployment);
        let dialog = ui.protected.scale.clone().expect("the dialog");
        let modal = ProtectedModal::Scale(dialog);
        let key = |input: KeyInput| modal_key(&modal, None, &input);
        assert_eq!(key(KeyInput::plain(KeyName::Enter)), ProtectedKey::Submit);
        assert_eq!(key(KeyInput::plain(KeyName::Escape)), ProtectedKey::Cancel);
        assert_eq!(
            key(KeyInput {
                repeat: true,
                ..KeyInput::plain(KeyName::Enter)
            }),
            ProtectedKey::Hold
        );
        // The field types every other key, the shortcuts of the window are off.
        assert_eq!(key(KeyInput::char("5")), ProtectedKey::Pass);
        assert_eq!(key(KeyInput::plain(KeyName::Backspace)), ProtectedKey::Pass);

        for refused in ["", "1001", "abc"] {
            type_scale(&mut ui.protected, refused.to_string());
            assert_eq!(submit_scale(&mut ui.protected), None, "{refused:?}");
            assert!(ui.protected.scale.is_some(), "the dialog stays");
        }
        type_scale(&mut ui.protected, "0".to_string());
        assert_eq!(
            submit_scale(&mut ui.protected),
            Some(Command::RequestProtectedAction {
                action: ProtectedAction::Scale {
                    object: deployment,
                    replicas: 0,
                },
            })
        );
        assert!(ui.protected.scale.is_none(), "the dialog closes");
    }

    #[test]
    fn the_answers_of_a_scale_or_a_restart_become_a_toast_or_a_banner() {
        let deployment = fixture::deployment();
        let scale = ProtectedAction::Scale {
            object: deployment.clone(),
            replicas: 5,
        };
        let mut data = ProtectedData::default();
        data.apply(Event::ConfirmationRequired {
            request: Box::new(fixture::scale_confirmation(7, Some(3), 5, Vec::new())),
        });
        data.apply(Event::WriteApplied {
            action: scale.clone(),
            kind_name: "Deployment".to_string(),
            job: None,
        });
        assert!(data.confirmation.is_none(), "the popup closes");
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Scaled { replicas: 5, .. },
                ..
            })
        ));
        data.apply(Event::WriteApplied {
            action: ProtectedAction::Restart {
                object: deployment.clone(),
            },
            kind_name: "Deployment".to_string(),
            job: None,
        });
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Restarted { .. },
                ..
            })
        ));
        // A refused scale: the banner, with the causes of the server.
        let cause = EditCause {
            field: Some("spec.replicas".to_string()),
            reason: Some("FieldValueInvalid".to_string()),
            message: Some("must be greater than or equal to 0".to_string()),
        };
        data.apply(Event::WriteFailed {
            action: scale.clone(),
            kind_name: "Deployment".to_string(),
            code: Code::ScaleInvalid,
            params: Params::new(),
            causes: vec![cause.clone()],
        });
        let Some(ProtectedNotice::Banner(banner)) = &data.notice else {
            panic!("a banner: {:?}", data.notice);
        };
        assert_eq!(banner.code, Code::ScaleInvalid);
        assert_eq!(banner.causes, vec![cause]);
        // Gone: a toast.
        data.apply(Event::WriteFailed {
            action: scale,
            kind_name: "Deployment".to_string(),
            code: Code::ScaleNotFound,
            params: Params::new(),
            causes: Vec::new(),
        });
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Reason {
                    code: Code::ScaleNotFound,
                    ..
                },
                ..
            })
        ));
        // An unknown uid disables nothing: the detail brings it.
        data.apply(Event::ActionUnavailable {
            action: ProtectedAction::Restart { object: deployment },
            code: Code::ProtectedUidUnknown,
            params: Params::new(),
        });
        assert_eq!(data.unavailable, None);
    }

    /// A trigger answered: the toast names the Job, and the drawer of its CronJob, if
    /// still open, opens the Job (once); another drawer stays.
    #[test]
    fn a_created_job_opens_from_the_drawer_of_its_cron_job() {
        use crate::protected::fixture::{TRIGGERED_JOB, cron_job};
        let applied = || Event::WriteApplied {
            action: ProtectedAction::Trigger { object: cron_job() },
            kind_name: "CronJob".to_string(),
            job: Some(TRIGGERED_JOB.to_string()),
        };
        let job = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("batch", "jobs")),
            "payments",
            TRIGGERED_JOB,
        );
        let mut data = ProtectedData::default();
        data.apply(applied());
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Triggered { job, .. },
                ..
            }) if job == TRIGGERED_JOB
        ));
        let kinds = crate::fixture::access::kinds();
        let list_of = |plural: &str| Screen::Kind(ResourceId::of("batch", plural));
        let mut ui = crate::fixture::detail_ui(cron_job(), DetailTab::Overview);
        ui.screen = list_of("cronjobs");
        let mut beside = ui.clone();
        let effects = open_triggered_job(&mut ui, &mut data, &kinds);
        assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&job));
        // Over the list of the Jobs, whose watch says when it changes (V4).
        assert_eq!(ui.screen, list_of("jobs"));
        let sent: Vec<&Command> = (effects.iter())
            .filter_map(|effect| match effect {
                Effect::Send { command, .. } => Some(command),
                _ => None,
            })
            .collect();
        let kind = ResourceId::of("batch", "jobs");
        assert_eq!(
            sent,
            [
                &Command::CloseDetail,
                &Command::OpenKind { kind },
                &Command::OpenDetail { key: job.clone() }
            ]
        );
        let pending = ui.show_pending.as_ref().map(|pending| &pending.key);
        assert_eq!(pending, Some(&job), "its row is selected");
        assert_eq!(ui.focus, Region::Detail);
        assert!(data.triggered.is_none(), "taken once");
        assert!(open_triggered_job(&mut ui, &mut data, &kinds).is_empty());
        // ⌘[ goes back to its CronJob, Escape to the list.
        let mut back = ui.clone();
        crate::keys::go_back(&mut back);
        assert_eq!(back.screen, list_of("cronjobs"));
        assert_eq!(
            back.detail.as_ref().map(|detail| &detail.key),
            Some(&cron_job())
        );
        crate::keys::close_detail(&mut ui);
        assert_eq!((ui.screen, ui.detail), (list_of("jobs"), None));
        // The question of the assistant keeps the keyboard.
        beside.assistant.focused = true;
        data.apply(applied());
        let effects = open_triggered_job(&mut beside, &mut data, &kinds);
        assert!(beside.detail.is_some_and(|detail| detail.key == job));
        assert!(
            !(effects.iter()).any(|effect| matches!(effect, Effect::Focus(_))),
            "{effects:?}"
        );
        // The drawer shows another object: nothing moves.
        let mut data = ProtectedData::default();
        data.apply(applied());
        let other = crate::protected::fixture::node();
        let mut ui = crate::fixture::detail_ui(other.clone(), DetailTab::Overview);
        assert!(open_triggered_job(&mut ui, &mut data, &kinds).is_empty());
        assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&other));
        // The YAML of the CronJob is being edited: the editor and its draft stay (only
        // the toast names the Job; the question "Abandonner les modifications ?" is
        // never skipped).
        let mut data = ProtectedData::default();
        data.apply(applied());
        let mut ui = crate::fixture::detail_ui(cron_job(), DetailTab::Overview);
        let _ = crate::edit::start(&mut ui, TableId::Resources, cron_job());
        assert!(crate::edit::editor(&ui).is_some());
        assert!(open_triggered_job(&mut ui, &mut data, &kinds).is_empty());
        assert_eq!(
            ui.detail.as_ref().map(|detail| &detail.key),
            Some(&cron_job())
        );
        assert!(crate::edit::editor(&ui).is_some(), "the editor stays");
        assert!(matches!(
            &data.notice,
            Some(ProtectedNotice::Toast {
                toast: Toast::Triggered { .. },
                ..
            })
        ));
    }
}
