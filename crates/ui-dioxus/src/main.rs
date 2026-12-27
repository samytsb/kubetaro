//! `kd-dioxus`: the Kubetaro desktop app.
//!
//! Starts the live host on the context the launch rule gives (`--context`, else the
//! kubeconfig's current-context once a context was opened in the app; on the first
//! launch, or with no usable current-context, the context picker, and nothing connects
//! until a pick: [`kd_shell::launch`]), then opens the window. See `kd-dioxus --help`
//! and the crate README.
//!
//! The window opens in the language of `--lang`, else the one picked in the app (kd-shell
//! `preferences.toml`, in the app folders of `HOME`), else English. The startup errors
//! printed through the catalog are in that language too.

// A release build opens no console window beside its own (and prints nothing there).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::process::ExitCode;

use kd_catalog::{Catalog, Locale};
use kd_shell::settings::PreferencesWriter;
use kd_shell::{HostChoice, LiveConfig};
use kd_ui_dioxus::cli::{Launch, Options, USAGE};
use kd_ui_dioxus::keycaps::Keyboard;
use kd_ui_dioxus::keys::open_picker;
use kd_ui_dioxus::launch::launch;
use kd_ui_dioxus::new_version::VersionNews;
use kd_ui_dioxus::picker::default_highlight;
use kd_ui_dioxus::source::Source;
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
use kd_ui_dioxus::ui::AppContext;

fn main() -> ExitCode {
    // First of all: `--print-env <marker>` is answered here (the login shell runs this
    // binary to read the environment of exec plugins), before any window or thread.
    let shell = match kd_shell::cli::early_startup(
        std::env::args_os().skip(1),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ) {
        ControlFlow::Break(code) => return code,
        ControlFlow::Continue(shell) => shell,
    };
    // A relaunch after a core panic repeats every flag, the UI ones too.
    let restart_args = shell.clone();
    let command_line = match Launch::from_shell(shell) {
        Ok(command_line) => command_line,
        Err(error) => {
            eprintln!("kd-dioxus: {error}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let options = command_line.options.clone();
    if options.help {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let (mut config, _log_guard, settings_error) = match live_config(&command_line) {
        Some(found) => found,
        None => return ExitCode::FAILURE,
    };
    // The preferences are read once the file logs run, so that a preferences file the
    // app cannot use is logged. One writer for the whole app: the language of the UI,
    // the last context (first-launch marker), the kubeconfig files opened in the app
    // (read at this launch after the other files), the plugin folders and the
    // assistant settings.
    // The file is in the app folders of the live configuration: the folders of the old
    // name when they could not move at this launch. Never recompute it from `HOME`: that
    // would make the new folder while an older build still uses the old one.
    let preferences = Some(PreferencesWriter::new(config.dirs.preferences_file()));
    let language = startup_language(options.lang, preferences.as_ref());
    // Times in the local time zone of the machine.
    let catalog = Catalog::new(language);
    // The launch rule (no network). `--context`, else the kubeconfig's current-context
    // once a context was opened in the app; on the first launch (or with no usable
    // current-context) no host connects: the picker opens. `opened` is the context the
    // rule opens, which a relaunch after a panic below passes on.
    config.preferences = preferences.clone();
    // The API key of the assistant lives in the store of the system (the one place that
    // builds it), or in memory: the settings dialog saves it there, the host reads it at
    // each question.
    config.key_store = kd_ui_dioxus::key_store::system();
    // The notifications of the new problems, off until the user turns them on.
    config.notifier = kd_ui_dioxus::notify::notifier(preferences.as_ref());
    let (choice, decision) = kd_shell::launch::plan(config);
    let opened = decision.context().map(str::to_string);
    // Both choices hold the configuration of this user.
    let (HostChoice::Live(live) | HostChoice::NoContext(live)) = &choice;
    if let Some(error) = settings_error {
        // The defaults are used; the sentence comes from the catalog.
        eprintln!(
            "{}",
            catalog.message(error.code(), &error.params(), now_millis())
        );
    }
    // The instance lock, the panic report hook and the restart decision of a relaunched
    // process, before the host starts.
    let guard = match kd_shell::app_startup::guard(&restart_args, &live.dirs) {
        Ok(guard) => guard,
        Err(error) => {
            // Another window is open (`store.locked`), or the lock file cannot be
            // written. The sentence comes from the catalog; the English form is for the
            // log.
            let message = catalog.message(error.code(), &error.params(), now_millis());
            eprintln!("{message}\nkd-dioxus: {error}");
            return ExitCode::FAILURE;
        }
    };
    // The newer versions of the app, off until the user turns them on: nothing is asked
    // before a context is open.
    let versions = VersionNews::of_app(preferences.as_ref(), live.env.clone());
    let startup_notice = guard.notice().cloned();
    let may_start_engine = guard.may_start_engine();
    kd_ui_dioxus::restart::keep(guard, restart_args);
    if !may_start_engine {
        // Too many restarts in 10 minutes: the window opens offline, no host runs.
        let notice = startup_notice
            .unwrap_or_else(|| (kd_api::Code::GenericEngineOffline, kd_api::Params::new()));
        let source = Source::offline(live, notice, now_millis());
        return open_window(
            &options,
            source,
            catalog,
            preferences,
            opened.as_deref(),
            versions,
        );
    }
    // The first snapshot is read and published on this thread: a panic there is a core
    // panic too, so it relaunches like one from the engine thread.
    let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Source::start_with_notice(choice, startup_notice)
    }));
    let started = match started {
        Ok(started) => started,
        Err(_) => {
            // Relaunched on the context the rule opened (`--context`), the picker again
            // when none. Returns only when no guard is kept (tests): nothing is
            // relaunched.
            kd_ui_dioxus::restart::relaunch_after_core_stop(None, opened.as_deref());
            eprintln!("kd-dioxus: the host panicked while it started");
            return ExitCode::FAILURE;
        }
    };
    let source = match started {
        Ok(source) => source,
        Err(error) => {
            // The sentence comes from the catalog; the English form is for the log.
            let message = catalog.text(error.catalog_key());
            eprintln!("{message}\nkd-dioxus: {error}");
            return ExitCode::FAILURE;
        }
    };
    open_window(
        &options,
        source,
        catalog,
        preferences,
        opened.as_deref(),
        versions,
    )
}

/// The folder the logs are downloaded to: `Downloads` in the home folder (read here);
/// `None` without one.
fn downloads_folder() -> Option<PathBuf> {
    Some(kd_shell::settings::home_dir()?.join("Downloads"))
}

/// The language the window opens in: `--lang`, else the language saved in the
/// preferences, else English.
fn startup_language(flag: Option<Locale>, preferences: Option<&PreferencesWriter>) -> Locale {
    flag.or_else(|| preferences.map(|writer| writer.current().language))
        .unwrap_or_default()
}

/// Opens the window on `source` and runs it until it closes. The language picked in the
/// app is saved through `preferences`. `opened`: the context the launch rule opens; the
/// namespaces saved for it are picked again for every list. With none, the picker
/// opens at once.
fn open_window(
    options: &Options,
    source: Source,
    catalog: Catalog,
    preferences: Option<PreferencesWriter>,
    opened: Option<&str>,
    versions: Option<VersionNews>,
) -> ExitCode {
    let no_context = opened.is_none();
    let (width, height) = options.window_size();
    // The app opens on the Overview, the cluster dashboard (the landing view); Issues
    // is one entry of the sidebar away.
    let mut initial = UiState {
        window: WindowSize { width, height },
        screen: Screen::Overview,
        sidebar_cursor: Screen::Overview.into(),
        keyboard: Keyboard::SYSTEM,
        ..UiState::default()
    };
    if let Some(context) = opened {
        // The namespaces picked for every list the last time this context was open.
        initial.namespace = kd_ui_dioxus::lists::saved_namespaces(preferences.as_ref(), context);
        initial.prometheus = kd_ui_dioxus::prometheus_setting::saved(preferences.as_ref(), context);
        if !initial.namespace.is_all() {
            let frame = source.frame();
            for (table, command) in kd_ui_dioxus::lists::namespace_commands(&initial.namespace) {
                // A stopped host shows in the sidebar foot.
                let _ = source.send(frame.generation_for(table), command);
            }
        }
    }
    if options.open_picker || no_context {
        // The highlight starts on the open context, else on the kubeconfig's
        // current-context; the filter field takes the focus when it mounts.
        let highlighted = default_highlight(&source.frame().contexts);
        // With no context, the picker is the main panel until a pick starts a host.
        initial.picker.pinned = no_context;
        let _focus = open_picker(&mut initial, highlighted);
    }
    let context = AppContext {
        source,
        catalog,
        preferences,
        initial,
        downloads: downloads_folder(),
    };
    launch(context, options.window_placement(), versions);
    ExitCode::SUCCESS
}

/// The live configuration of this user (with [`downloads_folder`], the only places that
/// read `HOME`, `KUBECONFIG`, `SHELL` and the `XDG_*` folders), with its logs, and the
/// error of a `settings.toml` that cannot be used (its defaults apply). `None` when the
/// live host cannot be configured (no `HOME`).
///
/// The app folders are chosen first, after the folders of the old name moved (kd-shell
/// `migration`): the logs start in the chosen logs folder, then log what the move did.
/// The instance lock comes later, in `main`.
fn live_config(
    launch: &Launch,
) -> Option<(
    LiveConfig,
    Option<kd_shell::logging::LogGuard>,
    Option<kd_shell::settings::SettingsError>,
)> {
    let Some((config, settings_error, migration)) = LiveConfig::from_process(&launch.shell) else {
        eprintln!("kd-dioxus: the app needs HOME to find its folders and the kubeconfig");
        return None;
    };
    let log_config = kd_shell::logging::LogConfig {
        dir: config.dirs.logs.clone(),
        level: launch.shell.log_level,
    };
    // Without file logs the app runs on; the logs never hold a secret (kd-shell).
    let guard = match kd_shell::logging::init(&log_config) {
        Ok(guard) => Some(guard),
        Err(error) => {
            eprintln!("kd-dioxus: {error}");
            None
        }
    };
    migration.log();
    Some((config, guard, settings_error))
}

/// The system clock in Unix milliseconds (0 before 1970).
fn now_millis() -> kd_api::UnixMillis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
