//! What live mode shows about the connection, as plain data: the sidebar foot
//! sentence (rule L3), the one banner slot (rules L5 and L6), the access lines of a
//! table (rule L6), the dialogs (rules L2 and L4) and their keys. Every word comes from
//! the catalog (rule L7). The Dioxus components of [`crate::ui`] draw these values.
//!
//! Nothing here runs a command, reads a Secret or writes anything (rule L8): the
//! commands to run are copyable text, and "Lancer dans un terminal" only asks the host
//! ([`kd_api::ConnectionCommand::RunLoginInTerminal`], no command text), which opens
//! the login command of aws, gcloud or az in the system terminal. "Ajouter un dossier…"
//! opens the folder panel of the system: the folder picked is searched for exec plugins
//! ([`crate::source::Source::add_plugin_folder`], then
//! [`kd_api::ConnectionCommand::AddPluginFolder`], the path only); a plugin found there
//! still asks for its approval before it runs. "Choisir un fichier…" opens the file
//! panel of "Ouvrir un fichier kubeconfig…", then the context picker: nothing is sent
//! before a pick. "Choisir…" of the namespace cap line opens the popover of the
//! namespace token. The buttons of v0.1 whose feature does not exist yet ("Supprimer ce
//! cache") are drawn disabled.
//!
//! Text from the cluster, the kubeconfig or a plugin (names, paths, stderr lines, the
//! URL and the device code) goes through [`display_safe`] before it is shown.

use kd_api::catalog::{connection_state_key, identity_key};
use kd_api::codes::param;
use kd_api::connection::{
    AccessLimit, AccessLimitReason, ConnectionFailure, ConnectionState, IdentityStatus,
    PluginApprovalRequest,
};
use kd_api::issues::{IssueList, IssueSource};
use kd_api::view::{SectionFreshness, TableSnapshot};
use kd_api::{Code, ConnectionCommand, Freshness, Kind, ObjectKey, Params, UnixMillis};
use kd_catalog::{Catalog, Locale, keys};
use kd_shell::{ContextEntry, HostPhase};

use crate::keys::{KeyInput, KeyName};
use crate::source::{Frame, HostData};
use crate::state::UiState;
use crate::text::display_safe;

/// The id of the copyable command of the banner.
pub const BANNER_COMMAND_ID: &str = "kd-banner-command";

/// The id of the copyable command of the access line `index`.
pub fn access_command_id(index: usize) -> String {
    format!("kd-access-command-{index}")
}

/// How the banner and the connection dot look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Something is in progress (a device code to type).
    Info,
    /// The data may not be what it seems (identity, store).
    Warning,
    /// The connection failed.
    Critical,
}

impl Tone {
    /// The CSS class of the tone.
    pub fn class(self) -> &'static str {
        match self {
            Tone::Info => "info",
            Tone::Warning => "warning",
            Tone::Critical => "critical",
        }
    }
}

/// What a banner button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerAction {
    /// "Réessayer" ([`kd_api::ConnectionCommand::Retry`]).
    Retry,
    /// "Annuler" ([`kd_api::ConnectionCommand::Cancel`]).
    Cancel,
    /// "Copier la commande": copies the command of the banner.
    CopyCommand,
    /// "Lancer dans un terminal"
    /// ([`kd_api::ConnectionCommand::RunLoginInTerminal`]): the host opens the login
    /// command of the failure in the system terminal. Shown only for a failure that
    /// offers it ([`ConnectionFailure::login_in_terminal`]: aws, gcloud or az).
    RunInTerminal,
    /// "Ajouter un dossier…" (a plugin not found): the folder panel of the system; the
    /// folder picked is searched for exec plugins after the `PATH` and the `extra_path`
    /// of the settings, remembered in `preferences.toml`, and the host told
    /// ([`crate::source::Source::add_plugin_folder`]): it tries again at once. A plugin
    /// found there still asks for its approval (rule L4). Touches no cluster.
    AddFolder,
    /// "Choisir un fichier…" (a kubeconfig not found or invalid, no context): the file
    /// panel of "Ouvrir un fichier kubeconfig…"; the file picked is opened in the app
    /// ([`crate::source::Source::add_kubeconfig_file`]: read alone, remembered in
    /// `preferences.toml`), then the context picker opens on its first context, or with
    /// the refusal of the file under its box ([`crate::ui::banner::file_chosen`]). No
    /// command goes to the host: a pick starts a new host, the context of the failure
    /// included ([`Frame::kubeconfig_unread`]). Touches no cluster before a pick.
    ChooseFile,
    /// "Supprimer ce cache": disabled, the app writes no cache.
    DeleteCache,
}

/// One button of the banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerButton {
    /// The label.
    pub label: String,
    /// What it does.
    pub action: BannerAction,
    /// Whether it can be pressed.
    pub enabled: bool,
}

/// A line with one mono part: "Commande à relancer : `aws sso login`", "Code :
/// `WDJB-MJHT`".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonoLine {
    /// The text before the mono part.
    pub before: String,
    /// The mono part (a command, a device code).
    pub mono: String,
    /// The text after the mono part, if the template has one.
    pub after: String,
}

impl MonoLine {
    /// The line of `key` with its `placeholder` as the mono part.
    fn of(catalog: &Catalog, key: &str, placeholder: &str, value: &str) -> MonoLine {
        let parts = catalog.text_parts(key, placeholder, &display_safe(value));
        MonoLine {
            before: parts.before,
            mono: parts.mono,
            after: parts.after,
        }
    }
}

/// The one banner slot, by priority: auth and identity first, then the store, then
/// "slowed by the API".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    /// The look.
    pub tone: Tone,
    /// What happened, with its values.
    pub title: String,
    /// The cause or the action to take.
    pub detail: Option<String>,
    /// The device code line ("Code : WDJB-MJHT"), the code shown large.
    pub device_code: Option<MonoLine>,
    /// The URL the plugin printed and its label ("Ouvrir <url>").
    pub url: Option<(String, String)>,
    /// The command to run again, copyable.
    pub command: Option<MonoLine>,
    /// The install hint of a plugin that is not found.
    pub hint: Option<String>,
    /// "Sortie du plugin" and the last stderr lines of the plugin.
    pub output: Option<(String, Vec<String>)>,
    /// The buttons, in order.
    pub buttons: Vec<BannerButton>,
    /// "Ouvert dans Terminal", next to the buttons once the host opened the login
    /// command in a terminal.
    pub note: Option<String>,
    /// The code of the failure, shown on the last line.
    pub code: Option<Code>,
}

impl Banner {
    /// One sentence, without a button.
    pub fn said(title: String) -> Banner {
        Banner {
            tone: Tone::Info,
            title,
            detail: None,
            device_code: None,
            url: None,
            command: None,
            hint: None,
            output: None,
            buttons: Vec::new(),
            note: None,
            code: None,
        }
    }
}

/// The banner of `state` for the cluster `context` the page "Compare" reads beside the open
/// one: the login it waits for, why it failed, else its sentence.
pub fn state_banner(
    catalog: &Catalog,
    state: &ConnectionState,
    context: &str,
    now: UnixMillis,
) -> Banner {
    match state {
        ConnectionState::Interactive {
            url,
            device_code,
            stderr_tail,
            ..
        } => interactive_banner(
            catalog,
            state,
            context,
            url.as_deref(),
            device_code.as_deref(),
            stderr_tail,
        ),
        ConnectionState::Failed { failure } => failure_banner(catalog, failure, state, None, now),
        state => Banner::said(state_sentence(catalog, state, context)),
    }
}

/// What the click on a banner button sends to the host, if anything: "Réessayer",
/// "Annuler", and "Lancer dans un terminal" with the language of the UI (the lines
/// its script prints). No command text ever goes to the host. "Ajouter un dossier…"
/// sends nothing here: its command goes once a folder is picked
/// ([`crate::source::Source::add_plugin_folder`]). "Choisir un fichier…" sends none:
/// the file is opened in the app, then the context picker opens.
pub fn banner_command(action: BannerAction, language: Locale) -> Option<ConnectionCommand> {
    match action {
        BannerAction::Retry => Some(ConnectionCommand::Retry),
        BannerAction::Cancel => Some(ConnectionCommand::Cancel),
        BannerAction::RunInTerminal => Some(ConnectionCommand::RunLoginInTerminal {
            language: language.code().to_string(),
        }),
        BannerAction::CopyCommand
        | BannerAction::AddFolder
        | BannerAction::ChooseFile
        | BannerAction::DeleteCache => None,
    }
}

/// The mark before the connection sentence of the sidebar foot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indicator {
    /// A sync icon: starting, waiting for an approval, connecting, interactive.
    Progress,
    /// A green dot: connected.
    Connected,
    /// A red dot: the connection failed, or the host stopped.
    Failed,
    /// A grey dot: offline.
    Offline,
}

impl Indicator {
    /// The CSS class of the dot (the progress mark is an icon).
    pub fn class(self) -> &'static str {
        match self {
            Indicator::Progress => "sync",
            Indicator::Connected => "dot",
            Indicator::Failed => "dot stopped",
            Indicator::Offline => "dot offline",
        }
    }
}

/// The identity once connected: the confirmed user (mono), or "identité non
/// confirmée".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityLine {
    /// The text.
    pub text: String,
    /// It is a user name (mono).
    pub user: bool,
}

/// The connection part of the sidebar foot (rule L3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    /// "Connexion à prod-eu-west… (aws)", "Connecté à prod-eu-west".
    pub text: String,
    /// The mark before the text.
    pub indicator: Indicator,
    /// "Annuler", when a plugin runs or waits (during the approval it refuses).
    pub cancel: Option<String>,
    /// The identity, once connected.
    pub identity: Option<IdentityLine>,
}

/// The live part of the main bar (rule L3): "live · HH:MM" once connected, else "Hors
/// ligne · cache local", and the permanent badge of a context that does not verify TLS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarStatus {
    /// "live · 09:10" or "Hors ligne · cache local".
    pub text: String,
    /// Connected (green dot), else a grey dot.
    pub connected: bool,
    /// "TLS non vérifié" (the context sets `insecure-skip-tls-verify`).
    pub tls_badge: Option<String>,
}

/// One access line above a table ("Vue limitée à N namespaces (droits)" in the table
/// head, the namespace cap line).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessLine {
    /// "Vue limitée à 3 namespaces (droits)", "50 namespaces sur 83 (plafond)".
    pub text: String,
    /// The refusal: verb, resource, namespace and user.
    pub detail: Option<String>,
    /// The `kubectl auth can-i` command to copy.
    pub command: Option<String>,
    /// "à demander à un admin".
    pub note: Option<String>,
    /// "Choisir…" (the namespaces of the cap): opens the popover of the namespace token;
    /// the namespaces picked there are watched first.
    pub choose: Option<String>,
    /// The type cannot be read at all.
    pub unreadable: bool,
}

/// A dialog over the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    /// "Lancer le plugin d'authentification ?" (rule L4).
    Approval(PluginApprovalRequest),
    /// Another context was picked while a dialog, a chain or a changed draft was open.
    ConfirmSwitch(String),
    /// "Abandonner les modifications ?": a change would leave the changed draft of the
    /// editor of this object ([`crate::edit::hold_leave`]).
    LeaveEdit(ObjectKey),
    /// "Quit Kubetaro?": a shell still runs ([`crate::shell_panel::ask_quit`]).
    Quit,
}

/// The context of `name` in the list.
pub fn context_named<'a>(contexts: &'a [ContextEntry], name: &str) -> Option<&'a ContextEntry> {
    contexts.iter().find(|context| context.name == name)
}

/// The dialog to show, if any: a switch to confirm comes over a pending approval, and
/// the open context picker over both.
pub fn modal(ui: &UiState, frame: &Frame) -> Option<Modal> {
    if ui.shells.quitting.is_some() {
        return Some(Modal::Quit);
    }
    if let Some(name) = &ui.live.confirm_switch {
        return Some(Modal::ConfirmSwitch(name.clone()));
    }
    if let Some(object) = crate::edit::leaving(ui) {
        return Some(Modal::LeaveEdit(object.clone()));
    }
    // The context switcher stays usable over a pending approval: the user may pick
    // another context instead (then confirmed). The open picker comes first.
    if ui.picker.open {
        return None;
    }
    // The page "Compare" asks the same question for the plugin of the other cluster.
    approval_to_show(ui, frame)
        .or_else(|| crate::compare::approval(ui).cloned())
        // And the page "All my clusters", one cluster after the other.
        .or_else(|| crate::clusters::approval(ui).cloned())
        .map(Modal::Approval)
}

/// The approval request the dialog shows: the host waits for it and the user has not
/// answered it yet.
pub fn approval_to_show(ui: &UiState, frame: &Frame) -> Option<PluginApprovalRequest> {
    let request = frame.status.connection.approval.as_ref()?;
    if ui.live.answered_approval.as_deref() == Some(request.fingerprint.as_str()) {
        return None;
    }
    Some(request.clone())
}

/// Forgets the answer of the approval dialog once the host has taken it into account:
/// the frame no longer carries a request of the answered fingerprint (no request, or
/// one of another fingerprint). While it still does, the answer stays and the dialog
/// stays closed ([`approval_to_show`]). So the next ask of the host shows the dialog
/// again, even with the same fingerprint: after "Réessayer" (also when an approval
/// could not be saved, since the host then fails with `auth.plugin_not_approved`).
/// Run on every frame (the frame reconcile of [`crate::ui`]).
pub fn forget_answered_approval(ui: &mut UiState, frame: &Frame) {
    let asked = frame
        .status
        .connection
        .approval
        .as_ref()
        .map(|request| request.fingerprint.as_str());
    if ui.live.answered_approval.as_deref() != asked {
        ui.live.answered_approval = None;
    }
}

/// What a key does while a dialog is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalKey {
    /// Escape on the approval dialog: the plugin does not run.
    Reject(String),
    /// Escape on the switch confirmation: stay on the context shown.
    KeepContext,
    /// Enter on the switch confirmation: open the context.
    Open(String),
    /// Escape on "Abandonner les modifications ?": the draft stays
    /// ([`crate::edit::keep_editing`]).
    KeepEditing,
    /// Escape on "Quit Kubetaro?": the app stays ([`crate::shell_panel::stay`]).
    Stay,
    /// Enter on the approval dialog: nothing, so that a plugin never runs on a stray
    /// key ("Approuver" is a click only).
    Hold,
    /// Any other key: the dialog keeps it (its buttons take Tab and Space), and the
    /// window shortcuts are off.
    Pass,
}

/// The key `input` while `modal` is open.
pub fn modal_key(modal: &Modal, input: &KeyInput) -> ModalKey {
    match (modal, &input.key) {
        (Modal::Approval(request), KeyName::Escape) => {
            ModalKey::Reject(request.fingerprint.clone())
        }
        (Modal::Approval(_), KeyName::Enter) => ModalKey::Hold,
        (Modal::ConfirmSwitch(_), KeyName::Escape) => ModalKey::KeepContext,
        (Modal::ConfirmSwitch(name), KeyName::Enter) => ModalKey::Open(name.clone()),
        (Modal::LeaveEdit(_), KeyName::Escape) => ModalKey::KeepEditing,
        (Modal::Quit, KeyName::Escape) => ModalKey::Stay,
        _ => ModalKey::Pass,
    }
}

/// What picking a context in the picker does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextChoice {
    /// Nothing: the current context, or one whose auth is not supported.
    Stay,
    /// Open this context now.
    Switch(String),
    /// Ask first ([`UiState::live`] `confirm_switch` is set).
    Confirm(String),
}

/// Picks `context` in the picker (Enter or a click): closes the picker, then opens the
/// context, or asks first when a dialog is open, a chain is shown, the editor of the
/// YAML tab holds a changed draft or a shell runs (the confirmation says what is lost).
pub fn choose_context(
    ui: &mut UiState,
    context: Option<&ContextEntry>,
    dialog_open: bool,
) -> ContextChoice {
    let Some(context) = context else {
        return ContextChoice::Stay;
    };
    if context.current || !context.auth.is_supported() {
        return ContextChoice::Stay;
    }
    if dialog_open || ui.chain_shown() || crate::edit::changed(ui) || ui.shells.running() > 0 {
        ui.live.confirm_switch = Some(context.name.clone());
        return ContextChoice::Confirm(context.name.clone());
    }
    ContextChoice::Switch(context.name.clone())
}

/// The connection part of the sidebar foot.
pub fn status_line(catalog: &Catalog, frame: &Frame) -> StatusLine {
    let connection = &frame.status.connection;
    let context = display_safe(frame.context_name().unwrap_or_default()).into_owned();
    if frame.status.phase == HostPhase::Stopped {
        return StatusLine {
            text: catalog.text(keys::HOST_ERROR_STOPPED),
            indicator: Indicator::Failed,
            cancel: None,
            identity: None,
        };
    }
    let shown = connection.shown_state();
    let indicator = match shown {
        ConnectionState::Connected => Indicator::Connected,
        ConnectionState::Failed { .. } => Indicator::Failed,
        ConnectionState::Offline => Indicator::Offline,
        ConnectionState::Starting
        | ConnectionState::AwaitingApproval { .. }
        | ConnectionState::Connecting { .. }
        | ConnectionState::Interactive { .. } => Indicator::Progress,
    };
    let cancel = shown
        .can_cancel()
        .then(|| catalog.text(keys::ACTION_CANCEL));
    let identity = (*shown == ConnectionState::Connected).then(|| IdentityLine {
        text: identity_text(catalog, &connection.identity),
        user: connection.identity.is_confirmed(),
    });
    StatusLine {
        text: state_sentence(catalog, shown, &context),
        indicator,
        cancel,
        identity,
    }
}

/// The live part of the main bar: "live · HH:MM" (the time of the frame) once
/// connected.
pub fn bar_status(catalog: &Catalog, frame: &Frame) -> BarStatus {
    let connection = &frame.status.connection;
    let connected = *connection.shown_state() == ConnectionState::Connected;
    let text = if connected {
        catalog.text_with(keys::CHAIN_LIVE_AT, &[("time", &catalog.time(frame.now))])
    } else {
        catalog.text(connection_state_key(&ConnectionState::Offline))
    };
    let tls_badge = connection.tls_verification_disabled.then(|| {
        let context = display_safe(frame.context_name().unwrap_or_default()).into_owned();
        let mut params = Params::new();
        params.insert(param::CONTEXT.to_string(), context);
        catalog.label(Code::AuthTlsVerificationDisabled, &params, frame.now)
    });
    BarStatus {
        text,
        connected,
        tls_badge,
    }
}

/// The sentence of a connection state, with every value it may name.
pub fn state_sentence(catalog: &Catalog, state: &ConnectionState, context: &str) -> String {
    let key = connection_state_key(state);
    let (plugin, url, code) = match state {
        ConnectionState::AwaitingApproval { plugin } => (Some(plugin.as_str()), None, None),
        ConnectionState::Connecting { plugin, .. } => (plugin.as_deref(), None, None),
        ConnectionState::Interactive {
            plugin,
            url,
            device_code,
            ..
        } => (
            Some(plugin.as_str()),
            url.as_deref(),
            device_code.as_deref(),
        ),
        _ => (None, None, None),
    };
    let plugin = display_safe(plugin.unwrap_or_default()).into_owned();
    let url = display_safe(url.unwrap_or_default()).into_owned();
    let code = display_safe(code.unwrap_or_default()).into_owned();
    catalog.text_with(
        key,
        &[
            ("context", context),
            ("plugin", &plugin),
            ("url", &url),
            ("code", &code),
        ],
    )
}

/// "alice@example.com", or "identité non confirmée".
pub fn identity_text(catalog: &Catalog, identity: &IdentityStatus) -> String {
    let user = display_safe(identity.user().unwrap_or_default()).into_owned();
    catalog.text_with(identity_key(identity), &[("user", &user)])
}

/// The banner of the frame, by priority: the connection (device code, failure) and the
/// identity, then the store, then "Ralenti par l'API (429)", then a restart after a
/// core panic ("Le moteur a redémarré · rapport : …", or the app stays offline).
pub fn banner(catalog: &Catalog, frame: &Frame, data: &HostData) -> Option<Banner> {
    let connection = &frame.status.connection;
    let context = display_safe(frame.context_name().unwrap_or_default()).into_owned();
    match &connection.state {
        ConnectionState::Interactive {
            url,
            device_code,
            stderr_tail,
            ..
        } => {
            return Some(interactive_banner(
                catalog,
                &connection.state,
                &context,
                url.as_deref(),
                device_code.as_deref(),
                stderr_tail,
            ));
        }
        ConnectionState::Failed { failure } => {
            return Some(failure_banner(
                catalog,
                failure,
                &connection.state,
                data.login_opened.as_deref(),
                frame.now,
            ));
        }
        _ => {}
    }
    if let Some(identity) = identity_banner(catalog, frame, &context) {
        return Some(identity);
    }
    if let Some((code, params)) = data
        .notices
        .iter()
        .rev()
        .find(|(code, _)| code.family() == kd_api::codes::CodeFamily::Store)
    {
        return Some(notice_banner(
            catalog,
            *code,
            params,
            Tone::Warning,
            frame.now,
        ));
    }
    let throttled = frame.status.errors.iter().rev().find(|error| {
        error.code == Code::WatchThrottled && frame.now - error.at < THROTTLED_BANNER_MILLIS
    });
    let Some(throttled) = throttled else {
        return restart_banner(catalog, frame, data);
    };
    let mut params = Params::new();
    if let Some(kind) = throttled.kind {
        params.insert(param::KIND.to_string(), kind.as_str().to_string());
    }
    if let Some(namespace) = &throttled.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    Some(notice_banner(
        catalog,
        Code::WatchThrottled,
        &params,
        Tone::Warning,
        frame.now,
    ))
}

/// "Le moteur a redémarré · rapport : …" after a relaunch, or "… l'app reste hors
/// ligne" after too many: last, since it stays for the whole session and the store and
/// 429 banners say what to do now.
fn restart_banner(catalog: &Catalog, frame: &Frame, data: &HostData) -> Option<Banner> {
    let (code, params) = data.notices.iter().rev().find(|(code, _)| {
        matches!(
            code,
            Code::GenericEngineRestarted | Code::GenericEngineOffline
        )
    })?;
    let tone = if *code == Code::GenericEngineOffline {
        Tone::Critical
    } else {
        Tone::Warning
    };
    Some(notice_banner(catalog, *code, params, tone, frame.now))
}

/// How long "Ralenti par l'API (429)" stays after the last 429 (rule L6).
pub const THROTTLED_BANNER_MILLIS: i64 = 60_000;

/// How many plugin stderr lines the banner shows (rule L5).
pub const PLUGIN_OUTPUT_LINES: usize = 4;

/// The device code and the URL, live, with "Annuler" (rule L5).
fn interactive_banner(
    catalog: &Catalog,
    state: &ConnectionState,
    context: &str,
    url: Option<&str>,
    device_code: Option<&str>,
    stderr_tail: &[String],
) -> Banner {
    let device_code =
        device_code.map(|code| MonoLine::of(catalog, keys::CONNECTION_DEVICE_CODE, "code", code));
    let url = url.map(|url| {
        let url = display_safe(url).into_owned();
        let label = catalog.text_with(keys::CONNECTION_OPEN_URL, &[("url", &url)]);
        (url, label)
    });
    Banner {
        tone: Tone::Info,
        title: state_sentence(catalog, state, context),
        detail: None,
        device_code,
        url,
        command: None,
        hint: None,
        output: plugin_output(catalog, stderr_tail),
        buttons: vec![BannerButton {
            label: catalog.text(keys::ACTION_CANCEL),
            action: BannerAction::Cancel,
            enabled: true,
        }],
        note: None,
        code: None,
    }
}

/// A failed connection: what failed, the cause and the action, the re-login command,
/// the install hint, the plugin output and "Réessayer"; "Lancer dans un terminal" for a
/// failure that offers it, with "Ouvert dans <terminal>" once `opened` (the host opened
/// the login command in that terminal).
fn failure_banner(
    catalog: &Catalog,
    failure: &ConnectionFailure,
    state: &ConnectionState,
    opened: Option<&str>,
    now: UnixMillis,
) -> Banner {
    let params = &failure.params;
    let title = if failure.code == Code::AuthPluginNotApproved {
        let plugin = display_safe(
            params
                .get(param::PLUGIN)
                .map(String::as_str)
                .unwrap_or_default(),
        )
        .into_owned();
        catalog.text_with(keys::CONNECTION_PLUGIN_REJECTED, &[("plugin", &plugin)])
    } else {
        display_safe(&catalog.message(failure.code, params, now)).into_owned()
    };
    let detail = catalog
        .action(failure.code, params, now)
        .map(|action| display_safe(&action).into_owned());
    let command = failure
        .relogin_command
        .as_deref()
        .map(|command| MonoLine::of(catalog, keys::RELOGIN_COMMAND, "command", command));
    let hint = failure.install_hint.as_deref().map(|hint| {
        let hint = display_safe(hint).into_owned();
        catalog.text_with(keys::CONNECTION_INSTALL_HINT, &[("hint", &hint)])
    });
    let mut buttons = Vec::new();
    if state.can_retry() {
        buttons.push(BannerButton {
            label: catalog.text(keys::ACTION_RETRY),
            action: BannerAction::Retry,
            enabled: true,
        });
    }
    if command.is_some() {
        buttons.push(BannerButton {
            label: catalog.text(keys::ACTION_COPY_COMMAND),
            action: BannerAction::CopyCommand,
            enabled: true,
        });
    }
    let terminal = offers_login_in_terminal(failure);
    if terminal {
        buttons.push(BannerButton {
            label: catalog.text(keys::ACTION_RUN_IN_TERMINAL),
            action: BannerAction::RunInTerminal,
            enabled: true,
        });
    }
    // "Ajouter un dossier…" for a plugin not found, "Choisir un fichier…" for a
    // kubeconfig the host could not read.
    let folder_or_file = match failure.code {
        Code::AuthPluginNotFound => Some((keys::ACTION_ADD_FOLDER, BannerAction::AddFolder)),
        code if kubeconfig_failure(code) => {
            Some((keys::ACTION_CHOOSE_FILE, BannerAction::ChooseFile))
        }
        _ => None,
    };
    if let Some((key, action)) = folder_or_file {
        buttons.push(BannerButton {
            label: catalog.text(key),
            action,
            enabled: true,
        });
    }
    let note = opened.filter(|_| terminal).map(|terminal| {
        let terminal = display_safe(terminal).into_owned();
        catalog.text_with(keys::LOGIN_OPENED, &[("terminal", &terminal)])
    });
    Banner {
        tone: Tone::Critical,
        title,
        detail,
        device_code: None,
        url: None,
        command,
        hint,
        output: plugin_output(catalog, &failure.stderr_tail),
        buttons,
        note,
        code: Some(failure.code),
    }
}

/// Whether `code` is a failure of the kubeconfig itself, met before any context could
/// be resolved: not found, invalid, or naming no context. Its banner offers "Choisir un
/// fichier…", and its host never opened its context ([`Frame::kubeconfig_unread`]).
pub fn kubeconfig_failure(code: Code) -> bool {
    matches!(
        code,
        Code::AuthKubeconfigNotFound | Code::AuthKubeconfigInvalid | Code::AuthNoContext
    )
}

/// Whether the banner of `failure` offers "Lancer dans un terminal": the host says its
/// re-login command is a login command it knows (aws, gcloud, az; never the bare name
/// of another plugin), for expired credentials, a plugin that needs a terminal or that
/// timed out.
pub fn offers_login_in_terminal(failure: &ConnectionFailure) -> bool {
    failure.login_in_terminal
        && failure.relogin_command.is_some()
        && matches!(
            failure.code,
            Code::AuthCredentialsExpired | Code::AuthPluginNeedsTty | Code::AuthPluginTimeout
        )
}

/// The identity banner: a cache of another identity was hidden ("Supprimer ce cache",
/// disabled), or the identity stays unconfirmed once connected.
fn identity_banner(catalog: &Catalog, frame: &Frame, context: &str) -> Option<Banner> {
    let connection = &frame.status.connection;
    let (buttons, detail) = match &connection.identity {
        IdentityStatus::Different { user, .. } => {
            let mut params = Params::new();
            params.insert(param::USER.to_string(), user.clone());
            params.insert(param::CONTEXT.to_string(), context.to_string());
            let detail = catalog
                .action(Code::AuthIdentityChanged, &params, frame.now)
                .map(|action| display_safe(&action).into_owned());
            let delete = BannerButton {
                label: catalog.text(keys::ACTION_DELETE_CACHE),
                action: BannerAction::DeleteCache,
                enabled: false,
            };
            (vec![delete], detail)
        }
        IdentityStatus::Unconfirmed | IdentityStatus::Unavailable
            if connection.state == ConnectionState::Connected =>
        {
            (Vec::new(), None)
        }
        _ => return None,
    };
    Some(Banner {
        tone: Tone::Warning,
        title: identity_text(catalog, &connection.identity),
        detail,
        device_code: None,
        url: None,
        command: None,
        hint: None,
        output: None,
        buttons,
        note: None,
        code: None,
    })
}

/// A banner for a notice (store, throttling).
fn notice_banner(
    catalog: &Catalog,
    code: Code,
    params: &Params,
    tone: Tone,
    now: UnixMillis,
) -> Banner {
    Banner {
        tone,
        title: display_safe(&catalog.message(code, params, now)).into_owned(),
        detail: catalog
            .action(code, params, now)
            .map(|action| display_safe(&action).into_owned()),
        device_code: None,
        url: None,
        command: None,
        hint: None,
        output: None,
        buttons: Vec::new(),
        note: None,
        code: Some(code),
    }
}

/// "Sortie du plugin" and the sanitized stderr lines, if there are any.
fn plugin_output(catalog: &Catalog, lines: &[String]) -> Option<(String, Vec<String>)> {
    if lines.is_empty() {
        return None;
    }
    let skipped = lines.len().saturating_sub(PLUGIN_OUTPUT_LINES);
    let lines = lines
        .iter()
        .skip(skipped)
        .map(|line| display_safe(line).into_owned())
        .collect();
    Some((catalog.text(keys::CONNECTION_PLUGIN_OUTPUT), lines))
}

/// The kinds whose access lines a table shows: the Pods table its Pods; the ESO view
/// what its ExternalSecrets and chains read (rule L6).
pub fn access_kinds(table: kd_api::view::TableId) -> &'static [Kind] {
    match table {
        kd_api::view::TableId::Pods => &[Kind::Pod],
        kd_api::view::TableId::ExternalSecrets => &[
            Kind::ExternalSecret,
            Kind::SecretStore,
            Kind::ClusterSecretStore,
            Kind::Secret,
        ],
        // The generic table shows its own "Vue limitée" line (its status).
        kd_api::view::TableId::Resources => &[],
    }
}

/// Whether nothing of `kind` could be read: refused in every namespace, or failed from the start
/// ([`failed_source`]), and no row in its `table` from before. What the cluster holds is not
/// known, not even that it is empty (as [`kd_api::resources::KindView::unread`]).
pub fn unread<R: Clone>(
    frame: &Frame,
    issues: Option<&IssueList>,
    kind: Kind,
    table: &TableSnapshot<R>,
) -> bool {
    let is_refused = |limit: &AccessLimit| {
        limit.kind == kind && matches!(limit.reason, AccessLimitReason::Unreadable { .. })
    };
    table.unfiltered_count == 0
        && (frame.status.connection.limits.iter().any(is_refused)
            || failed_source(issues, kind, table).is_some())
}

/// The source of `kind` when every list of it has answered and none was read, one of them for
/// another reason than a missing right: it is asked for again, and its `table` holds nothing.
pub fn failed_source<R: Clone>(
    issues: Option<&IssueList>,
    kind: Kind,
    table: &TableSnapshot<R>,
) -> Option<IssueSource> {
    let source = match kind {
        Kind::Pod => IssueSource::Pods,
        Kind::ExternalSecret => IssueSource::ExternalSecrets,
        _ => return None,
    };
    let is_unread = |section: &SectionFreshness| {
        matches!(
            section.freshness,
            Freshness::Untracked | Freshness::Forbidden { .. }
        )
    };
    let has_failed = issues.is_some_and(|issues| {
        issues.failed.contains(&source) && !issues.unanswered.contains(&source)
    });
    (has_failed && table.unfiltered_count == 0 && table.sections.iter().all(is_unread))
        .then_some(source)
}

/// The access lines of a table showing `kinds`: read in fewer namespaces (rights,
/// cap), or not at all.
pub fn access_lines(catalog: &Catalog, frame: &Frame, kinds: &[Kind]) -> Vec<AccessLine> {
    frame
        .status
        .connection
        .limits
        .iter()
        .filter(|limit| kinds.contains(&limit.kind))
        .map(|limit| access_line(catalog, &limit.reason, frame.now))
        .collect()
}

/// One access line.
fn access_line(catalog: &Catalog, reason: &AccessLimitReason, now: UnixMillis) -> AccessLine {
    // The singular or plural form of the line ("1 namespace", "3 namespaces").
    let text = catalog.access_limit(reason);
    let refusal = |code: Code, params: &Params, can_i: &Option<String>| {
        (
            Some(display_safe(&catalog.message(code, params, now)).into_owned()),
            can_i
                .as_deref()
                .map(|command| display_safe(command).into_owned()),
            can_i.as_ref().map(|_| catalog.text(keys::ACCESS_ASK_ADMIN)),
        )
    };
    match reason {
        AccessLimitReason::Rights {
            code,
            params,
            can_i,
            ..
        } => {
            let (detail, command, note) = refusal(*code, params, can_i);
            AccessLine {
                text,
                detail,
                command,
                note,
                choose: None,
                unreadable: false,
            }
        }
        AccessLimitReason::Unreadable {
            code,
            params,
            can_i,
        } => {
            let (detail, command, note) = refusal(*code, params, can_i);
            AccessLine {
                text,
                detail,
                command,
                note,
                choose: None,
                unreadable: true,
            }
        }
        AccessLimitReason::NamespaceCap { .. } => AccessLine {
            text,
            detail: None,
            command: None,
            note: None,
            choose: Some(catalog.text(keys::ACCESS_CHOOSE_NAMESPACES)),
            unreadable: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use crate::source::Source;
    use kd_api::connection::{AccessLimit, ConnectionStatus};

    fn frame_with(connection: ConnectionStatus) -> Frame {
        let mut fixture = fixture::screen_two();
        fixture.status.connection = connection;
        Source::fixture(fixture).frame()
    }

    fn connected(identity: IdentityStatus) -> ConnectionStatus {
        ConnectionStatus {
            context: Some("prod-eu-west".to_string()),
            state: ConnectionState::Connected,
            identity,
            ..ConnectionStatus::default()
        }
    }

    fn failed(code: Code, params: &[(&str, &str)]) -> ConnectionStatus {
        let params = params
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        ConnectionStatus {
            context: Some("prod-eu-west".to_string()),
            state: ConnectionState::Failed {
                failure: ConnectionFailure::new(code, params),
            },
            ..ConnectionStatus::default()
        }
    }

    fn confirmed() -> IdentityStatus {
        IdentityStatus::Confirmed {
            user: "alice".to_string(),
            groups: Vec::new(),
        }
    }

    #[test]
    fn the_status_line_follows_the_connection() {
        let catalog = Catalog::french_utc();
        let mut status = connected(confirmed());
        status.state = ConnectionState::Connecting {
            plugin: Some("aws".to_string()),
            stderr_tail: Vec::new(),
        };
        let frame = frame_with(status.clone());
        let line = status_line(&catalog, &frame);
        assert_eq!(line.text, "Connexion à prod-eu-west… (aws)");
        assert_eq!(line.cancel.as_deref(), Some("Annuler"));
        assert_eq!(line.indicator, Indicator::Progress);
        assert_eq!(line.identity, None, "the identity shows once connected");
        let bar = bar_status(&catalog, &frame);
        assert_eq!(bar.text, "Hors ligne · cache local");
        assert!(!bar.connected);

        status.state = ConnectionState::Connected;
        status.tls_verification_disabled = true;
        let frame = frame_with(status);
        let line = status_line(&catalog, &frame);
        assert_eq!(line.text, "Connecté à prod-eu-west");
        assert_eq!(line.cancel, None);
        assert_eq!(line.indicator, Indicator::Connected);
        assert_eq!(
            line.identity,
            Some(IdentityLine {
                text: "alice".to_string(),
                user: true
            })
        );
        let bar = bar_status(&catalog, &frame);
        assert_eq!(bar.text, format!("live · {}", catalog.time(frame.now)));
        assert!(bar.connected);
        assert!(bar.tls_badge.is_some());

        // The session goes on, but none of its watches reaches the cluster.
        let mut status = connected(confirmed());
        status.unreachable = true;
        let frame = frame_with(status);
        let line = status_line(&catalog, &frame);
        assert_eq!(line.text, "Hors ligne · cache local");
        assert_eq!(line.indicator, Indicator::Offline);
        assert_eq!((line.cancel, line.identity), (None, None));
        let bar = bar_status(&catalog, &frame);
        assert_eq!(bar.text, "Hors ligne · cache local");
        assert!(!bar.connected);

        let line = status_line(&catalog, &frame_with(failed(Code::WatchUnreachable, &[])));
        assert_eq!(line.text, "Hors ligne · échec de connexion à prod-eu-west");
        assert_eq!(line.indicator, Indicator::Failed);
    }

    /// A failure with the re-login command `command`, offered in a terminal or not.
    fn relogin_failure(code: Code, command: &str, in_terminal: bool) -> ConnectionStatus {
        let mut status = failed(
            code,
            &[("plugin", "aws"), ("seconds", "30"), ("command", command)],
        );
        if let ConnectionState::Failed { failure } = &mut status.state {
            failure.relogin_command = Some(command.to_string());
            failure.login_in_terminal = in_terminal;
        }
        status
    }

    fn labels(banner: &Banner) -> Vec<(&str, bool)> {
        banner
            .buttons
            .iter()
            .map(|button| (button.label.as_str(), button.enabled))
            .collect()
    }

    #[test]
    fn a_plugin_timeout_offers_retry_and_the_terminal() {
        let catalog = Catalog::french_utc();
        let status = relogin_failure(Code::AuthPluginTimeout, "aws sso login", true);
        let banner = banner(&catalog, &frame_with(status), &HostData::default()).unwrap();
        assert_eq!(banner.title, "Le plugin aws n'a pas répondu en 30 s");
        assert_eq!(
            labels(&banner),
            vec![
                ("Réessayer", true),
                ("Copier la commande", true),
                ("Lancer dans un terminal", true)
            ]
        );
        assert_eq!(
            banner.note, None,
            "no note before the host opened a terminal"
        );
        assert_eq!(banner.code, Some(Code::AuthPluginTimeout));
    }

    /// "Lancer dans un terminal" shows, enabled, for the three codes that show the
    /// re-login command, and only when the host says it is a login command it knows:
    /// never for the bare name of an unknown plugin, never for another code.
    #[test]
    fn the_terminal_shows_only_for_a_known_login_command() {
        let catalog = Catalog::french_utc();
        let has_terminal = |status: ConnectionStatus| {
            let banner = banner(&catalog, &frame_with(status), &HostData::default()).unwrap();
            banner
                .buttons
                .iter()
                .filter(|button| button.action == BannerAction::RunInTerminal)
                .map(|button| button.enabled)
                .collect::<Vec<_>>()
        };
        for code in [
            Code::AuthCredentialsExpired,
            Code::AuthPluginNeedsTty,
            Code::AuthPluginTimeout,
        ] {
            let known = relogin_failure(code, "aws sso login --profile dev", true);
            assert_eq!(has_terminal(known), vec![true], "{code}");
            // An unknown plugin: its name is copyable text only.
            let unknown = relogin_failure(code, "tsh", false);
            assert_eq!(has_terminal(unknown), Vec::<bool>::new(), "{code}");
        }
        for code in [
            Code::AuthPluginFailed,
            Code::AuthUnauthorized,
            Code::WatchUnreachable,
        ] {
            let other = relogin_failure(code, "aws sso login", true);
            assert_eq!(has_terminal(other), Vec::<bool>::new(), "{code}");
        }
        // Expired credentials: Réessayer, Copier la commande, Lancer dans un terminal.
        let expired = relogin_failure(Code::AuthCredentialsExpired, "gcloud auth login", true);
        let shown = banner(&catalog, &frame_with(expired), &HostData::default()).unwrap();
        assert_eq!(
            labels(&shown),
            vec![
                ("Réessayer", true),
                ("Copier la commande", true),
                ("Lancer dans un terminal", true)
            ]
        );
    }

    /// Once the host opened the terminal: "Ouvert dans Terminal" next to the button;
    /// forgotten at the next state.
    #[test]
    fn the_note_says_where_the_login_command_opened() {
        let catalog = Catalog::french_utc();
        let status = relogin_failure(Code::AuthCredentialsExpired, "aws sso login", true);
        let frame = frame_with(status);
        let mut data = HostData::default();
        let context_gen = frame.context_gen();
        let event = |change| kd_api::EventMessage {
            generation: kd_api::Generation {
                context_gen,
                view_gen: 0,
            },
            body: kd_api::Event::Connection { change },
        };
        assert!(data.apply(
            event(kd_api::ConnectionEvent::LoginInTerminal {
                outcome: kd_api::connection::LoginTerminalOutcome::Launched {
                    terminal: "Terminal".to_string(),
                },
            }),
            context_gen,
        ));
        let shown = banner(&catalog, &frame, &data).unwrap();
        assert_eq!(shown.note.as_deref(), Some("Ouvert dans Terminal"));
        // No note on a banner without the button.
        let unknown = frame_with(relogin_failure(Code::AuthCredentialsExpired, "tsh", false));
        assert_eq!(banner(&catalog, &unknown, &data).unwrap().note, None);
        // The next state forgets it.
        assert!(data.apply(
            event(kd_api::ConnectionEvent::StateChanged {
                state: ConnectionState::Starting,
            }),
            context_gen,
        ));
        assert_eq!(data.login_opened, None);
        assert_eq!(banner(&catalog, &frame, &data).unwrap().note, None);
    }

    /// No terminal opened: the toast or the banner of an exec, never the note.
    #[test]
    fn a_login_that_opened_no_terminal_shows_as_an_exec() {
        use crate::protected::{ExecBanner, ProtectedNotice, Toast};
        use kd_api::connection::LoginTerminalOutcome;
        let apply = |outcome: LoginTerminalOutcome| {
            let mut data = HostData::default();
            let message = kd_api::EventMessage {
                generation: kd_api::Generation::default(),
                body: kd_api::Event::Connection {
                    change: kd_api::ConnectionEvent::LoginInTerminal { outcome },
                },
            };
            assert!(data.apply(message, 0));
            assert_eq!(data.login_opened, None);
            data.protected.notice
        };
        let copied = apply(LoginTerminalOutcome::Copied {
            command: "az login".to_string(),
            copied: true,
            code: Code::ExecTerminalNotFound,
        });
        assert!(
            matches!(
                copied,
                Some(ProtectedNotice::Toast {
                    toast: Toast::Copied,
                    ..
                })
            ),
            "{copied:?}"
        );
        let manual = apply(LoginTerminalOutcome::Copied {
            command: "az login".to_string(),
            copied: false,
            code: Code::ExecLaunchFailed,
        });
        assert_eq!(
            manual,
            Some(ProtectedNotice::Banner(ExecBanner {
                code: Code::ExecLaunchFailed,
                params: Params::new(),
                command: Some("az login".to_string()),
                manual: true,
                causes: Vec::new(),
            }))
        );
        let failed = apply(LoginTerminalOutcome::Failed {
            code: Code::ExecScriptFailed,
            params: Params::new(),
        });
        assert!(
            matches!(
                &failed,
                Some(ProtectedNotice::Banner(banner)) if banner.code == Code::ExecScriptFailed
            ),
            "{failed:?}"
        );
    }

    /// The command of each button: the language of the UI and no command text for
    /// "Lancer dans un terminal" (the click itself: `ui::banner::tests`).
    #[test]
    fn the_terminal_button_asks_the_host_with_the_language_only() {
        assert_eq!(
            banner_command(BannerAction::RunInTerminal, Locale::Fr),
            Some(ConnectionCommand::RunLoginInTerminal {
                language: "fr".to_string()
            })
        );
        assert_eq!(
            banner_command(BannerAction::Retry, Locale::En),
            Some(ConnectionCommand::Retry)
        );
        assert_eq!(
            banner_command(BannerAction::Cancel, Locale::En),
            Some(ConnectionCommand::Cancel)
        );
        for action in [
            BannerAction::CopyCommand,
            BannerAction::AddFolder,
            BannerAction::ChooseFile,
            BannerAction::DeleteCache,
        ] {
            assert_eq!(banner_command(action, Locale::Fr), None, "{action:?}");
        }
    }

    #[test]
    fn a_missing_plugin_names_the_path_and_the_hint() {
        let catalog = Catalog::french_utc();
        let mut status = failed(
            Code::AuthPluginNotFound,
            &[("plugin", "kubelogin"), ("path", "zsh -il (0.4 s)")],
        );
        if let ConnectionState::Failed { failure } = &mut status.state {
            failure.install_hint = Some("brew install\u{202E} kubelogin".to_string());
        }
        let banner = banner(&catalog, &frame_with(status), &HostData::default()).unwrap();
        assert!(
            banner
                .title
                .starts_with("kubelogin introuvable · PATH lu via")
        );
        assert_eq!(
            banner.hint.as_deref(),
            Some("Installation\u{a0}: brew install kubelogin")
        );
        assert!(
            banner
                .buttons
                .iter()
                .any(|button| button.action == BannerAction::AddFolder && button.enabled),
            "\"Ajouter un dossier…\" is enabled"
        );
    }

    /// A kubeconfig the host could not read: "Réessayer" and "Choisir un fichier…",
    /// enabled, and the host has no open context. No other failure offers a file. The
    /// button maps to no host command (the tests of `ui::banner` check that the file
    /// chosen sends nothing either).
    #[test]
    fn a_kubeconfig_failure_offers_to_choose_a_file() {
        let catalog = Catalog::french_utc();
        for code in [
            Code::AuthKubeconfigNotFound,
            Code::AuthKubeconfigInvalid,
            Code::AuthNoContext,
        ] {
            let frame = frame_with(failed(code, &[("path", "/Users/kd/.kube/config")]));
            let shown = banner(&catalog, &frame, &HostData::default()).unwrap();
            assert_eq!(
                labels(&shown),
                vec![("Réessayer", true), ("Choisir un fichier…", true)],
                "{code}"
            );
            assert!(frame.kubeconfig_unread(), "{code}");
        }
        for code in [
            Code::AuthPluginNotFound,
            Code::AuthContextNotFound,
            Code::AuthUnauthorized,
        ] {
            let frame = frame_with(failed(code, &[]));
            let shown = banner(&catalog, &frame, &HostData::default()).unwrap();
            assert!(
                !shown
                    .buttons
                    .iter()
                    .any(|button| button.action == BannerAction::ChooseFile),
                "{code}"
            );
            assert!(!frame.kubeconfig_unread(), "{code}");
        }
        assert!(!frame_with(connected(confirmed())).kubeconfig_unread());
        assert_eq!(banner_command(BannerAction::ChooseFile, Locale::Fr), None);
    }

    #[test]
    fn identity_banners_come_after_the_connection() {
        let catalog = Catalog::french_utc();
        let different = connected(IdentityStatus::Different {
            user: "bob".to_string(),
            groups: Vec::new(),
        });
        let banner_of = |status| banner(&catalog, &frame_with(status), &HostData::default());
        let shown = banner_of(different).unwrap();
        assert!(shown.title.starts_with("Cache d'une autre identité masqué"));
        assert_eq!(shown.buttons[0].action, BannerAction::DeleteCache);
        assert!(!shown.buttons[0].enabled);
        assert!(banner_of(connected(IdentityStatus::Unavailable)).is_some());
        assert_eq!(banner_of(connected(confirmed())), None);
        // While connecting, the identity is not known yet: no banner for it.
        let mut connecting = connected(IdentityStatus::Unconfirmed);
        connecting.state = ConnectionState::Starting;
        assert_eq!(banner_of(connecting), None);
    }

    #[test]
    fn a_restart_after_a_core_panic_comes_after_the_store_notices() {
        let catalog = Catalog::french_utc();
        let mut fixture = fixture::screen_two();
        fixture.status.connection = connected(confirmed());
        let frame = Source::fixture(fixture).frame();
        let mut data = HostData::default();
        let mut report = Params::new();
        report.insert(
            param::PATH.to_string(),
            "/logs/panic-20261116T220000Z.txt".to_string(),
        );
        data.notices.push((Code::GenericEngineRestarted, report));
        let shown = banner(&catalog, &frame, &data).unwrap();
        assert_eq!(shown.code, Some(Code::GenericEngineRestarted));
        assert_eq!(shown.tone, Tone::Warning);
        assert!(
            shown.title.contains("/logs/panic-20261116T220000Z.txt"),
            "{}",
            shown.title
        );
        // A store failure says what to do now: it comes first.
        data.notices.push((Code::StoreIo, Params::new()));
        let shown = banner(&catalog, &frame, &data).unwrap();
        assert_eq!(shown.code, Some(Code::StoreIo));
        data.notices.clear();
        data.notices
            .push((Code::GenericEngineOffline, Params::new()));
        let shown = banner(&catalog, &frame, &data).unwrap();
        assert_eq!(
            (shown.code, shown.tone),
            (Some(Code::GenericEngineOffline), Tone::Critical)
        );
    }

    #[test]
    fn store_notices_come_before_a_recent_throttling() {
        let catalog = Catalog::french_utc();
        let mut fixture = fixture::screen_two();
        fixture.status.connection = connected(confirmed());
        let now = fixture.now;
        fixture.status.errors.push(kd_shell::RecentError {
            at: now - 10_000,
            code: Code::WatchThrottled,
            kind: Some(Kind::Pod),
            namespace: None,
        });
        let frame = Source::fixture(fixture).frame();
        let mut data = HostData::default();
        let shown = banner(&catalog, &frame, &data).unwrap();
        assert_eq!(shown.code, Some(Code::WatchThrottled));
        data.notices.push((Code::StoreIo, Params::new()));
        let shown = banner(&catalog, &frame, &data).unwrap();
        assert_eq!(shown.code, Some(Code::StoreIo));

        // A 429 older than a minute is gone.
        let mut fixture = fixture::screen_two();
        fixture.status.connection = connected(confirmed());
        let now = fixture.now;
        fixture.status.errors.push(kd_shell::RecentError {
            at: now - THROTTLED_BANNER_MILLIS,
            code: Code::WatchThrottled,
            kind: None,
            namespace: None,
        });
        let frame = Source::fixture(fixture).frame();
        assert_eq!(banner(&catalog, &frame, &HostData::default()), None);
    }

    #[test]
    fn the_plugin_output_keeps_its_last_lines() {
        let catalog = Catalog::french_utc();
        let lines: Vec<String> = (1..=6).map(|line| format!("line {line}")).collect();
        let (_, shown) = plugin_output(&catalog, &lines).unwrap();
        assert_eq!(shown, vec!["line 3", "line 4", "line 5", "line 6"]);
    }

    #[test]
    fn access_lines_say_rights_and_cap_apart() {
        let catalog = Catalog::french_utc();
        let mut status = connected(confirmed());
        let mut params = Params::new();
        params.insert("kind".to_string(), "Pod".to_string());
        params.insert("verb".to_string(), "list".to_string());
        params.insert("resource".to_string(), "pods".to_string());
        status.limits = vec![
            AccessLimit {
                kind: Kind::Pod,
                reason: AccessLimitReason::Rights {
                    namespaces: vec!["a".to_string(), "b".to_string(), "c".to_string()],
                    code: Code::RbacForbidden,
                    params,
                    can_i: Some("kubectl auth can-i list pods -A".to_string()),
                },
            },
            AccessLimit {
                kind: Kind::Pod,
                reason: AccessLimitReason::NamespaceCap {
                    tracked: 50,
                    total: 83,
                    untracked: Vec::new(),
                },
            },
            AccessLimit {
                kind: Kind::Secret,
                reason: AccessLimitReason::Unreadable {
                    code: Code::RbacForbidden,
                    params: Params::new(),
                    can_i: None,
                },
            },
        ];
        let frame = frame_with(status);
        let lines = access_lines(&catalog, &frame, &[Kind::Pod]);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Vue limitée à 3 namespaces (droits)");
        assert_eq!(
            lines[0].detail.as_deref(),
            Some("Accès refusé (403)\u{a0}: list pods sur tout le cluster")
        );
        assert_eq!(lines[0].note.as_deref(), Some("à demander à un admin"));
        assert_eq!(lines[1].text, "50 namespaces sur 83 (plafond)");
        assert_eq!(lines[1].choose.as_deref(), Some("Choisir…"));
        let secrets = access_lines(
            &catalog,
            &frame,
            access_kinds(kd_api::view::TableId::ExternalSecrets),
        );
        assert!(secrets[0].unreadable);
    }

    #[test]
    fn picking_a_context_switches_or_asks_first() {
        let contexts = crate::fixture::fixture_contexts(0);
        let other = contexts
            .iter()
            .find(|context| !context.current && context.auth.is_supported());
        let current = contexts.iter().find(|context| context.current);
        let oidc = contexts.iter().find(|context| !context.auth.is_supported());
        let mut ui = UiState::default();
        assert_eq!(choose_context(&mut ui, current, false), ContextChoice::Stay);
        assert_eq!(choose_context(&mut ui, oidc, false), ContextChoice::Stay);
        let name = other
            .map(|context| context.name.clone())
            .unwrap_or_default();
        assert_eq!(
            choose_context(&mut ui, other, false),
            ContextChoice::Switch(name.clone())
        );
        assert_eq!(ui.live.confirm_switch, None);
        assert_eq!(
            choose_context(&mut ui, other, true),
            ContextChoice::Confirm(name.clone())
        );
        assert_eq!(ui.live.confirm_switch, Some(name.clone()));

        // A chain on screen (the Why tab of a drawer) asks too.
        let pod = kd_shell::stories::multi_track_pod();
        let mut ui = crate::fixture::detail_ui(pod.clone(), kd_api::detail::DetailTab::Why);
        ui.chain.start = Some(pod);
        assert_eq!(
            choose_context(&mut ui, other, false),
            ContextChoice::Confirm(name)
        );
    }

    #[test]
    fn escape_and_enter_in_the_dialogs() {
        let request = PluginApprovalRequest {
            context: "dev".to_string(),
            plugin: "aws".to_string(),
            program: "/usr/local/bin/aws".to_string(),
            kubeconfig_file: "/tmp/config".to_string(),
            fingerprint: "ab".repeat(32),
        };
        let escape = KeyInput::plain(KeyName::Escape);
        assert_eq!(
            modal_key(&Modal::Approval(request.clone()), &escape),
            ModalKey::Reject("ab".repeat(32))
        );
        assert_eq!(
            modal_key(&Modal::ConfirmSwitch("dev".to_string()), &escape),
            ModalKey::KeepContext
        );
        assert_eq!(
            modal_key(&Modal::Approval(request.clone()), &KeyInput::char("j")),
            ModalKey::Pass
        );
        // Enter never approves; on the confirmation it opens the context.
        let enter = KeyInput::plain(KeyName::Enter);
        assert_eq!(modal_key(&Modal::Approval(request), &enter), ModalKey::Hold);
        assert_eq!(
            modal_key(&Modal::ConfirmSwitch("dev".to_string()), &enter),
            ModalKey::Open("dev".to_string())
        );
    }

    #[test]
    fn an_answered_approval_closes_its_dialog() {
        let request = PluginApprovalRequest {
            context: "dev".to_string(),
            plugin: "aws".to_string(),
            program: "/usr/local/bin/aws".to_string(),
            kubeconfig_file: "/tmp/config".to_string(),
            fingerprint: "cd".repeat(32),
        };
        let mut status = connected(IdentityStatus::Unconfirmed);
        status.state = ConnectionState::AwaitingApproval {
            plugin: "aws".to_string(),
        };
        status.approval = Some(request.clone());
        let frame = frame_with(status);
        let mut ui = UiState::default();
        assert_eq!(modal(&ui, &frame), Some(Modal::Approval(request.clone())));
        ui.live.answered_approval = Some(request.fingerprint.clone());
        assert_eq!(modal(&ui, &frame), None);
    }

    /// A frame where the host waits for the approval of `fingerprint`; with `None`, the
    /// refusal is taken (the plugin was not approved).
    fn asking(fingerprint: Option<String>) -> Frame {
        let mut status = failed(Code::AuthPluginNotApproved, &[(param::PLUGIN, "aws")]);
        if let Some(fingerprint) = fingerprint {
            status.state = ConnectionState::AwaitingApproval {
                plugin: "aws".to_string(),
            };
            status.approval = Some(PluginApprovalRequest {
                context: "dev".to_string(),
                plugin: "aws".to_string(),
                program: "/usr/local/bin/aws".to_string(),
                kubeconfig_file: "/tmp/config".to_string(),
                fingerprint,
            });
        }
        frame_with(status)
    }

    #[test]
    fn an_answer_is_kept_while_the_host_still_asks_it() {
        let answered = "cd".repeat(32);
        let frame = asking(Some(answered.clone()));
        let mut ui = UiState::default();
        ui.live.answered_approval = Some(answered.clone());
        forget_answered_approval(&mut ui, &frame);
        assert_eq!(ui.live.answered_approval, Some(answered));
        assert_eq!(approval_to_show(&ui, &frame), None);
    }

    #[test]
    fn an_answer_is_forgotten_once_the_request_is_gone() {
        let answered = "cd".repeat(32);
        let mut ui = UiState::default();
        ui.live.answered_approval = Some(answered.clone());
        forget_answered_approval(&mut ui, &asking(None));
        assert_eq!(ui.live.answered_approval, None);

        // "Réessayer": the host asks again with the same fingerprint, and the dialog
        // shows again.
        let again = asking(Some(answered.clone()));
        forget_answered_approval(&mut ui, &again);
        assert_eq!(ui.live.answered_approval, None);
        assert_eq!(
            approval_to_show(&ui, &again).map(|request| request.fingerprint),
            Some(answered)
        );
    }

    #[test]
    fn an_answer_is_forgotten_when_another_request_comes() {
        let mut ui = UiState::default();
        ui.live.answered_approval = Some("cd".repeat(32));
        let other = asking(Some("ef".repeat(32)));
        forget_answered_approval(&mut ui, &other);
        assert_eq!(ui.live.answered_approval, None);
        assert_eq!(
            approval_to_show(&ui, &other).map(|request| request.fingerprint),
            Some("ef".repeat(32))
        );
    }

    #[test]
    fn nothing_answered_stays_so() {
        for frame in [asking(None), asking(Some("cd".repeat(32)))] {
            let mut ui = UiState::default();
            forget_answered_approval(&mut ui, &frame);
            assert_eq!(ui.live, crate::state::LiveUi::default());
        }
    }
}
