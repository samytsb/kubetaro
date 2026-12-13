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
//! - [`state`]: the UI state (screen, focused region, context picker, table state).
//! - [`keys`]: keyboard input and the reducer that turns a key into effects.
//! - [`language`]: the language of the UI and the language menu of the sidebar foot.
//! - [`palette`]: the command palette (⌘K): its state, rows, keys and actions;
//!   [`matcher`] ranks the objects of the host index for a query.
//! - [`shortcuts`]: the one table of the shortcuts sheet (`?`) and its keys.
//! - [`picker`]: the context picker (frame A7): its Recent and Others rows, the
//!   highlight and its keys.
//! - [`table`]: virtual window math, sort toggling and row presentation.
//! - [`logs`]: the logs tab of the detail view: line buffer, virtual window, follow,
//!   search, the pending `StartLogs`.
//! - [`issues`]: the Issues screen (the start screen): its tabs, groups, highlight and
//!   pane, its keyboard and subscription, the words of a row, the healthy strip, and the
//!   "Check the permission" command built from a strict parse of an RBAC denial.
//! - [`overview`]: the "Vue d'ensemble" dashboard: its state, keyboard, what each
//!   card opens, and the computations behind its cards.
//! - [`lists`]: the saved views of each list (the tabs of its main bar, `1` to `4`)
//!   and its filter tokens.
//! - [`peek`]: the peek pane a selected row opens: what it shows, what it may ask the
//!   core for (never a request to the cluster), `w` and its chain view, the cause
//!   banner of a known chain.
//! - [`linkify`]: object names in raw messages as links, when the app holds them.
//! - [`chain`]: the layout of the "Why?" chain of the core (items, tones, tags, reveal
//!   key), and the text of "Copier la chaîne".
//! - [`why_chain`]: the one model of the shared "Why?" and its three adapters (the
//!   chain of the core, an Argo CD Application, a cert-manager Certificate), its
//!   keyboard order and its copy; [`why`]: what its Argo CD and cert-manager adapters
//!   ask for (the detail of the object).
//! - [`text`]: middle truncation, line wrapping estimate and other small text helpers.
//! - [`protected`]: the protected actions (exec, delete): the confirmation popup of the
//!   host, the container chooser, the exec and delete toasts and banners.
//! - [`secret_values`]: "Afficher les valeurs" of the Secret open in the detail: one
//!   read, no confirmation; the values while the Secret stays open, never sent anywhere.
//! - [`port_forward`]: port-forward ("Redirection de port…", `⇧F`): the one request
//!   every caller sends, the dialog of the host and its two port fields, the popover of
//!   a row of the sidebar list.
//! - [`assistant`]: the cluster assistant panel (⌘J): the conversation the host tells,
//!   what its composer, Stop, Retry and cards do (a card only sends the request of the
//!   "⋯" menu), and the fields of its settings dialog; [`assistant_text`] cuts an answer
//!   into safe blocks (no HTML, no link).
//! - [`clipboard`]: "Copier" of a Secret value, cleared after 30 s (macOS), and the
//!   plain text of "Copier la chaîne".
//! - [`fixture`]: the data of the Pods table (screen 2), of the ESO view, of the S1
//!   chain, of the context picker and of the dashboard, for the tests and their headless
//!   renders (feature `fixtures`).
//!
//! Dioxus components:
//! - [`ui`]: the root component [`ui::App`] and one module per part of the window.
//! - [`launch`]: the desktop window configuration and the launch of the app.

pub mod argo;
pub mod assistant;
pub mod assistant_text;
pub mod cert_manager;
pub mod chain;
pub mod cli;
pub mod clipboard;
pub mod diagnostic;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixture;
pub mod issues;
pub mod keys;
pub mod language;
pub mod launch;
pub mod linkify;
pub mod lists;
pub mod live;
pub mod logs;
pub mod matcher;
pub mod overview;
pub mod page;
pub mod palette;
pub mod peek;
pub mod picker;
pub mod port_forward;
pub mod protected;
pub mod restart;
pub mod secret_values;
pub mod shortcuts;
pub mod source;
pub mod state;
pub mod table;
pub mod text;
pub mod ui;
pub mod why;
pub mod why_chain;
