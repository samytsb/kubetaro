//! Commands from the UI to the core, and events from the core to the UI.
//!
//! Every message travels in an [`Envelope`] that carries its [`Generation`]. A receiver
//! ignores a message whose `context_gen` is not the current one, and a view event whose
//! `view_gen` is older than the last one it applied: a stale message is never applied.

use serde::{Deserialize, Serialize};

use crate::access::{AccessQuery, AccessReport};
use crate::assistant::{
    AssistantTurn, Proposal, TestResult, ToolCallId, ToolRead, ToolState, TurnEnd,
};
use crate::chain::ChainDocument;
use crate::changes::{ChangeList, ChangeQuery};
use crate::charts::{EsoHistory, EsoKpis, EsoSegments};
use crate::codes::{Code, Params};
use crate::compare::{CompareReport, CompareRequest};
use crate::compliance::ComplianceReport;
use crate::connection::{ConnectionCommand, ConnectionEvent};
use crate::create::{CreateConfirmation, CreateProblem, CreateProgress, CreateReport};
use crate::deletion::DeletionState;
use crate::detail::{DetailView, LogLine, LogPods, LogState, LogTarget, YamlText};
use crate::edit::{EditCause, EditDraft};
use crate::group::{GroupAction, GroupConfirmation, GroupProgress, GroupReport};
use crate::helm::ReleaseContent;
use crate::incident::{IncidentFacts, IncidentRequest};
use crate::issues::IssueList;
use crate::key::{Kind, ObjectKey};
use crate::overview::{OverviewRange, OverviewSeries, OverviewSummary};
use crate::port_forward::{ForwardRequest, SavedTarget};
use crate::protected::{ConfirmationRequest, ProtectedAction};
use crate::reach::ReachState;
use crate::resources::ResourceId;
use crate::rollout::RolloutState;
use crate::scaling::ScalingState;
use crate::scans::{ScansReport, WorkloadScans};
use crate::search::ShownWords;
use crate::secret_values::{HideReason, SecretValue};
use crate::sizing::SizingReport;
use crate::talk::{TalkQuery, TalkReport};
use crate::upgrade::{Minor, UpgradeReport};
use crate::usage_history::{HistoryState, PrometheusSearch, PrometheusTarget};
use crate::view::{CheckChange, ListView, NamespaceFilter, SortSpec, TableId};
use crate::volume_usage::{ClaimVolume, VolumesState};

/// The generations a message refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Generation {
    /// Increases each time the active context changes (or its state is rebuilt).
    pub context_gen: u64,
    /// For a command: the `view_gen` of the view the UI was showing when it sent it.
    /// For an event: the `view_gen` of the view it refers to (0 when it refers to none).
    pub view_gen: u64,
}

/// A message and the generation it refers to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope<T> {
    /// Generations of the message.
    pub generation: Generation,
    /// The message itself.
    pub body: T,
}

/// A command sent by the UI.
pub type CommandMessage = Envelope<Command>;

/// An event sent by the core.
pub type EventMessage = Envelope<Event>;

/// Commands from the UI. Filter, sort, freeze and reorder are computed by the core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// Sets the filter of a table: the search of every list ([`crate::search`]: terms
    /// ANDed over the name, the namespace, the status, the cells and the labels,
    /// `key=value` for a label, case ignored). A filter change reorders the table.
    SetFilter {
        /// The table.
        table: TableId,
        /// The filter text; empty clears the filter.
        text: String,
        /// The translated words the list shows in place of a name it reads, in the
        /// language of the UI (the states of the External Secrets list): a term also
        /// matches the word shown. Empty for the other lists.
        #[serde(default, skip_serializing_if = "ShownWords::is_empty")]
        words: ShownWords,
    },
    /// Limits a table to some namespaces, or shows every namespace again (an empty
    /// filter). It applies with the filter text and reorders the table like a filter
    /// change. The UI picks one set of namespaces for every list: it sends it to the
    /// Pods and External Secrets tables, and to the generic tables with
    /// [`Command::SetKindNamespace`].
    SetNamespace {
        /// The table.
        table: TableId,
        /// The namespaces, empty for every namespace.
        namespace: NamespaceFilter,
    },
    /// Limits a table to one of its saved views ([`crate::view::ListView`]), or shows
    /// every row again with `All`. It applies with the namespace and the filter text and
    /// reorders the table like a filter change; the core counts the rows of every view
    /// at each publish ([`crate::TableSnapshot::view_counts`]).
    SetView {
        /// The table.
        table: TableId,
        /// The view.
        view: ListView,
    },
    /// Sorts a table by a column.
    SetSort {
        /// The table.
        table: TableId,
        /// Column and direction.
        sort: SortSpec,
    },
    /// Selects a row, or clears the selection. A selection freezes the order.
    Select {
        /// The table.
        table: TableId,
        /// The selected object, `None` to clear.
        key: Option<ObjectKey>,
    },
    /// Tells the core whether the table is scrolled away from its top. A scrolled table
    /// freezes the order.
    ScrollStateChanged {
        /// The table.
        table: TableId,
        /// `true` when scrolled away from the top.
        scrolled: bool,
    },
    /// Applies the pending updates of a frozen table ("R to reorder").
    Reorder {
        /// The table.
        table: TableId,
    },
    /// Changes the rows checked in a table for a group action. A checked row freezes the
    /// order. The next view carries `serial` back ([`crate::view::TableChecks::serial`])
    /// even when nothing changed, so that the UI knows the command was applied.
    CheckRows {
        /// The table.
        table: TableId,
        /// The number of the change, strictly increasing for the life of the window.
        serial: u64,
        /// The change.
        change: CheckChange,
    },
    /// Asks for the "Why?" chain of an object; the core answers with
    /// [`Event::ChainUpdated`] and keeps it up to date while it stays requested.
    RequestChain {
        /// The starting object (Pod or ExternalSecret).
        start: ObjectKey,
    },
    /// Opens the detail of an object: the core answers with
    /// [`Event::DetailUpdated`] from its own state and keeps it up to date until
    /// [`Command::CloseDetail`] or another `OpenDetail`. Opening another object stops
    /// the YAML request and the log session of the previous one.
    OpenDetail {
        /// The object.
        key: ObjectKey,
    },
    /// Closes the detail ("Échap"): stops its updates, its YAML request and its log
    /// session; a YAML text not yet delivered is dropped.
    CloseDetail,
    /// Asks for the read-only YAML of an object: the host answers
    /// [`Event::YamlReady`] or [`Event::YamlFailed`]. A Secret is read in full (its
    /// values, base64), or as metadata after a 403.
    RequestYaml {
        /// The object.
        key: ObjectKey,
    },
    /// Opens a log session on one container (`l`): the last
    /// [`crate::detail::LOG_TAIL_LINES`] lines, then new ones with `follow`. A session
    /// already open is stopped first. On a workload
    /// ([`crate::detail::reads_pod_logs`]), that container of every Pod the core holds
    /// for it, the Pods that come later included.
    StartLogs {
        /// The Pod, or the workload.
        object: ObjectKey,
        /// The container.
        container: String,
        /// The previous instance of the container (`--previous`).
        previous: bool,
        /// Keep the stream open for new lines.
        follow: bool,
    },
    /// Pauses the log session: the stream is closed, the lines received stay.
    PauseLogs,
    /// Resumes a paused or cut log session from the time of its last line
    /// (`sinceTime`, with `timestamps=true` to drop the lines already received).
    ResumeLogs,
    /// Ends the log session.
    StopLogs,
    /// An answer to the connection of the live host: approve or reject an exec plugin,
    /// cancel a running plugin, retry after a failure. A host with no context refuses
    /// it, as every command.
    Connection {
        /// The answer.
        request: ConnectionCommand,
    },
    /// Asks for a protected action: the host answers
    /// [`Event::ConfirmationRequired`] or [`Event::ActionUnavailable`]. See
    /// [`crate::protected`].
    RequestProtectedAction {
        /// The action.
        action: ProtectedAction,
    },
    /// The action button of the confirmation popup was pressed: the host runs the
    /// action if `request` is still the pending one and nothing changed since the popup
    /// showed it, or answers [`Event::ConfirmationRejected`] or
    /// [`Event::ActionUnavailable`].
    ConfirmProtectedAction {
        /// [`ConfirmationRequest::request`].
        request: u64,
    },
    /// The other button of the popup of an exec, "Open the shell": the shell of the
    /// pending `request` opens in the app, in its panel, instead of the terminal of the
    /// system ([`Command::ConfirmProtectedAction`]). Refused the same way. See
    /// [`crate::pod_shell`].
    OpenShell {
        /// [`ConfirmationRequest::request`].
        request: u64,
    },
    /// The button of the popup of a debug container: adds it, or opens a shell in one that
    /// runs, in the panel of the app. Refused the same way, and when `choice` is not
    /// something the popup offers ([`crate::debug_shell`]).
    OpenDebugShell {
        /// [`ConfirmationRequest::request`].
        request: u64,
        /// What to open.
        choice: crate::debug_shell::DebugChoice,
    },
    /// Turns the option of the popup `request` on or off ([`ProtectedAction::option`]:
    /// the hard refresh, the prune of a sync). Nothing is sent to the cluster: the host
    /// answers a new [`Event::ConfirmationRequired`] with a new number, which replaces the
    /// popup, or [`Event::ConfirmationRejected`] when `request` is no longer the pending
    /// one.
    ChangeProtectedOption {
        /// [`ConfirmationRequest::request`].
        request: u64,
        /// The option wanted.
        on: bool,
    },
    /// Closes the confirmation popup without running the action (also forgets an edit
    /// whose dry run is in flight: its answer opens no popup).
    CancelProtectedAction,
    /// Checks the edited YAML of an object ("Vérifier…" in its YAML tab): the host
    /// parses `draft`, computes the JSON merge patch against the object it read for
    /// the tab, and sends it once as a dry run (`dryRun=All`, nothing changes). It
    /// answers [`Event::ConfirmationRequired`] (the popup of the edit, with its changed
    /// paths), [`Event::EditRejected`] (the draft stays in the editor) or
    /// [`Event::ActionUnavailable`]. Nothing is changed before
    /// [`Command::ConfirmProtectedAction`]. See [`crate::edit`].
    ReviewEdit {
        /// The object (the one whose YAML the host read last).
        object: ObjectKey,
        /// The edited text (never logged: its `Debug` shows its length only).
        draft: EditDraft,
    },
    /// Asks for the popup of a group action on the rows checked in `table` (the set the
    /// host holds, never a list of the UI): the host answers
    /// [`Event::GroupConfirmationRequired`] or [`Event::GroupUnavailable`]. Nothing is
    /// sent before [`Command::ConfirmGroupAction`]. See [`crate::group`].
    RequestGroupAction {
        /// The table.
        table: TableId,
        /// The action.
        action: GroupAction,
    },
    /// The action button of the group popup `request`: the host starts to send the
    /// requests if `request` is still the pending one and the context and the identity
    /// are the ones shown, or answers [`Event::GroupRejected`].
    ConfirmGroupAction {
        /// [`GroupConfirmation::request`].
        request: u64,
    },
    /// "Annuler" of the group popup: nothing is sent. Never stale.
    CancelGroupAction,
    /// "Arrêter" of a running group: what is not sent yet is not sent. Never stale.
    StopGroupAction {
        /// [`GroupConfirmation::request`].
        request: u64,
    },
    /// Checks a text of manifests to create ("Vérifier…"): the host reads it, then sends
    /// each object once as a dry run (nothing changes). It answers
    /// [`Event::CreateConfirmationRequired`] or [`Event::CreateRejected`]. Nothing is
    /// created before [`Command::ConfirmCreate`]. See [`crate::create`].
    ReviewCreate {
        /// The text (never logged: its `Debug` shows its length only).
        draft: EditDraft,
    },
    /// "Créer" of the popup `request`: one `POST` per object, one at a time.
    ConfirmCreate {
        /// [`CreateConfirmation::request`].
        request: u64,
    },
    /// Forgets the check or the popup, and stops a creation before its next object. Never
    /// stale.
    CancelCreate,
    /// Reads every value of the Secret open in the detail ("Afficher les valeurs"): one
    /// `GET`, no confirmation. The host answers [`Event::SecretValuesShown`] or
    /// [`Event::SecretValuesFailed`]. See [`crate::secret_values`].
    ShowSecretValues {
        /// The Secret (the one open in the detail).
        secret: ObjectKey,
    },
    /// Hides the values shown ("Masquer"; one Secret at a time): the host answers
    /// [`Event::SecretValuesHidden`] when values were shown or being read.
    HideSecretValues,
    /// Reads the content of one revision of the Helm release open in the detail (its
    /// chart, values, notes and objects): one `GET` of one Secret, no confirmation. The
    /// host answers [`Event::ReleaseShown`] or [`Event::ReleaseFailed`]. See
    /// [`crate::helm`].
    ReadRelease {
        /// The release (the one open in the detail).
        release: ObjectKey,
        /// The revision (one of its history).
        revision: u32,
    },
    /// Hides the content of the release (one release at a time): the host answers
    /// [`Event::ReleaseHidden`] when a content was shown or being read.
    HideRelease,
    /// Opens the generic table of a kind (see [`crate::resources`]): the
    /// host lists it in `Table` format and watches it while it is open. Another kind
    /// replaces it.
    OpenKind {
        /// The kind.
        kind: ResourceId,
    },
    /// Leaves the generic table: its watch stops a little later
    /// ([`crate::resources::KIND_LINGER_MS`]).
    CloseKind,
    /// Picks the namespaces of the generic tables (empty: "Tous les namespaces"). The
    /// host keeps them for every kind it opens next. A kind is listed in every
    /// namespace and the namespaces limit its rows in memory, like
    /// [`Command::SetNamespace`]; only a kind whose list of every namespace is refused
    /// (403) or too big to watch is listed in each namespace picked alone.
    SetKindNamespace {
        /// The namespaces.
        namespace: NamespaceFilter,
    },
    /// Lists the generic table again ("Rafraîchir" of a snapshot).
    Refresh,
    /// Subscribes to the cluster overview with the history of `range` (or changes the
    /// range): the host answers [`Event::OverviewUpdated`] and
    /// [`Event::OverviewSeriesUpdated`] at its next tick, then keeps both up to date
    /// (see [`crate::overview`]).
    SubscribeOverview {
        /// The history the charts show.
        range: OverviewRange,
    },
    /// Stops the overview events (the history is still sampled). Never stale.
    UnsubscribeOverview,
    /// Subscribes to the issue list (the Issues screen): the host answers
    /// [`Event::IssuesUpdated`] at its next tick, then sends it again when it changed, at
    /// most every [`crate::issues::ISSUES_INTERVAL_MS`] (see [`crate::issues`]). It
    /// sends nothing to the cluster: the list comes from what the host already holds.
    SubscribeIssues,
    /// Stops the issue events (the list is still computed, so that "Resolved today"
    /// holds what cleared meanwhile). Never stale.
    UnsubscribeIssues,
    /// Subscribes to what changed (the page "What changed"), or changes the query of the
    /// subscription: the host answers [`Event::ChangesUpdated`] at its next tick, then
    /// sends it again when it changed, at most every
    /// [`crate::changes::CHANGES_INTERVAL_MS`] (see [`crate::changes`]). It sends nothing
    /// to the cluster: the page reads what the host recorded.
    SubscribeChanges {
        /// What the page shows.
        query: ChangeQuery,
    },
    /// Stops the events of what changed (the host goes on recording). Never stale.
    UnsubscribeChanges,
    /// Asks for a port-forward of `object` (see [`crate::port_forward`]): the host
    /// answers [`Event::PortForwardConfirmation`] or [`Event::PortForwardUnavailable`].
    /// The ports are only what the dialog proposes first. Dropped when stale.
    RequestPortForward {
        /// A Pod, Service, Deployment or StatefulSet.
        object: ObjectKey,
        /// The remote port to propose.
        remote_port: Option<u16>,
        /// The local port to propose.
        local_port: Option<u16>,
    },
    /// "Démarrer" of the port-forward dialog: the host checks the ports again and
    /// starts the forward ([`Event::PortForwardStarted`]) or answers
    /// [`Event::PortForwardRejected`]. Dropped when stale.
    ConfirmPortForward {
        /// [`ForwardRequest::request`].
        request: u64,
        /// The port of the object.
        remote_port: u16,
        /// The port on `127.0.0.1`.
        local_port: u16,
    },
    /// Closes the port-forward dialog without starting anything. Never stale.
    CancelPortForward,
    /// Stops a running forward (its whole process group is killed). Never stale.
    StopPortForward {
        /// [`crate::port_forward::PortForward::id`].
        id: u64,
    },
    /// Removes an ended forward from the list. Never stale.
    RemovePortForward {
        /// [`crate::port_forward::PortForward::id`].
        id: u64,
    },
    /// Pins a forward used before, or takes its pin off
    /// ([`crate::port_forward::SavedForward`]). Never stale.
    PinSavedForward {
        /// The line.
        target: SavedTarget,
        /// Pinned from now on.
        pinned: bool,
    },
    /// Removes a forward from those used before; one that runs goes on. Never stale.
    ForgetSavedForward {
        /// The line.
        target: SavedTarget,
    },
    /// Asks the cluster assistant one question (see [`crate::assistant`]). Dropped only on
    /// a `context_gen` mismatch (never on `view_gen`); a refused question is answered with
    /// [`Event::AssistantTurnEnded`] (`failed`), so the UI never waits forever.
    AssistantAsk {
        /// The number of the question, strictly increasing for the life of the window.
        turn: AssistantTurn,
        /// The question (the UI caps it at [`crate::assistant::MAX_QUESTION_CHARS`]).
        text: String,
        /// The object of the open detail drawer, else `None`.
        focus: Option<ObjectKey>,
        /// The code of the UI locale (`en`, `fr`, `es`, `de`, `pt`): the answer language.
        language: String,
    },
    /// Stops the running question `turn` (nothing happens when it already ended). Never
    /// stale.
    AssistantStop {
        /// The question to stop.
        turn: AssistantTurn,
    },
    /// "New conversation": stops a running question and forgets the conversation. Never
    /// stale.
    AssistantClear,
    /// "Save and test": one tiny request to the assistant server, answered with
    /// [`Event::AssistantTested`]. Never stale.
    AssistantTest,
    /// The charts of the CPU and memory of `key`, the object of the open detail, show the
    /// last `range` ([`crate::usage_history`]): the host reads it from `prometheus`, then again at
    /// a slow pace. Replaces the one before. Never sent without a Service the user picked.
    ShowUsageHistory {
        /// The Pod, the Node or the workload.
        key: ObjectKey,
        /// The period.
        range: OverviewRange,
        /// The Service to ask.
        prometheus: PrometheusTarget,
    },
    /// The charts are gone: nothing more is read.
    HideUsageHistory,
    /// The list of the PersistentVolumeClaims shows, or the detail of one: how full they are is
    /// read from `prometheus`, then again at a slow pace ([`crate::volume_usage`]). Replaces the
    /// one before. Never sent without a Service the user picked.
    ShowVolumes {
        /// The Service to ask.
        prometheus: PrometheusTarget,
        /// The namespaces shown; empty: all of them.
        namespaces: Vec<String>,
        /// The claim of the open detail.
        claim: Option<ObjectKey>,
    },
    /// Neither the list nor the detail of a claim shows: nothing more is read. Never stale.
    HideVolumes,
    /// The Prometheus of the context, for the volumes nearly full of the issue list
    /// ([`crate::issues`]): a light request every 10 minutes, whatever shows. Sent once per
    /// context when the user picked one, then when it changes.
    WatchVolumes {
        /// The Service to ask; `None`: nothing more is asked, and those issues go.
        prometheus: Option<PrometheusTarget>,
    },
    /// Lists the Services that look like a Prometheus, once
    /// ([`Event::PrometheusFound`]).
    FindPrometheus,
    /// Asks who has a right, or what an account can do ([`crate::access`]); answered with
    /// [`Event::AccessUpdated`]. Replaces the question before. The roles and the bindings are
    /// read when there are none, or old ones.
    AskAccess {
        /// The question.
        query: AccessQuery,
    },
    /// Reads the roles and the bindings again, then answers the last question.
    RefreshAccess,
    /// The page of the access rights is closed: a reading that runs stops. Never stale.
    LeaveAccess,
    /// Asks what the network policies let through between two ends, or around one
    /// ([`crate::talk`]); answered with [`Event::TalkUpdated`]. Replaces the question before.
    /// The policies of the namespaces of the ends are read when there are none, or old ones.
    AskTalk {
        /// The question.
        query: TalkQuery,
    },
    /// Reads the policies again, then answers the last question.
    RefreshTalk,
    /// The page is closed: a reading that runs stops. Never stale.
    LeaveTalk,
    /// Compares what the workloads ask for with what they used over 7 days
    /// ([`crate::sizing`]); answered with [`Event::SizingUpdated`]. Replaces the question
    /// before. Never sent without a Service the user picked.
    AskSizing {
        /// The Service to ask.
        prometheus: PrometheusTarget,
        /// The namespaces picked; empty: all of them.
        namespaces: Vec<String>,
    },
    /// Reads the 7 days of the workloads again.
    RefreshSizing,
    /// Reads the namespaces that were not read: too many of them, or a failure.
    ReadMoreSizing,
    /// Reads the workload of the unfolded row, for its YAML; `None`: no row is unfolded.
    UnfoldSizing {
        /// The Deployment, the StatefulSet or the DaemonSet.
        key: Option<ObjectKey>,
    },
    /// The page is closed: a reading that runs stops. Never stale.
    LeaveSizing,
    /// Asks what to settle before an upgrade ([`crate::upgrade`]); answered with
    /// [`Event::UpgradeUpdated`]. The cluster is read when nothing is, or something old.
    AskUpgrade {
        /// The version to go to. `None`: the one after the version of the cluster.
        target: Option<Minor>,
    },
    /// Reads the cluster again, then answers the last question.
    RefreshUpgrade,
    /// Reads the manifests of the Helm releases, on a click of the user.
    ReadUpgradeManifests,
    /// The page of the upgrade is closed: what is being read stops. Never stale.
    LeaveUpgrade,
    /// Asks what the scanners and the policy engines wrote ([`crate::scans`]); answered with
    /// [`Event::ScansUpdated`]. The reports are listed when nothing is, or something old.
    AskScans {
        /// The namespaces picked; empty: all of them.
        namespaces: Vec<String>,
    },
    /// Lists the reports again.
    RefreshScans,
    /// Reads the next whole reports of the images, on a click of the user.
    ReadMoreScans,
    /// Reads the whole report of the unfolded image, when it was not read.
    OpenScan {
        /// The image, as the page names it.
        image: String,
    },
    /// The page of the scans is closed: what is being read for it stops. Never stale.
    LeaveScans,
    /// Asks what the reports say of a workload or of a Pod, when its tab opens; answered with
    /// [`Event::WorkloadScansUpdated`]. `None`: the tab is closed, and that is never stale.
    AskWorkloadScans {
        /// The object.
        key: Option<ObjectKey>,
    },
    /// Reads the reports about the object of the tab again.
    RefreshWorkloadScans,
    /// Asks the rules of Kyverno and of Gatekeeper and who breaks them
    /// ([`crate::compliance`]); answered with [`Event::ComplianceUpdated`]. The cluster is
    /// read when nothing is, or something old.
    AskCompliance {
        /// The namespaces picked; empty: all of them.
        namespaces: Vec<String>,
    },
    /// Reads the rules and the reports again.
    RefreshCompliance,
    /// Reads the next whole reports, on a click of the user.
    ReadMoreCompliance,
    /// The page of the rules is closed: what is being read for it stops. Never stale.
    LeaveCompliance,
    /// What the page that compares two sides asks ([`crate::compare`]); answered with
    /// [`Event::CompareUpdated`]. [`CompareRequest::Leave`] is never stale.
    Compare {
        /// What it asks.
        request: CompareRequest,
    },
    /// What the dialog of the incident report asks ([`crate::incident`]); answered with
    /// [`Event::IncidentUpdated`]. [`IncidentRequest::Leave`] is never stale.
    Incident {
        /// What it asks.
        request: IncidentRequest,
    },
}

impl Command {
    /// Whether it asks the cluster again for a page or for a list that was read.
    pub fn reads_again(&self) -> bool {
        matches!(
            self,
            Command::Refresh
                | Command::RefreshAccess
                | Command::RefreshTalk
                | Command::RefreshSizing
                | Command::RefreshUpgrade
                | Command::RefreshScans
                | Command::RefreshWorkloadScans
                | Command::RefreshCompliance
                | Command::Compare {
                    request: CompareRequest::Refresh
                }
        )
    }
}

/// Events from the core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A new view of a table is published in its [`crate::ViewCell`]; the envelope
    /// carries its `view_gen`.
    ViewPublished {
        /// The table.
        table: TableId,
    },
    /// The channel overflowed: deltas of this scope were merged, the UI must read the
    /// published view again. `namespace: None` means the whole kind.
    Resync {
        /// Kind of the merged deltas.
        kind: Kind,
        /// Namespace of the merged deltas, or `None` for all.
        namespace: Option<String>,
    },
    /// The chain of the requested object changed.
    ChainUpdated {
        /// The new chain.
        chain: Box<ChainDocument>,
    },
    /// The KPIs and segments of the ESO view changed.
    EsoSummaryUpdated {
        /// KPIs.
        kpis: EsoKpis,
        /// Segments of the state bar.
        segments: EsoSegments,
    },
    /// A notice for the banner or the status bar: a code and its parameters.
    Notice {
        /// The code.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The detail of the open object changed (or was computed for the first time).
    DetailUpdated {
        /// The new view.
        detail: Box<DetailView>,
    },
    /// The YAML asked for with [`Command::RequestYaml`].
    YamlReady {
        /// The object.
        key: ObjectKey,
        /// The text (never stored; keep it only while the YAML tab is open).
        text: YamlText,
        /// true: a Secret whose full `GET` was refused (403); its metadata only, the text
        /// holds no data.
        metadata_only: bool,
    },
    /// The YAML could not be read: `rbac.forbidden` (with the verb `get` and the
    /// resource), `detail.not_found`, `watch.metadata_unsupported` (the metadata
    /// fallback of a Secret answered in full form: refused, never shown), `detail.too_large`, `detail.offline`, or a
    /// transport code.
    YamlFailed {
        /// The object.
        key: ObjectKey,
        /// What failed.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// New lines of a log session, oldest first.
    LogLines {
        /// The session (one per [`Command::StartLogs`]); drop the lines of another one.
        session: u64,
        /// The container read.
        target: LogTarget,
        /// The lines.
        lines: Vec<LogLine>,
        /// Lines dropped just before these ones because the host buffer was full
        /// ([`crate::detail::LOG_RING_MAX_LINES`] lines or
        /// [`crate::detail::LOG_RING_MAX_BYTES`] bytes not yet read by the UI).
        dropped: u64,
    },
    /// How the Pods of the workload of a log session are read changed (never sent in a
    /// session on one Pod).
    LogPods {
        /// The session.
        session: u64,
        /// The workload and the container read.
        target: LogTarget,
        /// The Pods read, left out, cut, and the last to come or go.
        pods: LogPods,
    },
    /// The state of a log session changed.
    LogState {
        /// The session.
        session: u64,
        /// The container read.
        target: LogTarget,
        /// The new state.
        state: LogState,
    },
    /// The connection of the live host changed (state, plugin approval, identity,
    /// limited access); see [`crate::connection`]. A host with no context never sends
    /// it.
    Connection {
        /// What changed.
        change: ConnectionEvent,
    },
    /// A protected action waits for its confirmation: show the popup.
    ConfirmationRequired {
        /// What the popup shows.
        request: Box<ConfirmationRequest>,
    },
    /// The request is no longer pending (`protected.request_stale`, the popup closes).
    /// A context, identity or object that changed since the popup showed it is answered
    /// with [`Event::ActionUnavailable`] carrying `protected.request_stale`.
    ConfirmationRejected {
        /// [`ConfirmationRequest::request`].
        request: u64,
        /// Why.
        code: Code,
        /// Its parameters (none today).
        params: Params,
    },
    /// A protected action cannot run now: the UI shows it disabled with this reason.
    ActionUnavailable {
        /// The action asked for.
        action: ProtectedAction,
        /// Why (`protected.identity_unconfirmed`, `protected.offline`,
        /// `protected.invalid_target`, `protected.request_stale`,
        /// `exec.kubectl_not_found`, `delete.uid_unknown`).
        code: Code,
        /// Its parameters (`command`: the command to copy when kubectl is missing).
        params: Params,
    },
    /// The versions of the Deployment open in the detail ([`crate::rollout`]): sent when it
    /// opens, once its ReplicaSets are read, then each time they are read again.
    RolloutUpdated {
        /// The Deployment.
        deployment: ObjectKey,
        /// Where its versions stand.
        state: RolloutState,
    },
    /// The analyses and the versions of the Rollout of Argo Rollouts open in the detail
    /// ([`crate::argo_rollout`]): sent when they are read, then each time they are read again.
    /// Never sent for a Rollout with nothing in progress and no analysis.
    RolloutRunsUpdated {
        /// The Rollout and what was read.
        update: crate::argo_rollout::RolloutRunsUpdate,
    },
    /// The way of a request to the Service, or through the Ingress or the HTTPRoute, open in the
    /// detail ([`crate::reach`]): sent when it opens, once it is read, then each time it is
    /// read again.
    ReachUpdated {
        /// The Service, the Ingress or the HTTPRoute.
        object: ObjectKey,
        /// Where the reading stands.
        state: ReachState,
    },
    /// What keeps the object open in the detail, which is being deleted
    /// ([`crate::deletion`]): sent when its deletion is seen, once it is read, then each time
    /// what it says changes.
    DeletionUpdated {
        /// The object.
        object: ObjectKey,
        /// Where the reading stands.
        state: DeletionState,
    },
    /// The road of a scale-up from the object open in the detail ([`crate::scaling`]), or the
    /// room for a Pod that waits for some: sent when it opens, once it is read, then each time
    /// what it says changes.
    ScalingUpdated {
        /// The autoscaler, the object of KEDA, the workload or the Pod.
        object: ObjectKey,
        /// Where the reading stands.
        state: ScalingState,
    },
    /// The values of the Secret asked for with [`Command::ShowSecretValues`], for the
    /// values view only (never stored, logged or put in a tooltip). Drop them when the
    /// Secret is no longer open, or on [`Event::SecretValuesHidden`].
    SecretValuesShown {
        /// The Secret.
        secret: ObjectKey,
        /// Its `metadata.resourceVersion` at the read.
        resource_version: Option<String>,
        /// Every key of `data`, sorted by key.
        values: Vec<SecretValue>,
    },
    /// The values could not be read.
    SecretValuesFailed {
        /// The Secret.
        secret: ObjectKey,
        /// `reveal.forbidden` (with `command` and `user`), `reveal.secret_absent`,
        /// `reveal.too_large`, `reveal.invalid_answer`, `protected.offline`,
        /// `protected.invalid_target` or a transport code.
        code: Code,
        /// Its parameters (namespace and name; never a value).
        params: Params,
    },
    /// The values shown (or being read) must go now (drop them).
    SecretValuesHidden {
        /// The Secret.
        secret: ObjectKey,
        /// Why.
        reason: HideReason,
    },
    /// The content of the revision asked for with [`Command::ReadRelease`], for the
    /// detail of the release only (never stored, logged or put in a tooltip). Drop it
    /// when the release is no longer open, or on [`Event::ReleaseHidden`].
    ReleaseShown {
        /// The release.
        release: ObjectKey,
        /// The revision read.
        revision: u32,
        /// What its Secret holds.
        content: Box<ReleaseContent>,
    },
    /// The content of a release could not be read.
    ReleaseFailed {
        /// The release.
        release: ObjectKey,
        /// The revision asked for.
        revision: u32,
        /// `reveal.forbidden`, `reveal.secret_absent`, `reveal.too_large`,
        /// `reveal.invalid_answer`, `protected.offline`, `protected.invalid_target` or a
        /// transport code.
        code: Code,
        /// Its parameters (namespace and name; never a value).
        params: Params,
    },
    /// The content of a release shown (or being read) must go now (drop it).
    ReleaseHidden {
        /// The release.
        release: ObjectKey,
        /// Why.
        reason: HideReason,
    },
    /// A shell has its tab in the panel of the app ([`crate::pod_shell`]).
    ShellOpened {
        /// The Pod.
        pod: ObjectKey,
    },
    /// The file confirmed for a container is on its way, or could not go: the handle of the
    /// files says which ([`crate::pod_files`]).
    FileSending {
        /// The Pod.
        pod: ObjectKey,
    },
    /// The change confirmed for a Helm release is checked once more, then runs: the handle of
    /// the releases says how it goes ([`crate::helm_change`]).
    ReleaseChanging {
        /// The release.
        release: ObjectKey,
    },
    /// The exec script runs in a terminal.
    ExecLaunched {
        /// The Pod (a drain: the Node).
        pod: ObjectKey,
        /// The container (a drain: empty).
        container: String,
        /// The terminal used (`Terminal`, `gnome-terminal`, the settings template).
        terminal: String,
    },
    /// No terminal could be opened: the command is on the clipboard (`copied`), or the
    /// UI must offer to copy it (`copied` false).
    ExecCopied {
        /// The Pod (a drain: the Node).
        pod: ObjectKey,
        /// The container (a drain: empty).
        container: String,
        /// The command line, quoted for a POSIX shell (no secret: paths and names).
        command: String,
        /// The host put it on the clipboard.
        copied: bool,
        /// Why (`exec.terminal_not_found`, `exec.launch_failed`).
        code: Code,
    },
    /// The exec cannot be built: `exec.kubectl_not_found` (with `command`),
    /// `exec.invalid_argument` (a NUL or a newline in a value, a kubeconfig file whose path no
    /// `KUBECONFIG` can hold).
    ExecUnavailable {
        /// The Pod (a drain: the Node).
        pod: ObjectKey,
        /// The container (a drain: empty).
        container: String,
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The exec failed: `exec.script_failed` (the script could not be written).
    ExecFailed {
        /// The Pod (a drain: the Node).
        pod: ObjectKey,
        /// The container (a drain: empty).
        container: String,
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The API server accepted the `DELETE` of the object confirmed in the popup
    /// (2xx): the object goes away through the watch (it may show `Terminating` while
    /// its finalizers run).
    DeleteRequested {
        /// The object.
        object: ObjectKey,
        /// Its real kind name (`Deployment`), for the notice.
        kind_name: String,
    },
    /// The delete of the object confirmed in the popup failed: `delete.forbidden`
    /// (with `command` and `user`), `delete.not_found`, `delete.conflict`,
    /// `delete.failed` (with `status`), `delete.no_answer` (it may have been applied),
    /// `protected.offline` (nothing was sent), the re-login code of a 401, or a
    /// transport code. `message` is the server's `Status.message`, display-safe.
    DeleteFailed {
        /// The object.
        object: ObjectKey,
        /// Its real kind name.
        kind_name: String,
        /// What failed.
        code: Code,
        /// Its parameters (never a body or Secret data).
        params: Params,
    },
    /// The draft of an edit was refused before its popup ([`Command::ReviewEdit`]): it
    /// changes nothing (`edit.no_change`), it is not valid YAML (`edit.invalid_yaml`),
    /// it changes the identity or the resourceVersion of the object
    /// (`edit.identity_changed`), it would write a list the YAML tab shows cleaned
    /// (`edit.lossy_list`), the host holds no read of the object (`edit.not_read`), it
    /// is too large (`detail.too_large`), or its dry run failed (`edit.forbidden` with
    /// `command` and `user`, `edit.not_found`, `edit.conflict`, `edit.invalid` with
    /// the causes, `edit.failed`, a transport code). Nothing was changed: the draft
    /// stays in the editor.
    EditRejected {
        /// The object.
        object: ObjectKey,
        /// Why.
        code: Code,
        /// Its parameters (never a value of the draft).
        params: Params,
        /// The causes the server gave (a 400 or a 422), in its order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        causes: Vec<EditCause>,
    },
    /// The API server accepted the one `PATCH` of the edit confirmed in the popup (2xx):
    /// the change shows through the watch, or the next read of the object.
    EditApplied {
        /// The object.
        object: ObjectKey,
        /// Its real kind name (`Deployment`), for the notice.
        kind_name: String,
    },
    /// The `PATCH` of the edit confirmed in the popup failed: `edit.conflict` (the
    /// object changed since it was read: keep the draft, reload), `edit.forbidden`
    /// (with `command` and `user`), `edit.not_found`, `edit.invalid` (with the causes),
    /// `edit.failed` (with `status`), `edit.no_answer` (it may have been applied),
    /// `protected.offline` (nothing was sent), the re-login code of a 401, or a
    /// transport code. `message` is the server's `Status.message`, display-safe (never
    /// for a Secret).
    EditFailed {
        /// The object.
        object: ObjectKey,
        /// Its real kind name.
        kind_name: String,
        /// What failed.
        code: Code,
        /// Its parameters (never a body or Secret data).
        params: Params,
        /// The causes the server gave (a 400 or a 422).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        causes: Vec<EditCause>,
    },
    /// The API server accepted the one write of the scale, the restart, the cordon, the
    /// suspend (a `PATCH`) or the trigger (the `POST` of its Job) confirmed in the popup
    /// (2xx): the change shows through the watch, or the next read of the object.
    WriteApplied {
        /// The action (its object; the replicas of a scale; the value a cordon or a
        /// suspend set).
        action: ProtectedAction,
        /// The real kind name (`Deployment`), for the notice.
        kind_name: String,
        /// The name of the Job a trigger created (in the namespace of its CronJob).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<String>,
    },
    /// The write of the scale, the restart, the cordon, the suspend or the trigger
    /// confirmed in the popup failed: `scale.*`, `restart.*`, `cordon.*`, `suspend.*` or
    /// `trigger.*` (`forbidden` with `command` and `user`, `not_found`, `conflict`: the
    /// uid shown is no longer the object's, or the Job of a trigger exists already,
    /// `invalid` with the causes, `failed` with `status`, `no_answer`: it may have been
    /// applied), `protected.offline` (nothing was sent), the re-login code of a 401, or
    /// a transport code. `message` is the server's `Status.message`, display-safe.
    WriteFailed {
        /// The action.
        action: ProtectedAction,
        /// The real kind name.
        kind_name: String,
        /// What failed.
        code: Code,
        /// Its parameters (never a body).
        params: Params,
        /// The causes the server gave (a 400 or a 422).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        causes: Vec<EditCause>,
    },
    /// A group action waits for its confirmation: show its popup.
    GroupConfirmationRequired {
        /// What the popup shows, and what its button sends.
        confirmation: Box<GroupConfirmation>,
    },
    /// No popup for a group action: the reason, for a toast (`protected.*`,
    /// `group.too_many`, `group.running`, `group.nothing_to_send`).
    GroupUnavailable {
        /// The table.
        table: TableId,
        /// The action asked for.
        action: GroupAction,
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The group popup `request` cannot be confirmed any more. Nothing was sent.
    GroupRejected {
        /// [`GroupConfirmation::request`].
        request: u64,
        /// Why (`protected.request_stale`, `protected.offline`,
        /// `protected.identity_unconfirmed`).
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// Where a running group is: sent when it starts, then at most every
    /// [`crate::group::GROUP_PROGRESS_INTERVAL_MS`] when a number changed. None after its
    /// [`Event::GroupFinished`].
    GroupProgressed {
        /// The numbers.
        progress: GroupProgress,
    },
    /// The group ended: the one report, once nothing is in flight.
    GroupFinished {
        /// What was accepted, refused and not sent.
        report: Box<GroupReport>,
    },
    /// The text cannot be created as written ([`Command::ReviewCreate`]), or a creation
    /// could not start ([`Command::ConfirmCreate`]): nothing was created.
    CreateRejected {
        /// Every reason, in the order of the text (at least one).
        problems: Vec<CreateProblem>,
    },
    /// Every dry run passed: the popup of the creation.
    CreateConfirmationRequired {
        /// The objects.
        confirmation: Box<CreateConfirmation>,
    },
    /// An object of a check or of a creation was answered.
    CreateProgressed {
        /// The numbers.
        progress: CreateProgress,
    },
    /// The creation ended: what was created, what stopped it and what was not sent.
    CreateFinished {
        /// The report.
        report: Box<CreateReport>,
    },
    /// The discovered kinds changed: read the host's
    /// [`crate::resources::KindListCell`] again.
    KindsUpdated,
    /// The columns, mode or status of the generic table changed: read its
    /// [`crate::resources::KindViewCell`] again (row changes come as
    /// [`Event::ViewPublished`] with [`TableId::Resources`]).
    KindTableUpdated {
        /// The open kind.
        kind: ResourceId,
    },
    /// The overview summary of a subscription ([`Command::SubscribeOverview`]): sent
    /// at once, then when it changed, at most every
    /// [`crate::overview::OVERVIEW_SUMMARY_INTERVAL_MS`].
    OverviewUpdated {
        /// What the cluster looks like now.
        summary: Box<OverviewSummary>,
    },
    /// The history of the subscribed range: sent at once, when the range changes and
    /// each time a minute closes.
    OverviewSeriesUpdated {
        /// The buckets of the range.
        series: Box<OverviewSeries>,
    },
    /// The 24 h history of the ExternalSecrets (the "24 h" column of the ESO table):
    /// sent once the state is loaded, then at most once per minute when it changed.
    EsoHistoryUpdated {
        /// Every ExternalSecret of the state.
        history: Box<EsoHistory>,
    },
    /// The issue list of a subscription ([`Command::SubscribeIssues`]): sent at the next
    /// tick, then when it changed, at most every [`crate::issues::ISSUES_INTERVAL_MS`].
    IssuesUpdated {
        /// The list.
        issues: Box<IssueList>,
    },
    /// What changed, for a subscription ([`Command::SubscribeChanges`]): sent at the next
    /// tick, then when it changed, at most every
    /// [`crate::changes::CHANGES_INTERVAL_MS`].
    ChangesUpdated {
        /// The page.
        changes: Box<ChangeList>,
    },
    /// The port-forward dialog to show for a [`Command::RequestPortForward`].
    PortForwardConfirmation {
        /// What it shows.
        request: Box<ForwardRequest>,
    },
    /// "Démarrer" was refused: `protected.stale` (the dialog closes) or a
    /// `port_forward.*` code shown in the dialog, which stays open.
    PortForwardRejected {
        /// [`ForwardRequest::request`].
        request: u64,
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// A forward of `object` cannot be asked now: a `protected.*` gate, kubectl
    /// missing, the limit, or the read of the object failed.
    PortForwardUnavailable {
        /// The object.
        object: ObjectKey,
        /// Why.
        code: Code,
        /// Its parameters.
        params: Params,
    },
    /// The forward confirmed in the dialog started: it is the row `id` of the host
    /// status (`starting`).
    PortForwardStarted {
        /// [`ForwardRequest::request`].
        request: u64,
        /// [`crate::port_forward::PortForward::id`].
        id: u64,
    },
    /// The question `turn` was accepted and sent.
    AssistantStarted {
        /// The question.
        turn: AssistantTurn,
        /// Values redacted from the question before it was sent.
        hidden: u32,
    },
    /// Text of the answer to append (deltas joined).
    AssistantText {
        /// The question.
        turn: AssistantTurn,
        /// The request of the turn the text belongs to (0 first).
        round: u8,
        /// The text to append.
        text: String,
    },
    /// A read of the assistant: sent `running`, then once more `done` or `failed` (the UI
    /// replaces the line by `(turn, call)`).
    AssistantTool {
        /// The question.
        turn: AssistantTurn,
        /// The call, numbered from 0 in the turn.
        call: ToolCallId,
        /// What it reads.
        read: ToolRead,
        /// Its state.
        state: ToolState,
    },
    /// A card the assistant proposes (nothing was done).
    AssistantProposal {
        /// The question.
        turn: AssistantTurn,
        /// The call that proposed it.
        call: ToolCallId,
        /// The card.
        proposal: Proposal,
    },
    /// The question `turn` ended: always the last event of a turn.
    AssistantTurnEnded {
        /// The question.
        turn: AssistantTurn,
        /// How.
        end: TurnEnd,
    },
    /// The answer to [`Command::AssistantTest`].
    AssistantTested {
        /// The result.
        result: TestResult,
    },
    /// The past asked for with [`Command::ShowUsageHistory`]: sent at once, then each time
    /// it is read.
    UsageHistoryUpdated {
        /// The object.
        key: ObjectKey,
        /// The period.
        range: OverviewRange,
        /// Where it stands.
        history: HistoryState,
    },
    /// Where the reading of the volumes stands ([`Command::ShowVolumes`]): sent at once, then
    /// each time it is read. The numbers of the list are in its rows
    /// ([`crate::resources::GenericRow::volume`]).
    VolumesUpdated {
        /// Where it stands.
        state: VolumesState,
        /// The volume of the claim asked for.
        claim: Option<Box<ClaimVolume>>,
    },
    /// The answer to [`Command::FindPrometheus`]: that it is searching, then what it found.
    PrometheusFound {
        /// The Services.
        search: PrometheusSearch,
    },
    /// The answer to [`Command::AskAccess`]: sent at once with what is known, then when the
    /// roles and the bindings are read.
    AccessUpdated {
        /// The question and its answer.
        report: Box<AccessReport>,
    },
    /// The answer to [`Command::AskTalk`]: sent at once with what is known, then when what it
    /// needs is read.
    TalkUpdated {
        /// The question and its answer.
        report: Box<TalkReport>,
    },
    /// What the workloads ask for beside what they used ([`Command::AskSizing`]): sent at once
    /// with what is known, then after each group of namespaces read.
    SizingUpdated {
        /// What the page shows.
        report: Box<SizingReport>,
    },
    /// The answer to [`Command::AskUpgrade`]: sent at once with what is known, then each time
    /// a part of the reading ends.
    UpgradeUpdated {
        /// What to settle, and what was not checked.
        report: Box<UpgradeReport>,
    },
    /// The answer to [`Command::AskScans`]: sent at once with what is known, then each time a
    /// part of the reading ends.
    ScansUpdated {
        /// What the page shows.
        report: Box<ScansReport>,
    },
    /// The answer to [`Command::AskCompliance`]: sent at once with what is known, then each
    /// time a part of the reading ends.
    ComplianceUpdated {
        /// What the page shows.
        report: Box<ComplianceReport>,
    },
    /// The answer to [`Command::AskWorkloadScans`]: sent at once, then when its reports are read.
    WorkloadScansUpdated {
        /// What the tab shows.
        scans: Box<WorkloadScans>,
    },
    /// The answer to [`Command::Compare`]: sent at once with what is known, then each time the
    /// other cluster or the reading goes on.
    CompareUpdated {
        /// What the page shows.
        report: Box<CompareReport>,
    },
    /// The answer to [`Command::Incident`]: at once with what the app follows, then once more
    /// with the log lines.
    IncidentUpdated {
        /// What the report is written with.
        facts: Box<IncidentFacts>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_json_is_tagged() {
        let message = CommandMessage {
            generation: Generation {
                context_gen: 1,
                view_gen: 4,
            },
            body: Command::Reorder {
                table: TableId::Pods,
            },
        };
        let json = serde_json::to_string(&message).unwrap();
        assert_eq!(
            json,
            r#"{"generation":{"context_gen":1,"view_gen":4},"body":{"command":"reorder","table":"pods"}}"#
        );
        let back: CommandMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(back, message);
    }

    #[test]
    fn connection_messages_round_trip() {
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::Connection {
                request: ConnectionCommand::Retry,
            },
        };
        let json = serde_json::to_string(&command).unwrap();
        assert_eq!(
            json,
            r#"{"generation":{"context_gen":0,"view_gen":0},"body":{"command":"connection","request":{"action":"retry"}}}"#
        );
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).unwrap(),
            command
        );
        let event = EventMessage {
            generation: Generation::default(),
            body: Event::Connection {
                change: ConnectionEvent::IdentityChecked {
                    identity: crate::connection::IdentityStatus::Unavailable,
                },
            },
        };
        let json = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<EventMessage>(&json).unwrap(), event);
    }

    #[test]
    fn overview_messages_round_trip() {
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::SubscribeOverview {
                range: OverviewRange::Week,
            },
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert!(
            json.contains(r#"{"command":"subscribe_overview","range":"week"}"#),
            "{json}"
        );
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
        let series = OverviewSeries {
            range: OverviewRange::Hour,
            bucket_ms: OverviewRange::Hour.bucket_ms(),
            at: 120_000,
            buckets: vec![crate::overview::OverviewBucket {
                start: 60_000,
                covered: 60_000,
                restarts: 4,
                ..Default::default()
            }],
            collecting_since: Some(60_000),
        };
        let event = EventMessage {
            generation: Generation::default(),
            body: Event::OverviewSeriesUpdated {
                series: Box::new(series),
            },
        };
        let json = serde_json::to_string(&event).unwrap_or_default();
        assert_eq!(
            serde_json::from_str::<EventMessage>(&json).ok(),
            Some(event)
        );
    }

    #[test]
    fn issue_messages_round_trip() {
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::SubscribeIssues,
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert!(json.contains(r#"{"command":"subscribe_issues"}"#), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
        let event = EventMessage {
            generation: Generation::default(),
            body: Event::IssuesUpdated {
                issues: Box::new(IssueList::empty(5)),
            },
        };
        let json = serde_json::to_string(&event).unwrap_or_default();
        assert!(json.contains(r#""event":"issues_updated""#), "{json}");
        assert_eq!(
            serde_json::from_str::<EventMessage>(&json).ok(),
            Some(event)
        );
    }

    #[test]
    fn change_messages_round_trip() {
        let query = ChangeQuery {
            namespaces: vec!["shop".to_string()],
            ..ChangeQuery::default()
        };
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::SubscribeChanges {
                query: query.clone(),
            },
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
        let event = EventMessage {
            generation: Generation::default(),
            body: Event::ChangesUpdated {
                changes: Box::new(ChangeList {
                    at: 5,
                    query,
                    from: 1,
                    to: 5,
                    lines: Vec::new(),
                    cut: false,
                    followed_since: Some(2),
                    external_secrets_only_before: None,
                    current: None,
                }),
            },
        };
        let json = serde_json::to_string(&event).unwrap_or_default();
        assert!(json.contains(r#""event":"changes_updated""#), "{json}");
        assert_eq!(
            serde_json::from_str::<EventMessage>(&json).ok(),
            Some(event)
        );
    }

    #[test]
    fn notice_round_trips() {
        let mut params = Params::new();
        params.insert("namespace".to_string(), "payments".to_string());
        let message = EventMessage {
            generation: Generation::default(),
            body: Event::Notice {
                code: Code::WatchMetadataUnsupported,
                params,
            },
        };
        let json = serde_json::to_string(&message).unwrap();
        let back: EventMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(back, message);
    }

    #[test]
    fn secret_value_messages_round_trip_without_the_value() {
        use crate::protected::ExecShellChoice;
        use crate::secret_values::{RevealedEncoding, RevealedValue};
        let action = ProtectedAction::Exec {
            pod: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
            container: "app".to_string(),
            shell: ExecShellChoice::Bash,
            language: "fr".to_string(),
        };
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::RequestProtectedAction { action },
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert!(
            json.contains(r#""command":"request_protected_action""#),
            "{json}"
        );
        assert!(json.contains(r#""language":"fr""#), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
        // A request written without a language reads as one without (English).
        let older = r#"{"action":"exec","pod":{"kind":"Pod","namespace":"payments","name":"api-0"},"container":"app","shell":"sh"}"#;
        let read: Option<ProtectedAction> = serde_json::from_str(older).ok();
        assert!(
            matches!(&read, Some(ProtectedAction::Exec { language, .. }) if language.is_empty()),
            "{read:?}"
        );
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db");
        let show = CommandMessage {
            generation: Generation::default(),
            body: Command::ShowSecretValues {
                secret: secret.clone(),
            },
        };
        let json = serde_json::to_string(&show).unwrap_or_default();
        assert!(json.contains(r#""command":"show_secret_values""#), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(show)
        );
        let shown = Event::SecretValuesShown {
            secret: secret.clone(),
            resource_version: Some("42".to_string()),
            values: vec![
                SecretValue {
                    key: "password".to_string(),
                    value: RevealedValue::new(
                        RevealedEncoding::Text,
                        secrecy::SecretString::from("kd-witness-message"),
                    ),
                },
                SecretValue {
                    key: "tls.key".to_string(),
                    value: RevealedValue::new(
                        RevealedEncoding::Base64,
                        secrecy::SecretString::from("a2Qtd2l0bmVzcy1tZXNzYWdl"),
                    ),
                },
            ],
        };
        let json = serde_json::to_string(&shown).unwrap_or_default();
        assert!(json.contains(r#""event":"secret_values_shown""#), "{json}");
        assert!(json.contains(r#""key":"password""#), "{json}");
        for witness in ["kd-witness-message", "a2Qtd2l0bmVzcy1tZXNzYWdl"] {
            assert!(!json.contains(witness), "{json}");
            let debug = format!("{shown:?}");
            assert!(!debug.contains(witness), "{debug}");
            assert!(debug.contains("[hidden]"), "{debug}");
        }
        // Read back, the keys and encodings stay and every value is empty.
        let back = serde_json::from_str::<Event>(&json).ok();
        let Some(Event::SecretValuesShown { values, .. }) = back else {
            panic!("{back:?}");
        };
        let keys: Vec<(&str, RevealedEncoding, bool)> = values
            .iter()
            .map(|pair| {
                (
                    pair.key.as_str(),
                    pair.value.encoding(),
                    pair.value.is_empty(),
                )
            })
            .collect();
        assert_eq!(
            keys,
            [
                ("password", RevealedEncoding::Text, true),
                ("tls.key", RevealedEncoding::Base64, true)
            ]
        );
        let hidden = Event::SecretValuesHidden {
            secret,
            reason: HideReason::Changed,
        };
        let json = serde_json::to_string(&hidden).unwrap_or_default();
        assert!(json.contains(r#""reason":"changed""#), "{json}");
        assert_eq!(serde_json::from_str::<Event>(&json).ok(), Some(hidden));
        let hide = CommandMessage {
            generation: Generation::default(),
            body: Command::HideSecretValues,
        };
        let json = serde_json::to_string(&hide).unwrap_or_default();
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(hide)
        );
    }

    #[test]
    fn port_forward_messages_round_trip() {
        let service = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("", "services")),
            "payments",
            "api",
        );
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::RequestPortForward {
                object: service.clone(),
                remote_port: Some(80),
                local_port: None,
            },
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert!(
            json.contains(r#""command":"request_port_forward""#),
            "{json}"
        );
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
        let confirmation = EventMessage {
            generation: Generation::default(),
            body: Event::PortForwardConfirmation {
                request: Box::new(crate::port_forward::ForwardRequest {
                    request: 3,
                    context: "prod".to_string(),
                    identity: "jane".to_string(),
                    object: service,
                    kind: crate::port_forward::ForwardKind::Service,
                    ports: vec![crate::port_forward::DeclaredPort {
                        port: 80,
                        name: Some("http".to_string()),
                        local: 8080,
                    }],
                    remote_port: Some(80),
                    local_port: None,
                    free_local: 8080,
                }),
            },
        };
        let json = serde_json::to_string(&confirmation).unwrap_or_default();
        assert!(
            json.contains(r#""event":"port_forward_confirmation""#),
            "{json}"
        );
        assert!(json.contains(r#""kind":"service""#), "{json}");
        assert_eq!(
            serde_json::from_str::<EventMessage>(&json).ok(),
            Some(confirmation)
        );
    }

    #[test]
    fn assistant_ask_round_trips() {
        let command = CommandMessage {
            generation: Generation {
                context_gen: 2,
                view_gen: 0,
            },
            body: Command::AssistantAsk {
                turn: AssistantTurn(7),
                text: "Pourquoi ce Pod redémarre ?".to_string(),
                focus: Some(ObjectKey::namespaced(Kind::Pod, "payments", "api")),
                language: "fr".to_string(),
            },
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert!(json.contains(r#""command":"assistant_ask""#), "{json}");
        assert!(json.contains(r#""turn":7"#), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
    }

    #[test]
    fn assistant_tool_round_trips() {
        let mut params = Params::new();
        params.insert(crate::codes::param::KIND.to_string(), "Pod".to_string());
        for state in [
            ToolState::Running,
            ToolState::Done {
                chars: 1_200,
                hidden: 2,
            },
            ToolState::Failed {
                code: Code::AssistantAbsent,
                params,
            },
        ] {
            let event = EventMessage {
                generation: Generation::default(),
                body: Event::AssistantTool {
                    turn: AssistantTurn(3),
                    call: ToolCallId(1),
                    read: ToolRead::Logs {
                        namespace: "payments".to_string(),
                        pod: "api".to_string(),
                        container: "app".to_string(),
                        lines: 100,
                        previous: false,
                    },
                    state,
                },
            };
            let json = serde_json::to_string(&event).unwrap_or_default();
            assert!(json.contains(r#""event":"assistant_tool""#), "{json}");
            assert!(json.contains(r#""tool":"logs""#), "{json}");
            assert_eq!(
                serde_json::from_str::<EventMessage>(&json).ok(),
                Some(event)
            );
        }
    }

    #[test]
    fn group_messages_round_trip() {
        use crate::group::{GroupEnd, GroupNote, GroupObject, GroupReason, NamespaceCount};

        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let commands = [
            Command::CheckRows {
                table: TableId::Pods,
                serial: 4,
                change: CheckChange::Check {
                    keys: vec![pod.clone()],
                },
            },
            Command::CheckRows {
                table: TableId::Resources,
                serial: 5,
                change: CheckChange::Shown { checked: true },
            },
            Command::RequestGroupAction {
                table: TableId::Resources,
                action: GroupAction::Scale { replicas: 3 },
            },
            Command::ConfirmGroupAction { request: 7 },
            Command::CancelGroupAction,
            Command::StopGroupAction { request: 7 },
        ];
        for body in commands {
            let command = CommandMessage {
                generation: Generation::default(),
                body,
            };
            let json = serde_json::to_string(&command).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<CommandMessage>(&json).ok(),
                Some(command),
                "{json}"
            );
        }
        let reason = GroupReason {
            code: Code::DeleteForbidden,
            params: Params::new(),
            objects: vec![pod],
            causes: Vec::new(),
        };
        let events = [
            Event::GroupConfirmationRequired {
                confirmation: Box::new(GroupConfirmation {
                    request: 7,
                    table: TableId::Pods,
                    action: GroupAction::Delete,
                    context: "ctx".to_string(),
                    identity: "jane".to_string(),
                    kind_name: "Pod".to_string(),
                    objects: vec![GroupObject {
                        namespace: Some("payments".to_string()),
                        name: "api-0".to_string(),
                        uid: "7e6c0f2e-0000-4000-8000-000000000001".to_string(),
                        replicas: None,
                        job: None,
                    }],
                    namespaces: vec![NamespaceCount {
                        name: "payments".to_string(),
                        count: 1,
                    }],
                    notes: vec![GroupNote::Dependents {
                        objects: 1,
                        known: None,
                    }],
                    skipped: vec![reason.clone()],
                }),
            },
            Event::GroupUnavailable {
                table: TableId::Pods,
                action: GroupAction::Delete,
                code: Code::GroupTooMany,
                params: Params::new(),
            },
            Event::GroupRejected {
                request: 7,
                code: Code::ProtectedRequestStale,
                params: Params::new(),
            },
            Event::GroupProgressed {
                progress: GroupProgress {
                    request: 7,
                    total: 2,
                    accepted: 1,
                    refused: 0,
                    in_flight: 1,
                    stopping: true,
                },
            },
            Event::GroupFinished {
                report: Box::new(GroupReport {
                    request: 7,
                    table: TableId::Pods,
                    action: GroupAction::Delete,
                    kind_name: "Pod".to_string(),
                    total: 2,
                    accepted: 1,
                    refused: vec![reason],
                    not_sent: Vec::new(),
                    end: GroupEnd::Done,
                }),
            },
        ];
        for body in events {
            let event = EventMessage {
                generation: Generation::default(),
                body,
            };
            let json = serde_json::to_string(&event).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<EventMessage>(&json).ok(),
                Some(event),
                "{json}"
            );
        }
    }

    #[test]
    fn delete_messages_round_trip() {
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::RequestProtectedAction {
                action: ProtectedAction::Delete {
                    object: pod.clone(),
                },
            },
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert!(json.contains(r#""action":"delete""#), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
        let requested = EventMessage {
            generation: Generation::default(),
            body: Event::DeleteRequested {
                object: pod.clone(),
                kind_name: "Pod".to_string(),
            },
        };
        let json = serde_json::to_string(&requested).unwrap_or_default();
        assert!(json.contains(r#""event":"delete_requested""#), "{json}");
        assert_eq!(
            serde_json::from_str::<EventMessage>(&json).ok(),
            Some(requested)
        );
        let failed = EventMessage {
            generation: Generation::default(),
            body: Event::DeleteFailed {
                object: pod.clone(),
                kind_name: "Pod".to_string(),
                code: Code::DeleteConflict,
                params: Params::from([(
                    crate::codes::param::MESSAGE.to_string(),
                    "Precondition failed: UID in precondition".to_string(),
                )]),
            },
        };
        let json = serde_json::to_string(&failed).unwrap_or_default();
        assert!(json.contains(r#""event":"delete_failed""#), "{json}");
        assert!(json.contains(r#""code":"delete.conflict""#), "{json}");
        assert_eq!(
            serde_json::from_str::<EventMessage>(&json).ok(),
            Some(failed)
        );
        // The popup of a delete carries its facts; an exec has none, and
        // its JSON form has no `delete` field. No name to type travels any more.
        use crate::protected::{DeleteConsequence, DeleteFacts};
        let request = ConfirmationRequest {
            request: 4,
            context: "kind-lab".to_string(),
            namespace: Some("payments".to_string()),
            object: pod.clone(),
            action: ProtectedAction::Delete {
                object: pod.clone(),
            },
            identity: "admin".to_string(),
            edit: None,
            write: None,
            delete: Some(DeleteFacts {
                kind_name: "Pod".to_string(),
                uid: "0b7c1d4e-0000-4000-8000-000000000001".to_string(),
                consequences: vec![DeleteConsequence::Recreated {
                    owner_kind: "ReplicaSet".to_string(),
                    owner_name: "api-7d9f8b6c5".to_string(),
                }],
            }),
            exec: None,
        };
        let json = serde_json::to_string(&request).unwrap_or_default();
        assert!(json.contains(r#""consequence":"recreated""#), "{json}");
        for gone in ["expected", "short_name", "ambiguous"] {
            assert!(!json.contains(&format!("\"{gone}\"")), "{gone}: {json}");
        }
        assert_eq!(
            serde_json::from_str::<ConfirmationRequest>(&json).ok(),
            Some(request.clone())
        );
        // The confirmation is the request number alone: the button of the popup.
        let confirm = CommandMessage {
            generation: Generation::default(),
            body: Command::ConfirmProtectedAction { request: 4 },
        };
        let json = serde_json::to_string(&confirm).unwrap_or_default();
        assert!(
            json.contains(r#""command":"confirm_protected_action""#),
            "{json}"
        );
        assert!(!json.contains("typed"), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(confirm)
        );
        let exec = ConfirmationRequest {
            action: ProtectedAction::Exec {
                pod: pod.clone(),
                container: "app".to_string(),
                shell: crate::protected::ExecShellChoice::Sh,
                language: "fr".to_string(),
            },
            delete: None,
            ..request
        };
        let json = serde_json::to_string(&exec).unwrap_or_default();
        assert!(!json.contains("\"delete\""), "{json}");
        assert_eq!(
            serde_json::from_str::<ConfirmationRequest>(&json).ok(),
            Some(exec)
        );
    }

    #[test]
    fn create_messages_round_trip_and_the_text_stays_out_of_debug() {
        use crate::create::{CreateObject, CreateStep, DefaultedNamespace};

        let review = Command::ReviewCreate {
            draft: EditDraft::new("kind: Secret\n".to_string()),
        };
        assert!(!format!("{review:?}").contains("Secret"));
        for body in [
            review,
            Command::ConfirmCreate { request: 7 },
            Command::CancelCreate,
        ] {
            let command = CommandMessage {
                generation: Generation::default(),
                body,
            };
            let json = serde_json::to_string(&command).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<CommandMessage>(&json).ok(),
                Some(command),
                "{json}"
            );
        }
        let object = CreateObject {
            kind_name: "Deployment".to_string(),
            api_version: "apps/v1".to_string(),
            namespace: Some("payments".to_string()),
            name: "api".to_string(),
            generated: false,
            line: 1,
            unchecked: false,
        };
        let problem = CreateProblem {
            object: Some(object.clone()),
            line: Some(1),
            code: Code::CreateExists,
            params: Params::new(),
            causes: Vec::new(),
        };
        let report = CreateReport {
            request: 7,
            created: vec![object.clone()],
            stopped: Some(problem.clone()),
            not_sent: Vec::new(),
        };
        assert!(!report.is_complete());
        for body in [
            Event::CreateRejected {
                problems: vec![problem],
            },
            Event::CreateConfirmationRequired {
                confirmation: Box::new(CreateConfirmation {
                    request: 7,
                    context: "ctx".to_string(),
                    identity: "jane".to_string(),
                    objects: vec![object],
                    defaulted: Some(DefaultedNamespace {
                        namespace: "payments".to_string(),
                        objects: 1,
                    }),
                }),
            },
            Event::CreateProgressed {
                progress: CreateProgress {
                    step: CreateStep::Check,
                    done: 1,
                    total: 2,
                },
            },
            Event::CreateFinished {
                report: Box::new(report),
            },
        ] {
            let event = EventMessage {
                generation: Generation::default(),
                body,
            };
            let json = serde_json::to_string(&event).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<EventMessage>(&json).ok(),
                Some(event),
                "{json}"
            );
        }
    }

    #[test]
    fn edit_messages_round_trip_and_the_draft_stays_out_of_debug() {
        use crate::edit::{EditChange, EditChangeKind, EditFacts};
        let deployment = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("apps", "deployments")),
            "payments",
            "api",
        );
        let review = CommandMessage {
            generation: Generation::default(),
            body: Command::ReviewEdit {
                object: deployment.clone(),
                draft: EditDraft::new("spec:\n  replicas: 5\n".to_string()),
            },
        };
        let json = serde_json::to_string(&review).unwrap_or_default();
        assert!(json.contains(r#""command":"review_edit""#), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(review.clone())
        );
        assert!(!format!("{review:?}").contains("replicas"));
        let request = ConfirmationRequest {
            request: 9,
            context: "kind-lab".to_string(),
            namespace: Some("payments".to_string()),
            object: deployment.clone(),
            action: ProtectedAction::Edit {
                object: deployment.clone(),
            },
            identity: "admin".to_string(),
            delete: None,
            write: None,
            edit: Some(EditFacts {
                kind_name: "Deployment".to_string(),
                uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
                resource_version: "4711".to_string(),
                changes: vec![EditChange {
                    path: "spec.replicas".to_string(),
                    kind: EditChangeKind::Changed,
                    before: Some("3".to_string()),
                    after: Some("5".to_string()),
                    masked: false,
                }],
                more: 0,
            }),
            exec: None,
        };
        let json = serde_json::to_string(&request).unwrap_or_default();
        assert!(json.contains(r#""action":"edit""#), "{json}");
        assert!(!json.contains("\"delete\""), "{json}");
        assert!(!json.contains("\"write\""), "{json}");
        assert_eq!(
            serde_json::from_str::<ConfirmationRequest>(&json).ok(),
            Some(request.clone())
        );
        // The popup of a scale: the replicas now and the notes.
        use crate::protected::{WriteFacts, WriteNote};
        let scale = ConfirmationRequest {
            action: ProtectedAction::Scale {
                object: deployment.clone(),
                replicas: 5,
            },
            edit: None,
            write: Some(WriteFacts {
                kind_name: "Deployment".to_string(),
                uid: "0b7c1d4e-0000-4000-8000-000000000002".to_string(),
                replicas: Some(3),
                job: None,
                sync: None,
                rollback: None,
                application: None,
                finalizer: None,
                rollout: None,
                policy: None,
                notes: vec![
                    WriteNote::Autoscaler {
                        name: "api".to_string(),
                    },
                    WriteNote::ArgoCd { application: None },
                ],
            }),
            ..request
        };
        let json = serde_json::to_string(&scale).unwrap_or_default();
        assert!(json.contains(r#""action":"scale""#), "{json}");
        assert!(json.contains(r#""note":"argo_cd""#), "{json}");
        assert!(!json.contains("\"edit\""), "{json}");
        assert_eq!(
            serde_json::from_str::<ConfirmationRequest>(&json).ok(),
            Some(scale)
        );
        for body in [
            Event::EditRejected {
                object: deployment.clone(),
                code: Code::EditInvalid,
                params: Params::new(),
                causes: vec![EditCause {
                    field: Some("spec.replicas".to_string()),
                    reason: Some("FieldValueInvalid".to_string()),
                    message: Some("must be greater than or equal to 0".to_string()),
                }],
            },
            Event::EditApplied {
                object: deployment.clone(),
                kind_name: "Deployment".to_string(),
            },
            Event::EditFailed {
                object: deployment.clone(),
                kind_name: "Deployment".to_string(),
                code: Code::EditConflict,
                params: Params::new(),
                causes: Vec::new(),
            },
            Event::WriteApplied {
                action: ProtectedAction::Scale {
                    object: deployment.clone(),
                    replicas: 5,
                },
                kind_name: "Deployment".to_string(),
                job: None,
            },
            Event::WriteApplied {
                action: ProtectedAction::Trigger {
                    object: ObjectKey::namespaced(
                        Kind::Resource(crate::ResourceId::of("batch", "cronjobs")),
                        "payments",
                        "backup",
                    ),
                },
                kind_name: "CronJob".to_string(),
                job: Some("backup-manual-tq6nvk".to_string()),
            },
            Event::WriteFailed {
                action: ProtectedAction::Restart {
                    object: deployment.clone(),
                },
                kind_name: "Deployment".to_string(),
                code: Code::RestartForbidden,
                params: Params::new(),
                causes: Vec::new(),
            },
        ] {
            let event = EventMessage {
                generation: Generation::default(),
                body,
            };
            let json = serde_json::to_string(&event).unwrap_or_default();
            assert_eq!(
                serde_json::from_str::<EventMessage>(&json).ok(),
                Some(event),
                "{json}"
            );
        }
    }

    #[test]
    fn detail_messages_round_trip() {
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let command = CommandMessage {
            generation: Generation::default(),
            body: Command::StartLogs {
                object: pod.clone(),
                container: "app".to_string(),
                previous: true,
                follow: true,
            },
        };
        let json = serde_json::to_string(&command).unwrap_or_default();
        assert!(json.contains(r#""command":"start_logs""#), "{json}");
        assert_eq!(
            serde_json::from_str::<CommandMessage>(&json).ok(),
            Some(command)
        );
        let event = EventMessage {
            generation: Generation::default(),
            body: Event::LogState {
                session: 3,
                target: LogTarget {
                    object: pod,
                    container: "app".to_string(),
                    previous: false,
                },
                state: LogState::Streaming,
            },
        };
        let json = serde_json::to_string(&event).unwrap_or_default();
        assert_eq!(
            serde_json::from_str::<EventMessage>(&json).ok(),
            Some(event)
        );
    }
}
