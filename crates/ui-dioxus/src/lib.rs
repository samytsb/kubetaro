//! The Kubetaro desktop app.
//!
//! This crate draws the screens in a Dioxus desktop webview, from the data of a kd-shell
//! host. It imports `kd-api`, `kd-shell`, `kd-tokens` and `kd-catalog` only: the UI
//! never sees a Kubernetes type, and every word it shows comes from the catalog.
//!
//! # Map of the crate
//!
//! Pure Rust, tested without a webview:
//! - [`cli`]: command line options of the `kd-dioxus` binary.
//! - [`page`]: the HTML page, the strict content security policy, the stylesheet and the
//!   `kd://` asset protocol.
//! - [`source`]: where the data comes from (the live host or a fixture), one
//!   [`source::Frame`] of data per render, the event filter that drops stale
//!   generations, and the context switch of live mode.
//! - [`live`]: what live mode shows about the connection (sidebar foot sentence, the one
//!   banner slot, access lines, dialogs), as plain data.
//! - [`frame`]: the sidebar, open or folded to a rail (`b`), and its width.
//! - [`light`]: the mode, light or dark: the one of the system, or as chosen.
//! - [`fx`]: the script of the picture of the header, and the only answers the page gets
//!   for it.
//! - [`state`]: the UI state (screen, focused region, context picker, table state).
//! - [`keys`]: keyboard input and the reducer that turns a key into effects.
//! - [`language`]: the language of the UI and the language menu of the sidebar foot.
//! - [`palette`]: the command palette (⌘K): its state, rows, keys and actions;
//!   [`matcher`] ranks the objects of the host index for a query.
//! - [`shortcuts`]: the one table of the shortcuts sheet (`?`) and its keys.
//! - [`picker`]: the context picker (frame A7): its Recent and Others rows, the
//!   highlight and its keys.
//! - [`table`]: virtual window math, sort toggling and row presentation.
//! - [`logs`]: the logs tab of the detail drawer: line buffer, virtual window, follow,
//!   search, the pending `StartLogs`.
//! - [`issues`]: the Issues screen (a sidebar entry): its tabs, groups, highlight and
//!   pane, its keyboard and subscription, the words of a row, the healthy strip, and the
//!   "Check the permission" command built from a strict parse of an RBAC denial.
//! - [`changes`]: the page of what changed (a sidebar entry): its tabs, its period, its
//!   keyboard and subscription, the failure it is opened around, the words of a row.
//! - [`overview`]: the "Vue d'ensemble" screen: its state, keyboard, what each thing on
//!   it opens, what is marked in its charts, its geometry and that of its lead chart.
//! - [`lists`]: the saved views of each list (the tabs of its main bar, `1` to `4`)
//!   and its filter tokens.
//! - [`columns`]: the column chooser of each list ("Colonnes", `c`): the columns shown
//!   per list for the session, its rows and keys.
//! - [`drawer`]: the detail in the place of a list: how it follows the selection (one
//!   request for a generic kind, after a pause of j/k), and where an object opens (its own
//!   list).
//! - [`linkify`]: object names in raw messages as links, when the app holds them.
//! - [`chain`]: the layout of the "Why?" chain of the core (items, tones, tags, reveal
//!   key), the cause of a known chain, and the text of "Copier la chaîne".
//! - [`why_chain`]: the one model of the shared "Why?" and its four adapters (the
//!   chain of the core, an Argo CD Application, a cert-manager Certificate, the way of a
//!   request to a Service), its keyboard order and its copy.
//! - [`text`]: middle truncation, line wrapping estimate and other small text helpers.
//! - [`actions`]: the actions of an object, one model for the action bar of the detail
//!   drawer, the menu of a row, the palette and the keys: what each kind has (Edit and
//!   Delete on every listed kind; Logs, Shell and port-forward where they apply), where each is drawn,
//!   why one is disabled, what a click sends (also "Rediriger…" of one declared port).
//! - [`row_menu`]: the menu of a row of a list ("⋮", a right-click, ⇧F10): its items
//!   from [`actions`], one menu open at a time, its keys and what an item runs.
//! - [`protected`]: the protected actions (exec, delete, edit): the confirmation popup
//!   of the host, the container chooser, the exec, delete and edit toasts and banners.
//! - [`edit`]: the editor of the YAML tab ("Éditer", ⌘E): its draft, "Vérifier…" (the
//!   host checks it, then opens its popup), the answers shown in the editor, and the
//!   question before a changed draft is left.
//! - [`helm`]: the content of the Helm release open in the detail, read on request;
//! - [`argo_tabs`]: what the Argo CD Application open in the detail deploys, what it deployed,
//!   and the way back to one of its versions;
//! - [`argo_rollout`]: where the Rollout of Argo Rollouts open in the detail stands, its steps,
//!   its analyses, and what its orders do;
//! - [`application_set`]: why the ApplicationSet open in the detail creates nothing, and the
//!   Applications it made;
//! - [`rollout`]: the versions of the Deployment open in the detail, and the rollback to
//!   one of them;
//! - [`secret_values`]: "Afficher les valeurs" of the Secret open in the detail: one
//!   read, no confirmation; the values while the Secret stays open, never sent anywhere.
//! - [`port_forward`]: port-forward ("Redirection de port…", `⇧F`, "Rediriger…" of a
//!   declared port): the one request every caller sends, the forward that runs to one
//!   port, the dialog of the host and its two port fields, the keyboard cursor and the
//!   unfolded row of the page of the port-forwards.
//! - [`assistant`]: the cluster assistant panel (⌘J): the conversation the host tells,
//!   what its composer, Stop, Retry and cards do (a card only sends the request of the
//!   "⋯" menu), and the fields of its settings dialog; [`assistant_text`] cuts an answer
//!   into safe blocks (no HTML, no link).
//! - [`key_store`]: the safe place of the system for the API key of the assistant (the
//!   Keychain, the keyring of a Linux desktop, the Credential Manager of Windows).
//! - [`notify`]: the notifications of the new problems: what they say, how the system shows
//!   them, and their switch.
//! - [`new_version`]: the newer versions of the app: their switch, what the foot shows, and
//!   the watch behind them.
//! - [`clusters`]: the page "All my clusters": its rows, the choice of the contexts, its
//!   keys, and the readings behind it.
//! - [`clipboard`]: "Copier" of a Secret value, cleared after 30 s (macOS), and the
//!   plain text of "Copier la chaîne".
//! - [`fixture`]: the data of the Pods table (screen 2), of the ESO view, of the S1
//!   chain, of the context picker and of the dashboard, for the tests and their headless
//!   renders (feature `fixtures`).
//!
//! Dioxus components:
//! - [`ui`]: the root component [`ui::App`] and one module per part of the window.
//! - [`launch`]: the desktop window configuration and the launch of the app.

pub mod access;
pub mod actions;
pub mod application_set;
pub mod argo;
pub mod argo_rollout;
pub mod argo_tabs;
pub mod assistant;
pub mod assistant_text;
pub mod cert_manager;
pub mod chain;
pub mod changes;
pub mod checks;
pub mod cli;
pub mod clipboard;
pub mod clusters;
pub mod columns;
pub mod compare;
pub mod compliance;
pub mod create;
pub mod debug_shell;
pub mod deletion;
pub mod diagnostic;
pub mod drawer;
pub mod edit;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixture;
pub mod frame;
pub mod fx;
pub mod group;
pub mod helm;
pub mod incident;
pub mod issues;
pub mod key_store;
pub mod keycaps;
pub mod keys;
pub mod language;
pub mod launch;
pub mod light;
pub mod linkify;
pub mod lists;
pub mod live;
pub mod logs;
pub mod matcher;
pub mod new_version;
pub mod notify;
pub mod operate;
pub mod overview;
pub mod page;
pub mod palette;
pub mod picker;
pub mod pod_files;
pub mod port_forward;
pub mod prometheus_setting;
pub mod protected;
pub mod reach;
pub mod release_changes;
pub mod restart;
pub mod rollout;
pub mod row_menu;
pub mod saved_forwards;
pub mod scaling;
pub mod scans;
pub mod secret_values;
pub mod shell_panel;
pub mod shortcuts;
pub mod sizing;
pub mod source;
pub mod state;
pub mod table;
pub mod talk;
pub mod text;
pub mod ui;
pub mod upgrade;
pub mod usage_history;
pub mod volume_usage;
pub mod volume_words;
pub mod why_chain;
