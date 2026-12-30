//! Keyboard input and the reducer that turns a key into state changes and effects.
//!
//! Rules:
//! - letter shortcuts follow the produced character (`j`, `k`, `/`, `R` for Shift+R),
//!   and so do the command chords ⌘K, ⌘O and ⌘⇧N (Ctrl outside macOS);
//! - Cmd+1 to Cmd+5 (Ctrl outside macOS) follow the physical key, so that they work on
//!   AZERTY too, where digits need Shift; ⌘[ is the produced `[` whatever Alt and Shift
//!   (⌥⇧( on a French Mac) or the physical key right of P (the `[` of a US layout);
//! - a modifier pressed alone (Shift, ⌘, Ctrl, Alt, Caps Lock) does nothing: it neither
//!   starts nor ends a G sequence;
//! - ⌘K opens the command palette ([`crate::palette`]), which then keeps every key
//!   (⌘K or Escape closes it, the focus goes back where it was); `?` opens the
//!   shortcuts sheet ([`crate::shortcuts`]; Escape or `?` closes it); ⌘O opens the
//!   context picker; ⌘⇧N opens the palette on the namespaces of the list shown; G then
//!   I, P, E or O within [`crate::state::GO_WINDOW`] shows Issues, Pods, External
//!   Secrets or the dashboard (any other key ends the sequence and does what it does
//!   alone); ⌘[ goes
//!   back one place of the navigation history ([`go_back`]);
//! - single-letter keys and `?` never act while the focus is in a text field (the
//!   filter of a list, the search of the logs, the palette field, the picker
//!   search): they type;
//! - while a protected flow (the exec waiting for its detail, the container chooser,
//!   the confirmation) or a dialog (live mode, the diagnostic preview, a menu of the
//!   sidebar foot or of a row, a popover of the filter row) is open, ⌘K, `?`, ⌘O, ⌘⇧N, the G keys
//!   and ⌘[ do nothing (the lock of the language button); over the context picker
//!   only ⌘O (it closes) and, while no context is open, ⌘K (the palette over it) act;
//! - Cmd+0 shows the Issues screen from anywhere; on it, the list
//!   takes j/k and the arrows (headers and rows), ← and → (fold), `1` to `3` (tabs),
//!   Enter (the cause), `w`, `y`, and the pane the chain keys, see [`crate::issues`];
//!   on the Overview, the content region takes `1` `2` `3` (range), j/k and ↑ ↓ (the
//!   stop), h/l and ← → (the mark inside it), Space, Enter, `T` and `w`, see
//!   [`crate::overview`];
//! - Cmd+5 enters the terminal of the panel of the shells; while the terminal has the
//!   focus, no key reaches this reducer ([`crate::shell_panel`]);
//! - Tab and Shift+Tab move between the open regions;
//! - a key acts only in the region that has the focus; while the filter field has the
//!   focus, j/k type into it, Escape clears it and gives the focus back to the table,
//!   Enter gives the focus back and keeps the filter;
//! - while the context picker is open, it gets every key ([`crate::picker`]): ↑ ↓
//!   move, Enter opens the highlighted context, Escape and ⌘O close it when a context
//!   is open (with none open, it cannot close);
//! - a click on a row opens its detail in the place of the list ([`crate::drawer`]). In
//!   the detail, j/k go to the next and the previous row (a generic kind asks the cluster
//!   once the selection rests) and Escape goes back to the list; selecting an
//!   ExternalSecret asks for its chain (its cause banner reads it); each screen keeps its
//!   own chain; showing a screen closes the detail;
//! - `1` to `4` show the n-th saved view of the list ([`crate::lists`]), but in a text
//!   field; a list with fewer views takes the key and does nothing;
//! - `c` in the rows of a list opens its column chooser ([`crate::columns`]), which
//!   keeps the keys while it is open (↑ ↓, Space, Enter, Escape, `c`);
//! - ⇧F10 or the context-menu key in the rows of a list (or of Issues) opens the menu
//!   of the selected row ([`crate::row_menu`]), which keeps the keys while it is open
//!   (↑ ↓, Home, End, Enter, Space, Escape, Tab, ⇧F10) and holds the command shortcuts;
//! - `x` in the rows of a list checks the selected row, ⇧↓ and ⇧↑ extend from it, ⌘A
//!   checks every row shown ([`crate::checks`]); the selected row is not checked by
//!   moving to it, and checking one never selects it;
//! - Escape in the table clears the checked rows first, then closes the drawer, then
//!   clears the filter;
//! - ⌘⌫ asks to delete the object of the drawer, or the selected row; with two rows
//!   checked or more, and the selected row among them or none, it asks for the group
//!   ([`group_delete`]);
//! - Enter, `d` or a double click on the selected row opens the drawer with the focus
//!   in it, `l` on a Pod opens it on the Logs tab, `w` on a Pod or an ExternalSecret on
//!   its Why tab; Escape closes the drawer and gives the focus back to the list (or to
//!   the issue pane it was opened from). In the drawer, j/k on the Overview and Events
//!   tabs move the selection of the list as in the list, the arrows Left and Right
//!   move between the tabs; `o` (or `d`), `w`, `e`, `l` and `v` show the Overview, Why
//!   (only while the object fails, [`crate::state::DetailUi::tabs`]), Events, Logs and
//!   YAML tabs; `y` copies the chain of a Pod or an ExternalSecret from every tab (at
//!   once when the app holds it, else once it arrived: through the Why tab when the
//!   object fails);
//!   in the Logs tab, j/k and the page keys scroll (scrolling up stops following the
//!   end, End follows it again), `/` focuses the search of the logs, `n` and `N` go to
//!   the next and previous match (Enter and Shift+Enter in the search field), Escape in
//!   the field clears it, `⇧E` shows the errors only (and every line again); while the
//!   container selector has the focus, every key but Escape goes to it (its
//!   type-ahead), `s` included; in the Why tab the chain keys apply;
//! - in a chain (the Why tab of the drawer, the issue pane), j/k and the arrows move
//!   between the nodes, then the "Autres pistes (n)" header and, when it is open, its
//!   rows (rule R2); every move scrolls the new focus into view at the nearest edge
//!   (rule R3). Enter on the header opens or folds it; on a node, Enter is "Ouvrir":
//!   the drawer of that object, over its own list. `y` is "Copier la chaîne" in
//!   Markdown (the JSON form has its button only);
//! - `s` (like k9s) opens a shell: on the selected Pod row, in the detail of a
//!   Pod, on a Pod node of the chain. The detail of the Pod opens, then the container
//!   chooser (on the default container), then the confirmation of the host
//!   ([`crate::protected`]). While the identity is not confirmed, `s` only says why
//!   exec is disabled;
//! - ⌘E opens the YAML tab of the open drawer or the selected row in edit mode
//!   ([`crate::edit`]); while the edit is disabled it only says why. While the text
//!   field of the editor has the focus every key types (Escape gives the focus back to
//!   the drawer, Tab goes to the next region); the chords still work, and a change that
//!   would leave a changed draft asks first.
//!
//! The reducer is pure: [`handle_key`] changes a [`UiState`] and returns [`Effect`]s,
//! which the UI then runs (send a command, move the DOM focus, scroll a row into view).

use dioxus::prelude::{Code, Key, Modifiers};
use kd_api::detail::DetailTab;
use kd_api::view::{HasKey, ListView, TableChecks, TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};

use crate::actions::ObjectAction;
use crate::chain::{ChainFocus, CopyFormat};
use crate::logs::{LINE_HEIGHT, LevelFilter, LogBuffer, LogsNav};
use crate::state::{
    ChainUi, DetailUi, PendingSelection, Region, RowClick, Screen, SidebarStop, UiState,
};

/// The key part of a keyboard event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyName {
    /// A key that produces text, with the produced text.
    Char(String),
    /// Enter (Return).
    Enter,
    /// Escape.
    Escape,
    /// Tab.
    Tab,
    /// Arrow up.
    ArrowUp,
    /// Arrow down.
    ArrowDown,
    /// Arrow left.
    ArrowLeft,
    /// Arrow right.
    ArrowRight,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Backspace (⌫): with the command modifier, "Supprimer…" (⌘⌫); alone, the parent
    /// folder of the Files tab.
    Backspace,
    /// The Delete key: with the command modifier, "Supprimer…" too (the Ctrl+Suppr of a PC
    /// keyboard); alone it does nothing.
    Delete,
    /// F10: with Shift, the menu of the selected row ([`crate::row_menu`]).
    F10,
    /// The context-menu key: the menu of the selected row ([`crate::row_menu`]).
    ContextMenu,
    /// A modifier pressed alone (Shift, ⌘, Ctrl, Alt, Caps Lock): never a shortcut.
    Modifier,
    /// Any other key.
    Other,
}

/// One key press, reduced to what the shortcuts look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInput {
    /// The logical key (the produced character for text keys).
    pub key: KeyName,
    /// The physical digit key 1 to 9, whatever the layout produces with it.
    pub digit: Option<u8>,
    /// The physical key right of P (`[` on a US layout), whatever the layout produces
    /// with it: ⌘ and that key is ⌘[ on every layout.
    pub bracket_key: bool,
    /// Shift is held.
    pub shift: bool,
    /// The command modifier is held: Cmd on macOS, Ctrl elsewhere.
    pub command: bool,
    /// Alt (Option) is held.
    pub alt: bool,
    /// The key is held down and this press is an auto-repeat of the first one.
    pub repeat: bool,
}

impl KeyInput {
    /// A plain key press without modifiers.
    pub fn plain(key: KeyName) -> KeyInput {
        KeyInput {
            key,
            digit: None,
            bracket_key: false,
            shift: false,
            command: false,
            alt: false,
            repeat: false,
        }
    }

    /// A key that produces `text`, without modifiers (Shift is implied by the text).
    pub fn char(text: &str) -> KeyInput {
        KeyInput::plain(KeyName::Char(text.to_string()))
    }

    /// Cmd+`digit` by physical key (Ctrl+`digit` outside macOS).
    pub fn command_digit(digit: u8) -> KeyInput {
        KeyInput {
            key: KeyName::Other,
            digit: Some(digit),
            bracket_key: false,
            shift: false,
            command: true,
            alt: false,
            repeat: false,
        }
    }

    /// Reads a Dioxus keyboard event.
    pub fn from_dioxus(key: &Key, code: Code, modifiers: Modifiers) -> KeyInput {
        KeyInput {
            key: key_name(&named(key, code)),
            digit: physical_digit(code),
            bracket_key: code == Code::BracketLeft,
            shift: modifiers.contains(Modifiers::SHIFT),
            command: modifiers.contains(COMMAND),
            alt: modifiers.contains(Modifiers::ALT),
            repeat: false,
        }
    }

    /// Whether this is the character `text` with no command or Alt modifier.
    pub(crate) fn is_char(&self, text: &str) -> bool {
        !self.command && !self.alt && self.key == KeyName::Char(text.to_string())
    }

    /// Whether this is `key` with no command or Alt modifier.
    pub(crate) fn is(&self, key: &KeyName) -> bool {
        !self.command && !self.alt && &self.key == key
    }
}

/// The key, `Tab` also when it has no name: on Linux, Shift+Tab is a key of its own
/// (`ISO_Left_Tab`) that WebKitGTK gives as `Unidentified`, with the place of Tab.
pub(crate) fn named(key: &Key, code: Code) -> Key {
    if *key == Key::Unidentified && code == Code::Tab {
        Key::Tab
    } else {
        key.clone()
    }
}

fn key_name(key: &Key) -> KeyName {
    match key {
        Key::Character(text) => KeyName::Char(text.clone()),
        Key::Enter => KeyName::Enter,
        Key::Escape => KeyName::Escape,
        Key::Tab => KeyName::Tab,
        Key::ArrowUp => KeyName::ArrowUp,
        Key::ArrowDown => KeyName::ArrowDown,
        Key::ArrowLeft => KeyName::ArrowLeft,
        Key::ArrowRight => KeyName::ArrowRight,
        Key::Home => KeyName::Home,
        Key::End => KeyName::End,
        Key::PageUp => KeyName::PageUp,
        Key::PageDown => KeyName::PageDown,
        Key::Backspace => KeyName::Backspace,
        Key::Delete => KeyName::Delete,
        Key::F10 => KeyName::F10,
        Key::ContextMenu => KeyName::ContextMenu,
        Key::Shift
        | Key::Control
        | Key::Alt
        | Key::AltGraph
        | Key::Meta
        | Key::Super
        | Key::Hyper
        | Key::Fn
        | Key::CapsLock => KeyName::Modifier,
        _ => KeyName::Other,
    }
}

fn physical_digit(code: Code) -> Option<u8> {
    match code {
        Code::Digit0 => Some(0),
        Code::Digit1 => Some(1),
        Code::Digit2 => Some(2),
        Code::Digit3 => Some(3),
        Code::Digit4 => Some(4),
        Code::Digit5 => Some(5),
        Code::Digit6 => Some(6),
        Code::Digit7 => Some(7),
        Code::Digit8 => Some(8),
        Code::Digit9 => Some(9),
        _ => None,
    }
}

/// The command modifier of the platform: ⌘, or Ctrl outside macOS.
pub const COMMAND: Modifiers = if cfg!(target_os = "macos") {
    Modifiers::META
} else {
    Modifiers::CONTROL
};

/// An element that can get the DOM focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusTarget {
    /// The sidebar.
    Sidebar,
    /// The rows of the table of the screen.
    Table,
    /// The filter field of the table of the screen.
    Filter,
    /// The search field of the context picker.
    PickerSearch,
    /// The issue pane of the Issues screen.
    Chain,
    /// The detail view.
    Detail,
    /// The search field of the logs.
    LogSearch,
    /// The field of the Files tab a path is typed in.
    FilesPath,
    /// The filter field of what an Application deploys.
    ArgoFilter,
    /// The language button of the sidebar foot (when its menu closes).
    LanguageButton,
    /// The "⋯" button of the sidebar foot (when its menu closes).
    MoreButton,
    /// The field of the command palette.
    PaletteInput,
    /// The shortcuts sheet.
    Sheet,
    /// The composer of the assistant panel (⌘J), or "Configurer…" while it is not set up.
    Composer,
    /// The text field of the editor of the YAML tab ([`crate::edit`]).
    Editor,
    /// The terminal of the panel of the shells (⌘5).
    Shell,
    /// The text of the incident report ([`crate::incident`]).
    IncidentText,
}

impl FocusTarget {
    /// The element that holds the focus of `region`.
    pub fn of_region(region: Region) -> FocusTarget {
        match region {
            Region::Sidebar => FocusTarget::Sidebar,
            Region::Table => FocusTarget::Table,
            Region::Chain => FocusTarget::Chain,
            Region::Detail => FocusTarget::Detail,
        }
    }
}

/// Something the UI does after a key or a click.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Send a command about `table`, tagged with the generation of its shown view.
    Send {
        /// The table the command is about (gives the generation).
        table: TableId,
        /// The command.
        command: Command,
    },
    /// Move the DOM focus.
    Focus(FocusTarget),
    /// Scroll the table so that row `index` is visible.
    RevealRow {
        /// The table.
        table: TableId,
        /// The row index in the published view.
        index: usize,
    },
    /// Scroll the chain shown so that this item is visible, at the nearest edge
    /// (rule R3).
    RevealChainItem(ChainFocus),
    /// Scroll the log lines to this offset, in pixels.
    ScrollLogs(f64),
    /// Scroll the rows of the Files tab to this offset, in pixels.
    ScrollFiles(f64),
    /// Scroll the rows of the tab of an Application to this offset, in pixels.
    ScrollArgo(f64),
    /// Copy the text of the YAML tab (the element of its own id).
    CopyYaml,
    /// Read the YAML of this object again ("Recharger" of the editor): the text shown
    /// goes, and `RequestYaml` is sent.
    ReloadYaml(ObjectKey),
    /// Read the folder of the Files tab again; offline, say why not: what it shows stays.
    ReadFolder,
    /// Copy the row of the keyboard of the Files tab to this computer; offline, say why not.
    CopyFile,
    /// "Copier la chaîne": copy the chain shown in this form, then say so next to the
    /// buttons.
    CopyChain(CopyFormat),
    /// Say why a protected action cannot run (a toast): `s` while the identity is not
    /// confirmed.
    ProtectedReason {
        /// The code (`protected.identity_unconfirmed`, `protected.offline`).
        code: kd_api::Code,
        /// Its parameters.
        params: kd_api::Params,
    },
    /// Save the language picked in the language menu (off the UI thread; a failure is
    /// only logged).
    SaveLanguage(kd_catalog::Locale),
    /// Save the mode the user chose (`None`: the one of the system). Off the UI thread; a
    /// failure is only logged.
    SaveLight(Option<kd_tokens::room::Light>),
    /// Save the sidebar the user chose, open or folded (`None`: the width of the window
    /// decides). Off the UI thread; a failure is only logged.
    SaveSidebar(Option<kd_shell::settings::SidebarPref>),
    /// Save the switch of the notifications ([`crate::notify::save`]). Off the UI thread; a
    /// failure is only logged.
    SaveNotifications(bool),
    /// Save the switch of the newer versions; turned on, ask at once
    /// ([`crate::new_version::turn`]). Off the UI thread; a failure is only logged.
    TurnNewVersion(bool),
    /// Save that this newer version is not to be shown again
    /// ([`crate::new_version::save_dismissed`]). Off the UI thread; a failure is only logged.
    DismissVersion(kd_shell::new_version::Version),
    /// Save the namespaces picked for every list, for the context open (off the UI
    /// thread, in `preferences.toml` only; a failure is only logged).
    SaveNamespaces(kd_api::view::NamespaceFilter),
    /// Save the Prometheus of the context open, `None` when it is turned off (off the UI
    /// thread, in `preferences.toml` only; a failure is only logged).
    SavePrometheus(Option<kd_api::usage_history::PrometheusTarget>),
    /// Save the image a debug container just started with (off the UI thread, in
    /// `preferences.toml` only; a failure is only logged).
    SaveDebugImage(String),
    /// Scroll the popover of the namespace token so that its row `index` is visible
    /// (nearest edge).
    RevealNamespaceRow(usize),
    /// Tell the host the palette is open (`true`, its index is kept up to date) or
    /// closed (`false`). Nothing is sent to the cluster.
    PaletteIndex(bool),
    /// Open the preview of the diagnostic report, as "⋯" does.
    OpenDiagnostic,
    /// Open the incident report of this object, `None` for the problem highlighted on the page
    /// of the problems ([`crate::ui::incident`]).
    OpenIncident(Option<ObjectKey>),
    /// Scroll the palette so that its row `index` is visible (nearest edge).
    RevealPaletteRow(usize),
    /// Copy the chain the app already holds for the object of the detail (`y`, the
    /// cause banner, the "⋯" menu), then say so.
    CopyDetailChain,
    /// Scroll the current match of the log search into view, once the log buffer follows
    /// the level filter and the search of the tab (`⇧E` changes the filter).
    ShowLogMatch,
    /// Scroll the row (or group header) with this key into view, at the nearest edge below
    /// the filter row: on the Issues screen ([`crate::issues::stop_key`]), on the page of what
    /// changed, on the one of the access rights ([`crate::access::stops`]), on the right-sizing
    /// page ([`crate::sizing::stops`]), on the one of who can talk to whom
    /// ([`crate::talk::stops`]), on the one before an upgrade ([`crate::upgrade::stops`]), on
    /// the ones of the scans and of the rules ([`crate::scans::stops`]) and on "Compare"
    /// ([`crate::compare::stops`]).
    RevealIssue(String),
    /// Copy the YAML of the unfolded row of the page "Right-sizing", once it is there.
    CopySizing,
    /// Copy the page "Before an upgrade" in Markdown, then say so next to its button.
    CopyUpgrade,
    /// Copy the page "Compare" in Markdown, then say so next to its button.
    CopyCompare,
    /// Copy the tab of the page "Scan results" in Markdown, then say so next to its button.
    CopyScans,
    /// Copy the tab of the page "Compliance" in Markdown, then say so next to its button.
    CopyCompliance,
    /// Save the groups of differences the page "Compare" does not show (off the UI thread, in
    /// `preferences.toml` only; a failure is only logged).
    SaveCompareHidden(std::collections::BTreeSet<kd_api::compare::CompareGroup>),
    /// What the page "All my clusters" asks of its readings ([`crate::clusters::Ask`]).
    Clusters(crate::clusters::Ask),
    /// Open this context (Enter or a click in the picker, a context of the palette):
    /// the pick path of rule L2 ([`crate::live::choose_context`]), which starts the
    /// host of a launch with `--context`, or asks first when a dialog or a chain is
    /// open.
    PickContext(String),
    /// "Open a kubeconfig file…": the open panel of the system, then the file is added
    /// to the kubeconfig files of this run (read with the kubeconfig loader only).
    OpenKubeconfigFile,
    /// Scroll the row of this context of the picker into view, at the nearest edge.
    RevealPickerRow(String),
    /// "Forget" a kubeconfig file opened in the app (the files box of the picker, Enter
    /// on its line): off the UI thread, removed from the preferences and the list read
    /// again; the file on disk is never touched. Nothing is sent.
    ForgetKubeconfigFile(std::path::PathBuf),
    /// Scroll the line of this file of the files box of the picker into view, at the
    /// nearest edge.
    RevealPickerFile(std::path::PathBuf),
    /// Open the settings dialog of the assistant ("Réglages de l'assistant…"), from
    /// what the preferences hold. Nothing is sent.
    OpenAssistantSettings,
    /// Scroll the conversation of the assistant panel to its end (a question was
    /// asked: the list follows its end again).
    FollowAssistant,
    /// "Copier le nom" of the menu of a row: copy this name of an object (a name, never
    /// a value), as the "⋯" menu of the detail copies it.
    CopyName(String),
    /// "Copier les noms" of the checked rows: these names, one per line, then a toast
    /// that says how many.
    CopyNames(String),
}

/// The result of a key.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyOutcome {
    /// The key was used: its default action must be prevented.
    pub handled: bool,
    /// What to do.
    pub effects: Vec<Effect>,
}

impl KeyOutcome {
    /// The key is not used here (it goes on to the webview).
    pub(crate) fn ignored() -> KeyOutcome {
        KeyOutcome::default()
    }

    /// The key is used, with these effects.
    pub(crate) fn handled(effects: Vec<Effect>) -> KeyOutcome {
        KeyOutcome {
            handled: true,
            effects,
        }
    }
}

/// What the reducer reads from the table of the screen.
pub trait NavTable {
    /// Which table.
    fn table_id(&self) -> TableId;
    /// Number of rows of the view.
    fn row_count(&self) -> usize;
    /// The key of row `index`.
    fn key_at(&self, index: usize) -> Option<ObjectKey>;
    /// The index of the row with `key`.
    fn index_of(&self, key: &ObjectKey) -> Option<usize>;
    /// The selection published by the core.
    fn published_selection(&self) -> Option<&ObjectKey>;
    /// The `view_gen` of the view.
    fn view_gen(&self) -> u64;
    /// The `context_gen` of the view.
    fn context_gen(&self) -> u64;
    /// The rows checked, as published by the core.
    fn checks(&self) -> &TableChecks;
    /// Whether the row with `key` is deleted, kept greyed by a frozen order.
    fn is_greyed(&self, _key: &ObjectKey) -> bool {
        false
    }
}

impl<R: HasKey + Clone> NavTable for TableSnapshot<R> {
    fn table_id(&self) -> TableId {
        self.table
    }

    fn row_count(&self) -> usize {
        TableSnapshot::row_count(self)
    }

    fn key_at(&self, index: usize) -> Option<ObjectKey> {
        self.rows.get(index).map(|row| row.key().clone())
    }

    fn index_of(&self, key: &ObjectKey) -> Option<usize> {
        self.position_of(key)
    }

    fn published_selection(&self) -> Option<&ObjectKey> {
        self.selected.as_ref()
    }

    fn view_gen(&self) -> u64 {
        self.view_gen
    }

    fn context_gen(&self) -> u64 {
        self.context_gen
    }

    fn checks(&self) -> &TableChecks {
        &self.checks
    }

    fn is_greyed(&self, key: &ObjectKey) -> bool {
        TableSnapshot::is_greyed(self, key)
    }
}

pub use crate::picker::{close_picker, open_picker};

/// What else the reducer needs to know.
pub struct KeyContext<'a> {
    /// The table of the screen.
    pub table: &'a dyn NavTable,
    /// The rows of the context picker after its filter, in order ([`crate::picker`]).
    pub picker: &'a [crate::picker::RowKey],
    /// The lines of the files box of the picker, in order
    /// ([`crate::picker::file_keys`]); empty while the picker is closed.
    pub picker_files: &'a [crate::picker::FileKey],
    /// What the keyboard moves through in the chain shown, top to bottom
    /// ([`crate::chain::focus_order`]).
    pub chain_focus: &'a [ChainFocus],
    /// What Enter opens on each node of the chain shown
    /// ([`crate::why_chain::node_objects`]: the node on a chain of the core, the cause
    /// on the "Why?" of an Application or a Certificate).
    pub chain_objects: &'a [(ChainFocus, ObjectKey)],
    /// A chain is shown (the Why tab of the drawer, the issue pane), a quiet one too:
    /// `y` copies it.
    pub chain_shown: bool,
    /// The steps of the chain shown when they stand from left to right
    /// ([`crate::why_chain::steps`]), the stops of each top to bottom; empty for a rail.
    pub chain_steps: &'a [Vec<ChainFocus>],
    /// The logs shown in the Logs tab of the detail.
    pub logs: LogsNav<'a>,
    /// The app already holds the chain of the object of the detail (`y` copies it at
    /// once; otherwise the Why tab asks for it first).
    pub known_chain: bool,
    /// Why exec is disabled right now (an identity not confirmed,
    /// [`crate::protected::block_reason`]); `None`: `s` starts an exec.
    pub exec_block: Option<(kd_api::Code, kd_api::Params)>,
    /// Why the edit of the object ⌘E targets is disabled right now (an identity not
    /// confirmed, no connection, a refusal of the host for that object:
    /// [`crate::protected::edit_block`]); `None`: ⌘E opens the editor.
    pub edit_block: Option<(kd_api::Code, kd_api::Params)>,
    /// A dialog the reducer does not hold is open (a dialog of live mode, the
    /// confirmation of a protected action): the window shortcuts are locked.
    pub dialog_open: bool,
    /// The context the picker highlights when ⌘O opens it: the open one, else the
    /// kubeconfig's `current-context` ([`crate::picker::default_highlight`]).
    pub current_context: Option<&'a str>,
    /// The rows of the open command palette ([`crate::palette::rows`]), empty while it
    /// is closed.
    pub palette: &'a [crate::palette::PaletteRow],
    /// The saved views the generic table of the screen announces
    /// ([`crate::lists::kind_views`]); the Pods and ExternalSecrets lists have theirs.
    pub kind_views: &'a [ListView],
    /// The issue list of the Issues screen (the last `IssuesUpdated`), `None` before it
    /// arrives or elsewhere.
    pub issues: Option<&'a kd_api::IssueList>,
    /// The screen shown draws the namespace token
    /// ([`crate::lists::shows_namespace_token`]): ⌘⇧N opens its popover there, the
    /// namespace mode of the palette elsewhere.
    pub namespace_token: bool,
    /// The kinds the cluster serves: an object opened from a chain shows its own list
    /// first ([`crate::palette::list_screen`]).
    pub kinds: &'a kd_api::resources::KindList,
}

/// Applies one key press.
pub fn handle_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    // A modifier pressed alone is the start of a chord or of a capital: it changes
    // nothing (a G sequence goes on through the Shift of its second letter).
    if input.key == KeyName::Modifier {
        return KeyOutcome::ignored();
    }
    // The palette and the sheet come over the picker while it is pinned (no context
    // open): they keep the keys first. Otherwise one of them is open at a time.
    if ui.palette.open {
        return crate::palette::palette_key(ui, input, cx);
    }
    if ui.shortcuts_open {
        return crate::shortcuts::sheet_key(ui, input);
    }
    if ui.picker.open {
        return crate::picker::picker_key(ui, input, cx);
    }
    // The unfolded row of the port-forwards closes on Escape wherever the focus went.
    if input.is(&KeyName::Escape) && ui.port_forward.open.take().is_some() {
        return KeyOutcome::handled(Vec::new());
    }
    // An open "⋯" menu (of the drawer or of the issue pane) closes on Escape wherever
    // the focus went, as a dialog keeps its keys: the window shortcuts it holds come back.
    // In the detail, its own keys close it (the search of the logs keeps its focus).
    if input.is(&KeyName::Escape) && ui.focus != Region::Detail && close_menus(ui) {
        return KeyOutcome::handled(Vec::new());
    }
    // The assistant panel closes on Escape before the drawer or a filter:
    // the focus goes back to its region (the composer closes it itself).
    if input.is(&KeyName::Escape) && ui.assistant.open && !shortcuts_locked(ui, cx) {
        return KeyOutcome::handled(crate::assistant::close(ui));
    }
    // Any key ends a G sequence: the second key is read now or never.
    let go_started = ui.go_pending.take();
    if let Some(chord) = Chord::of(input) {
        if shortcuts_locked(ui, cx) {
            return KeyOutcome::handled(Vec::new());
        }
        return KeyOutcome::handled(chord.run(ui, cx));
    }
    // Cmd+0: the Issues screen, from anywhere (an open detail closes first).
    if input.command && input.digit == Some(0) {
        let target = crate::overview::Target::Screen(Screen::Issues);
        return KeyOutcome::handled(crate::overview::open(ui, target));
    }
    // Cmd+5: the terminal of the panel of the shells, when one is open.
    if crate::shell_panel::enters(input)
        && let Some(effects) = crate::shell_panel::enter(ui)
    {
        return KeyOutcome::handled(effects);
    }
    if input.command
        && let Some(digit) = input.digit
    {
        // A detail stands in the place of the list: Cmd+2 goes to it.
        let region = Region::from_digit(digit).map(|region| match region {
            Region::Table if ui.list_covered() => Region::Detail,
            region => region,
        });
        return match region {
            Some(region) if ui.available_regions().contains(&region) => {
                KeyOutcome::handled(focus_region_and_reveal(ui, region, cx.chain_focus))
            }
            // Cmd+3 with no issue pane: nothing to focus, but the key is ours.
            Some(_) => KeyOutcome::handled(Vec::new()),
            None => KeyOutcome::ignored(),
        };
    }
    // The composer of the assistant types every other key (Tab included: the webview
    // moves the focus).
    if ui.assistant.focused {
        return KeyOutcome::ignored();
    }
    if input.key == KeyName::Tab && !input.command && !input.alt {
        let region = next_region(ui, !input.shift);
        return KeyOutcome::handled(focus_region_and_reveal(ui, region, cx.chain_focus));
    }
    // A detail stands in the place of the list: the keys of the list are its own.
    if ui.focus == Region::Table && ui.list_covered() {
        ui.focus = Region::Detail;
    }
    let table = ui.active_table();
    if ui.focus == Region::Table && ui.table(table).filter_focused {
        return filter_key(ui, input, table);
    }
    if !in_text_field(ui) {
        if let Some(outcome) = go_key(ui, input, cx, go_started) {
            return outcome;
        }
        if input.is_char("?") {
            if shortcuts_locked(ui, cx) {
                return KeyOutcome::handled(Vec::new());
            }
            return KeyOutcome::handled(crate::shortcuts::open_sheet(ui));
        }
        if input.is_char("b") {
            if shortcuts_locked(ui, cx) {
                return KeyOutcome::handled(Vec::new());
            }
            return KeyOutcome::handled(crate::frame::toggle(ui));
        }
    }
    if input.is_char("s")
        && let Some(pod) = exec_target(ui, cx)
    {
        let effects = match (gone(ui, cx, &pod), &cx.exec_block) {
            (Some(gone), _) => vec![gone],
            (None, Some((code, params))) => vec![Effect::ProtectedReason {
                code: *code,
                params: params.clone(),
            }],
            (None, None) => start_exec(ui, table, pod),
        };
        return KeyOutcome::handled(effects);
    }
    // ⇧F: "Redirection de port…" of the open drawer or the selected row (a
    // Pod, Service, Deployment or StatefulSet). It only asks the host, which answers
    // with the dialog (or a toast): nothing starts before its Start.
    let shared = |ui: &UiState, action: ObjectAction| {
        let object = action_target(ui, cx, action)?;
        let command = crate::actions::command(&object, action, ui.language)?;
        Some(gone(ui, cx, &object).unwrap_or(Effect::Send { table, command }))
    };
    if input.is_char("F") && input.shift && !in_text_field(ui) {
        if shortcuts_locked(ui, cx) {
            return KeyOutcome::handled(Vec::new());
        }
        if let Some(effect) = shared(ui, ObjectAction::PortForward) {
            return KeyOutcome::handled(vec![effect]);
        }
    }
    // ⌘⌫ (or the Delete key): "Supprimer…" of the open drawer or the selected row. It only asks
    // the host, which answers with its confirmation popup: nothing is deleted before
    // "Supprimer" of that popup ("Annuler" has the focus, so Enter right after ⌘⌫
    // cancels). A text field keeps it (its own editing), a dialog or a menu holds it.
    if input.command
        && matches!(input.key, KeyName::Backspace | KeyName::Delete)
        && !input.shift
        && !input.alt
        && !in_text_field(ui)
    {
        if shortcuts_locked(ui, cx) {
            return KeyOutcome::handled(Vec::new());
        }
        if let Some(effects) = group_delete(ui, cx) {
            return KeyOutcome::handled(effects);
        }
        if let Some(effect) = shared(ui, ObjectAction::Delete) {
            return KeyOutcome::handled(vec![effect]);
        }
    }
    // ⌘E: "Éditer" of the open drawer or the selected row: its YAML tab in edit mode.
    // Nothing is sent to the cluster before "Vérifier…" of the editor, then the
    // confirmation popup of the host. A text field keeps it, a dialog or a menu holds it;
    // while the edit is disabled it only says why (as `s`).
    if input.command
        && !input.shift
        && !input.alt
        && input.key == KeyName::Char("e".to_string())
        && !in_text_field(ui)
    {
        if shortcuts_locked(ui, cx) {
            return KeyOutcome::handled(Vec::new());
        }
        if let Some(object) = action_target(ui, cx, ObjectAction::Edit) {
            let effects = match (gone(ui, cx, &object), &cx.edit_block) {
                (Some(gone), _) => vec![gone],
                (None, Some((code, params))) => vec![Effect::ProtectedReason {
                    code: *code,
                    params: params.clone(),
                }],
                (None, None) => crate::edit::start(ui, table, object),
            };
            return KeyOutcome::handled(effects);
        }
    }
    // ⌘S on the Files tab: the row of the keyboard goes to this computer.
    if input.command
        && !input.shift
        && !input.alt
        && input.key == KeyName::Char("s".to_string())
        && ui.focus == Region::Detail
        && !in_text_field(ui)
        && !shortcuts_locked(ui, cx)
        && crate::pod_files::shows_folder(ui)
    {
        return KeyOutcome::handled(vec![Effect::CopyFile]);
    }
    // ⇧F10 or the context-menu key: the menu of the selected row (on the Issues screen,
    // of the cause of the issue highlighted), as "⋮" and a right-click open it.
    if crate::row_menu::is_menu_key(input) && ui.focus == Region::Table && !in_text_field(ui) {
        if shortcuts_locked(ui, cx) {
            return KeyOutcome::handled(Vec::new());
        }
        if let Some(menu) = row_menu_target(ui, cx) {
            // The selected row comes into view (the wheel may have scrolled it away):
            // the menu is drawn at its row.
            let reveal = menu
                .issue
                .is_none()
                .then(|| cx.table.index_of(&menu.key))
                .flatten()
                .map(|index| Effect::RevealRow {
                    table: menu.table,
                    index,
                });
            let mut effects = crate::row_menu::open(ui, menu);
            effects.extend(reveal);
            return KeyOutcome::handled(effects);
        }
    }
    match ui.focus {
        Region::Sidebar => sidebar_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Overview => crate::overview::overview_key(ui, input),
        Region::Table if ui.screen == Screen::Issues => crate::issues::list_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Changes => crate::changes::list_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Access => crate::access::list_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Sizing => crate::sizing::list_key(ui, input),
        Region::Table if ui.screen == Screen::Scans => crate::scans::list_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Compliance => {
            crate::compliance::list_key(ui, input, cx)
        }
        Region::Table if ui.screen == Screen::Talk => crate::talk::list_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Upgrade => crate::upgrade::list_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Compare => crate::compare::list_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Clusters => crate::clusters::list_key(ui, input),
        Region::Table if ui.screen == Screen::PortForwards => {
            crate::port_forward::page_key(&mut ui.port_forward, input)
        }
        Region::Table => table_key(ui, input, cx),
        // The issue pane is the one region 3.
        Region::Chain => crate::issues::pane_key(ui, input, cx),
        Region::Detail => detail_key(ui, input, cx),
    }
}

/// A command chord of the window: ⌘K, ⌘O, ⌘⇧N by the produced character, ⌘[ by the
/// produced `[` or the physical key right of P (Ctrl outside macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chord {
    /// ⌘K: the command palette.
    Palette,
    /// ⌘O: the context picker.
    Picker,
    /// ⌘⇧N: the palette on the namespaces of the list shown.
    Namespaces,
    /// ⌘[: back one place.
    Back,
    /// ⌘J: the assistant panel opens, or closes.
    Assistant,
}

impl Chord {
    fn of(input: &KeyInput) -> Option<Chord> {
        if !input.command {
            return None;
        }
        // `[` needs Alt and Shift on some layouts (⌥⇧( on a French Mac); the physical
        // key of the US `[` (the dead ^ of a French Mac) is ⌘[ too, without Shift or
        // Alt (⌘⇧[ and ⌘⌥[ belong to the system).
        let bracket = matches!(&input.key, KeyName::Char(text) if text == "[");
        if bracket || (input.bracket_key && !input.shift && !input.alt) {
            return Some(Chord::Back);
        }
        if input.alt {
            return None;
        }
        let KeyName::Char(text) = &input.key else {
            return None;
        };
        match (text.to_lowercase().as_str(), input.shift) {
            ("k", false) => Some(Chord::Palette),
            ("o", false) => Some(Chord::Picker),
            ("n", true) => Some(Chord::Namespaces),
            ("j", false) => Some(Chord::Assistant),
            _ => None,
        }
    }

    fn run(self, ui: &mut UiState, cx: &KeyContext<'_>) -> Vec<Effect> {
        match self {
            Chord::Palette => crate::palette::open_palette(ui, crate::palette::PaletteMode::Search),
            Chord::Namespaces if cx.namespace_token => crate::lists::open_namespace_menu(ui),
            Chord::Namespaces => {
                crate::palette::open_palette(ui, crate::palette::PaletteMode::Namespace)
            }
            Chord::Picker => open_picker(ui, cx.current_context.map(str::to_string)),
            Chord::Back => go_back(ui),
            Chord::Assistant => crate::assistant::toggle(ui),
        }
    }
}

/// Whether `input` is ⌘⇧N (Ctrl+Shift+N outside macOS), the namespaces of the list.
pub fn is_namespace_chord(input: &KeyInput) -> bool {
    matches!(Chord::of(input), Some(Chord::Namespaces))
}

/// Whether `input` is a command shortcut of the window: ⌘K, ⌘O, ⌘⇧N, ⌘[, ⌘J, ⌘0 to ⌘9 (Ctrl
/// outside macOS). The command palette holds them while it is open and lets every other
/// command chord reach its field (⌘A, ⌘⌫, ⌘←…).
pub fn is_window_chord(input: &KeyInput) -> bool {
    Chord::of(input).is_some() || (input.command && input.digit.is_some())
}

/// Whether the window shortcuts (⌘K, `?`, ⌘O, ⌘⇧N, ⌘J, the G keys, ⌘[) are locked: a
/// protected flow is under way (the exec waiting for its detail, the container
/// chooser, a confirmation), or a dialog, a menu or the unfolded row of a port-forward
/// is open. The same lock as the language button of the sidebar foot.
pub fn shortcuts_locked(ui: &UiState, cx: &KeyContext<'_>) -> bool {
    cx.dialog_open
        || ui.protected.exec_pending.is_some()
        || ui.protected.chooser.is_some()
        || ui.port_forward.open.is_some()
        || ui.diagnostic.is_some()
        || ui.incident.is_some()
        || ui.assistant.settings.is_some()
        || ui.prometheus_setting.is_some()
        || ui.language_menu.open
        || ui.namespace_menu.is_some()
        || ui.access.menu.is_some()
        || ui.talk.menu.is_some()
        || ui.compare.menu.is_some()
        || ui.columns.menu.is_some()
        || ui.more_menu
        || ui.pane.menu
        || ui.row_menu.is_some()
        || ui
            .detail
            .as_ref()
            .is_some_and(|detail| detail.menu || detail.why_menu || detail.mode_menu)
        || ui.picker.open
}

/// Whether the focus is in a text field the reducer knows of: the filter of the list,
/// the search of the logs or its container selector, the editor of the YAML tab, the
/// composer of the assistant (their keys type). The palette, the picker and the
/// confirmation keep their keys before this is asked.
pub fn in_text_field(ui: &UiState) -> bool {
    if ui.assistant.focused || crate::clusters::typing(ui) {
        return true;
    }
    if ui.focus == Region::Table && ui.table(ui.active_table()).filter_focused {
        return true;
    }
    ui.focus == Region::Detail && ui.detail.as_ref().is_some_and(DetailUi::typing)
}

/// G then I, C, P, E, O or A within [`crate::state::GO_WINDOW`]: Issues, what changed, Pods,
/// External Secrets, the dashboard or all the clusters. G starts the sequence (`started`: when the G before this
/// key was pressed); any other key ends it (and then does what it does alone). `None`:
/// not a key of the sequence.
fn go_key(
    ui: &mut UiState,
    input: &KeyInput,
    cx: &KeyContext<'_>,
    started: Option<std::time::Instant>,
) -> Option<KeyOutcome> {
    let now = ui.clock.now();
    if let Some(at) = started
        && now.saturating_duration_since(at) <= crate::state::GO_WINDOW
    {
        let screen = if input.is_char("p") || input.is_char("P") {
            Some(Screen::Pods)
        } else if input.is_char("e") || input.is_char("E") {
            Some(Screen::ExternalSecrets)
        } else if input.is_char("o") || input.is_char("O") {
            Some(Screen::Overview)
        } else if input.is_char("i") || input.is_char("I") {
            Some(Screen::Issues)
        } else if input.is_char("c") || input.is_char("C") {
            Some(Screen::Changes)
        } else if input.is_char("a") || input.is_char("A") {
            Some(Screen::Clusters)
        } else {
            None
        };
        if let Some(screen) = screen {
            if shortcuts_locked(ui, cx) {
                return Some(KeyOutcome::handled(Vec::new()));
            }
            return Some(KeyOutcome::handled(go_to(ui, screen)));
        }
    }
    if input.is_char("g") || input.is_char("G") {
        if !shortcuts_locked(ui, cx) {
            ui.go_pending = Some(now);
        }
        return Some(KeyOutcome::handled(Vec::new()));
    }
    None
}

/// Shows `screen` as its sidebar entry does: an open detail closes, the sidebar cursor
/// follows, the list takes the focus.
pub fn go_to(ui: &mut UiState, screen: Screen) -> Vec<Effect> {
    let mut effects = show_screen(ui, screen);
    // The entry of the page of what changed shows the whole page.
    if screen == Screen::Changes {
        crate::changes::leave_failure(ui);
    }
    // The entry of the access rights asks who has a right.
    if screen == Screen::Access {
        crate::access::set_tab(ui, crate::access::AccessTab::Who);
    }
    ui.sidebar_cursor = screen.entry().into();
    effects.extend(focus_region(ui, Region::Table));
    effects
}

/// ⌘[: back to the last place of the navigation history that is not the place shown
/// (a screen, or the detail of an object over it, opened on its Overview tab). Going
/// back is not itself a navigation: it adds nothing to the history.
pub fn go_back(ui: &mut UiState) -> Vec<Effect> {
    let current = ui.place();
    let mut history = std::mem::take(&mut ui.history);
    let target = loop {
        match history.pop() {
            Some(place) if place == current => continue,
            other => break other,
        }
    };
    let Some(target) = target else {
        ui.history = history;
        return Vec::new();
    };
    let mut effects = Vec::new();
    if ui.screen != target.screen {
        let changes = ui.changes.clone();
        effects.extend(go_to(ui, target.screen));
        // Back to the page of what changed as it was, around a failure too.
        ui.changes = changes;
    }
    // Back to what the page of the access rights asked.
    if let Some(left) = target.access {
        ui.access = left.restored();
    }
    // Back to what the page "Who can talk to whom" asked.
    if let Some(left) = target.talk {
        ui.talk = left.restored();
    }
    match target.detail {
        Some(key) => {
            // The row of the drawer is selected again in its list.
            let list = ui.screen.has_table().then_some(ui.screen);
            effects.extend(crate::drawer::show_list_of(ui, list, &key));
            let table = ui.active_table();
            effects.extend(open_detail(ui, table, key, DetailTab::Overview));
        }
        None => effects.extend(close_detail(ui)),
    }
    ui.history = history;
    effects
}

/// Moves the focus to `region`.
pub fn focus_region(ui: &mut UiState, region: Region) -> Vec<Effect> {
    if region == Region::Chain && !ui.pane_visible() {
        return Vec::new();
    }
    // A detail stands in the place of the list: it takes the focus the list would.
    let region = if region == Region::Table && ui.list_covered() {
        Region::Detail
    } else {
        region
    };
    // A "⋯" menu closes when the focus leaves its region (Tab, ⌘1…⌘4, a click on the
    // sidebar): it never holds the window shortcuts from a region the user left. So
    // does the unfolded row of a port-forward, whatever the region, and the menu of a
    // row.
    ui.port_forward.open = None;
    ui.row_menu = None;
    // An enlarged panel of shells would hide the region.
    ui.shells.tall &= region == Region::Sidebar;
    if region != Region::Detail
        && let Some(detail) = ui.detail.as_mut()
    {
        detail.menu = false;
        detail.why_menu = false;
        detail.mode_menu = false;
    }
    // The "⋯" of the issue pane closes when the list takes the focus back.
    if !matches!(region, Region::Table | Region::Chain)
        || (ui.screen == Screen::Issues && region == Region::Table)
    {
        ui.pane.menu = false;
    }
    ui.focus = region;
    let table = ui.active_table();
    ui.table_mut(table).filter_focused = false;
    if region == Region::Sidebar {
        ui.sidebar_cursor = ui.screen.entry().into();
    }
    vec![Effect::Focus(FocusTarget::of_region(region))]
}

/// After a key that picks a tab, a saved view, a period, a version or a level: the rows have the
/// keyboard (the detail in their place, or the pane of the problem it was in), so that no ring
/// stays on the choice that was clicked before.
pub fn focus_after_pick(ui: &mut UiState) -> Vec<Effect> {
    let region = if ui.focus == Region::Chain && ui.pane_visible() {
        Region::Chain
    } else {
        Region::Table
    };
    focus_region(ui, region)
}

/// After a click on a button that goes away with what it closes (a toast, a banner, a row): the
/// region of the state has the keyboard back.
pub fn focus_back(ui: &UiState) -> Vec<Effect> {
    vec![Effect::Focus(FocusTarget::of_region(ui.focus))]
}

/// [`focus_region`] from the keyboard: entering a chain (the issue pane, the Why tab of
/// the drawer) also scrolls its keyboard cursor into view (rule R3) when it gets the
/// focus.
fn focus_region_and_reveal(ui: &mut UiState, region: Region, order: &[ChainFocus]) -> Vec<Effect> {
    let mut effects = focus_region(ui, region);
    let on_why = ui
        .detail
        .as_ref()
        .is_some_and(|detail| detail.tab == DetailTab::Why);
    let chain = match region {
        Region::Chain => true,
        Region::Detail => on_why,
        Region::Sidebar | Region::Table => false,
    };
    if ui.focus == region
        && chain
        && let Some(item) = crate::chain::focused_item(chain_cursor(ui), order)
    {
        effects.push(Effect::RevealChainItem(item));
    }
    effects
}

/// Closes the "⋯" menus of the drawer and of the issue pane, the menu of a row and the
/// unfolded row of a port-forward; whether one was open.
fn close_menus(ui: &mut UiState) -> bool {
    let detail = ui.detail.as_mut().is_some_and(|detail| {
        let open = detail.menu || detail.why_menu || detail.mode_menu;
        detail.menu = false;
        detail.why_menu = false;
        detail.mode_menu = false;
        open
    });
    let pane = std::mem::replace(&mut ui.pane.menu, false);
    let forward = ui.port_forward.open.take().is_some();
    let row = ui.row_menu.take().is_some();
    detail || pane || forward || row
}

/// The next (or previous) open region in Tab order, wrapping around.
fn next_region(ui: &UiState, forward: bool) -> Region {
    let regions = ui.available_regions();
    let count = regions.len();
    let current = regions
        .iter()
        .position(|region| *region == ui.focus)
        .unwrap_or(0);
    let next = if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    };
    regions[next]
}

/// Keys while the filter field has the focus (on the Issues screen, its search field).
fn filter_key(ui: &mut UiState, input: &KeyInput, table: TableId) -> KeyOutcome {
    if input.is(&KeyName::Escape) && ui.screen == Screen::Issues {
        ui.table_mut(table).filter_focused = false;
        ui.issues.search.clear();
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Table)]);
    }
    if input.is(&KeyName::Escape) {
        let state = ui.table_mut(table);
        state.filter_focused = false;
        let mut effects = Vec::new();
        if !state.filter_draft.is_empty() {
            state.filter_draft.clear();
            effects.push(set_filter(table, ""));
        }
        effects.push(Effect::Focus(FocusTarget::Table));
        return KeyOutcome::handled(effects);
    }
    if input.is(&KeyName::Enter) {
        ui.table_mut(table).filter_focused = false;
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Table)]);
    }
    // Everything else types into the field.
    KeyOutcome::ignored()
}

/// Keys while the sidebar has the focus. `1` to `4` show a saved view of the list on
/// screen, as from the list (its tabs are in the main bar; not under a detail,
/// which hides them).
fn sidebar_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    if ui.screen == Screen::Issues
        && ui.detail.is_none()
        && let Some(index) = crate::lists::digit(input)
    {
        if let Some(tab) = crate::issues::IssueTab::ALL.get(index) {
            crate::issues::set_tab(ui, *tab, cx.issues);
        }
        return KeyOutcome::handled(Vec::new());
    }
    if ui.screen == Screen::Changes
        && ui.detail.is_none()
        && let Some(tab) = crate::changes::tab_key(input)
    {
        if ui.changes.focus.is_none() {
            crate::changes::set_tab(ui, tab);
        }
        return KeyOutcome::handled(Vec::new());
    }
    if ui.screen == Screen::Access
        && ui.detail.is_none()
        && let Some(tab) = crate::access::tab_key(input)
    {
        crate::access::set_tab(ui, tab);
        return KeyOutcome::handled(Vec::new());
    }
    if ui.screen == Screen::Talk
        && ui.detail.is_none()
        && let Some(tab) = crate::talk::tab_key(input)
    {
        crate::talk::set_tab(ui, tab);
        return KeyOutcome::handled(Vec::new());
    }
    if ui.screen == Screen::Sizing
        && ui.detail.is_none()
        && let Some(tab) = crate::sizing::tab_key(input)
    {
        crate::sizing::set_tab(ui, tab);
        return KeyOutcome::handled(Vec::new());
    }
    if ui.screen == Screen::Compliance
        && ui.detail.is_none()
        && let Some(tab) = crate::compliance::tab_key(input)
    {
        crate::compliance::set_tab(ui, tab);
        return KeyOutcome::handled(Vec::new());
    }
    if ui.screen == Screen::Upgrade
        && ui.detail.is_none()
        && let Some(tab) = crate::upgrade::tab_key(input)
    {
        crate::upgrade::set_tab(ui, tab);
        return KeyOutcome::handled(Vec::new());
    }
    if ui.screen == Screen::Compare
        && ui.detail.is_none()
        && let Some(side) = crate::compare::side_key(input)
    {
        return KeyOutcome::handled(crate::compare::toggle_menu(ui, side));
    }
    if ui.screen != Screen::Overview
        && !ui.list_covered()
        && let Some(index) = crate::lists::digit(input)
    {
        let views = crate::lists::views(ui.screen, cx.kind_views);
        let table = ui.active_table();
        return KeyOutcome::handled(crate::lists::set_view_at(ui, table, &views, index));
    }
    if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        ui.sidebar_cursor = ui.kinds.step(&ui.sidebar_cursor, true);
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        ui.sidebar_cursor = ui.kinds.step(&ui.sidebar_cursor, false);
        return KeyOutcome::handled(Vec::new());
    }
    match ui.sidebar_cursor.clone() {
        SidebarStop::Screen(screen) if input.is(&KeyName::Enter) => {
            KeyOutcome::handled(go_to(ui, screen))
        }
        // In the rail a section is one icon: Enter unfolds the sidebar on it, as a click
        // does (O9).
        SidebarStop::Section(category) if input.is(&KeyName::Enter) && crate::frame::folded(ui) => {
            KeyOutcome::handled(crate::frame::unfold_on(ui, category))
        }
        // A section title: Enter opens or folds it, → opens it, ← folds it; the
        // cursor stays on the title (j then walks into its kinds).
        SidebarStop::Section(category) => {
            let Some(fold) = fold_key(input, ui.kinds.folded.contains(&category)) else {
                return KeyOutcome::ignored();
            };
            if fold {
                ui.kinds.folded.insert(category);
            } else {
                ui.kinds.folded.remove(&category);
            }
            KeyOutcome::handled(Vec::new())
        }
        // The caption of a custom resource group: the same keys open or fold it, as a
        // click on it does.
        SidebarStop::Group(group) => {
            let Some(fold) = fold_key(input, !ui.kinds.open_groups.contains(&group)) else {
                return KeyOutcome::ignored();
            };
            if fold {
                ui.kinds.open_groups.remove(&group);
            } else {
                ui.kinds.open_groups.insert(group);
            }
            KeyOutcome::handled(Vec::new())
        }
        SidebarStop::Screen(_) => KeyOutcome::ignored(),
    }
}

/// What a key does on a sidebar title or group caption that is `folded`: Enter folds or
/// opens it, → opens it, ← folds it (`Some(true)`: fold); any other key, nothing.
fn fold_key(input: &KeyInput, folded: bool) -> Option<bool> {
    if input.is(&KeyName::Enter) {
        Some(!folded)
    } else if input.is(&KeyName::ArrowRight) {
        Some(false)
    } else if input.is(&KeyName::ArrowLeft) {
        Some(true)
    } else {
        None
    }
}

/// Shows `screen` (sidebar): an open drawer closes first (it belongs to the list it
/// was opened on). A generic kind opens its table (`OpenKind`); leaving it closes
/// the table (`CloseKind`, its watch stops a little later).
pub fn show_screen(ui: &mut UiState, screen: Screen) -> Vec<Effect> {
    let before = ui.place();
    let mut effects = Vec::new();
    // A copy of a chain asked from the palette waits for the screen it was asked on.
    ui.chain_copy_pending = None;
    let previous = ui.screen;
    let leaving_issues = previous == Screen::Issues && screen != previous;
    if ui.detail.is_some() {
        // Leaving the Issues screen: the `CloseDetail` of the detail stops the detail
        // its `w` asked for too, nothing is asked again.
        if leaving_issues {
            ui.issues.why = None;
            ui.issues.detail_sent = None;
        }
        effects = close_detail(ui);
    }
    if leaving_issues {
        effects.extend(crate::issues::close_why(ui));
    }
    ui.show_screen(screen);
    // The generic tables open their kind; leaving them for another screen closes it.
    // The namespaces picked for every list stay: the host keeps them for the next kind.
    match (previous.kind(), screen.kind()) {
        (_, Some(kind)) if previous != screen => {
            ui.resources = crate::state::TableUi {
                viewport_height: ui.resources.viewport_height,
                viewport_width: ui.resources.viewport_width,
                resized: ui.resources.resized,
                ..crate::state::TableUi::default()
            };
            effects.push(Effect::Send {
                table: TableId::Resources,
                command: Command::OpenKind { kind },
            });
        }
        (Some(_), None) => effects.push(Effect::Send {
            table: TableId::Resources,
            command: Command::CloseKind,
        }),
        _ => {}
    }
    ui.note_navigation(before);
    effects
}

/// The object ⌘⌫ asks to delete and `⇧F` to forward: the object of the drawer when it
/// has the focus (not while a field of its Logs tab is typed in), otherwise the
/// selected row of the list shown. Never the sidebar, the Issues or dashboard rows (not
/// objects), the issue pane (its nodes are other objects).
pub fn object_target(ui: &UiState, cx: &KeyContext<'_>) -> Option<ObjectKey> {
    match ui.focus {
        Region::Detail => {
            let detail = ui.detail.as_ref()?;
            (!detail.typing()).then(|| detail.key.clone())
        }
        Region::Table | Region::Chain
            if matches!(
                ui.screen,
                Screen::Overview
                    | Screen::Issues
                    | Screen::Changes
                    | Screen::Access
                    | Screen::Sizing
                    | Screen::Scans
                    | Screen::Compliance
                    | Screen::Talk
                    | Screen::Upgrade
                    | Screen::Compare
                    | Screen::Clusters
                    | Screen::PortForwards
            ) =>
        {
            None
        }
        Region::Table => {
            let table = cx.table.table_id();
            ui.table(table)
                .displayed_selection(cx.table.published_selection())
        }
        Region::Sidebar | Region::Chain => None,
    }
}

/// The object of [`object_target`] when its kind has `action` ([`crate::actions::has`]:
/// never an owner, which has no API path; a port-forward only on a Pod, Service,
/// Deployment or StatefulSet).
pub fn action_target(ui: &UiState, cx: &KeyContext<'_>, action: ObjectAction) -> Option<ObjectKey> {
    object_target(ui, cx).filter(|key| crate::actions::has(key, action))
}

/// Whether the rows of a list are on screen: the only place where rows are checked. Not
/// the dashboard, the issues, the port-forwards, nor under a drawer that takes the whole
/// panel.
fn rows_shown(ui: &UiState) -> bool {
    !ui.list_covered()
        && !matches!(
            ui.screen,
            Screen::Overview
                | Screen::Issues
                | Screen::Changes
                | Screen::Access
                | Screen::Sizing
                | Screen::Scans
                | Screen::Compliance
                | Screen::Talk
                | Screen::Upgrade
                | Screen::Compare
                | Screen::Clusters
                | Screen::PortForwards
        )
}

/// ⌘⌫ in a list with two rows checked or more: the delete of the group, when the
/// selected row is one of them, or when there is none. A selected row that is not
/// checked keeps ⌘⌫ for itself: the group is then deleted from its bar.
fn group_delete(ui: &mut UiState, cx: &KeyContext<'_>) -> Option<Vec<Effect>> {
    if ui.focus != Region::Table || !rows_shown(ui) {
        return None;
    }
    let state = ui.table(cx.table.table_id());
    let checks = state.checks(cx.table.checks());
    let selected = state.displayed_selection(cx.table.published_selection());
    if !checks.many() || selected.is_some_and(|key| !checks.contains(&key)) {
        return None;
    }
    Some(crate::group::run_group(ui, cx.table, ObjectAction::Delete))
}

/// The menu ⇧F10 opens, with its cursor on the first item: the menu of the selected
/// row of the list shown, or, on the Issues screen, of the cause of the issue
/// highlighted (not a group header, not an owner the app cannot open). `None` on the
/// dashboard, the page of the port-forwards, or with no row selected.
fn row_menu_target(ui: &UiState, cx: &KeyContext<'_>) -> Option<crate::row_menu::RowMenu> {
    if ui.list_covered() {
        return None;
    }
    let mut menu = match ui.screen {
        Screen::Overview
        | Screen::Changes
        | Screen::Access
        | Screen::Sizing
        | Screen::Scans
        | Screen::Compliance
        | Screen::Talk
        | Screen::Upgrade
        | Screen::Compare
        | Screen::Clusters
        | Screen::PortForwards => return None,
        Screen::Issues => {
            if ui.issues.header.is_some() {
                return None;
            }
            let issue = crate::issues::shown(cx.issues, &ui.issues)?;
            crate::issues::row_menu(issue)?
        }
        _ => {
            let table = cx.table.table_id();
            let key = ui
                .table(table)
                .displayed_selection(cx.table.published_selection())?;
            crate::row_menu::RowMenu {
                chain: ui.screen.has_chain(),
                group: crate::row_menu::is_group(ui, cx.table, &key),
                ..crate::row_menu::RowMenu::new(key, table)
            }
        }
    };
    menu.cursor = Some(0);
    Some(menu)
}

/// What the key of an action says in its place when `object` left the cluster with its detail
/// open, or its row still in the list; `None`: it did not.
fn gone(ui: &UiState, cx: &KeyContext<'_>, object: &ObjectKey) -> Option<Effect> {
    let detail = ui.detail.as_ref();
    let open = detail.is_some_and(|detail| detail.gone && &detail.key == object);
    (open || cx.table.is_greyed(object)).then(|| Effect::ProtectedReason {
        code: kd_api::Code::ProtectedObjectGone,
        params: kd_api::Params::new(),
    })
}

/// The Pod `s` opens a shell in (like k9s): the selected row of the Pods
/// table, the Pod of the drawer, or a Pod node of the chain of the issue pane (the
/// focused node, else the starting point). `None` elsewhere: `s` does nothing.
fn exec_target(ui: &UiState, cx: &KeyContext<'_>) -> Option<ObjectKey> {
    let pod = match ui.focus {
        Region::Sidebar => None,
        // The dashboard and the page of the port-forwards have no row.
        Region::Table
            if matches!(
                ui.screen,
                Screen::Overview
                    | Screen::Changes
                    | Screen::Access
                    | Screen::Sizing
                    | Screen::Scans
                    | Screen::Compliance
                    | Screen::Talk
                    | Screen::Upgrade
                    | Screen::Compare
                    | Screen::Clusters
                    | Screen::PortForwards
            ) =>
        {
            None
        }
        // The Issues screen: the Pod of the chain of the issue highlighted (its start).
        Region::Table if ui.screen == Screen::Issues => chain_exec_target(
            None,
            cx.chain_focus,
            cx.chain_objects,
            issue_chain_start(ui, cx).as_ref(),
        ),
        Region::Chain if ui.screen == Screen::Issues => chain_exec_target(
            ui.issues.cursor,
            cx.chain_focus,
            cx.chain_objects,
            issue_chain_start(ui, cx).as_ref(),
        ),
        Region::Table if cx.table.table_id() == TableId::Pods => ui
            .table(TableId::Pods)
            .displayed_selection(cx.table.published_selection()),
        Region::Table => None,
        Region::Detail => {
            let detail = ui.detail.as_ref()?;
            // A form control of the Logs tab, or the editor of the YAML tab, takes the
            // typed letters.
            (!detail.typing()).then(|| detail.key.clone())
        }
        Region::Chain => None,
    };
    pod.filter(|key| key.kind == Kind::Pod)
}

/// The start of the chain of the core of the issue highlighted on the Issues screen
/// (the pane shows it; an Application or a Certificate has none).
fn issue_chain_start(ui: &UiState, cx: &KeyContext<'_>) -> Option<ObjectKey> {
    crate::issues::shown(cx.issues, &ui.issues)?
        .chain
        .as_ref()
        .map(|chain| chain.start.clone())
}

/// The Pod `s` opens a shell in from the chain of the core shown in the issue pane, and
/// the one its "Open a shell" offers: the focused node when it is a Pod (none when it is
/// not); with the cursor on a group header, on "Autres pistes", or not moved yet, the
/// start when it is a Pod.
pub fn chain_exec_target(
    cursor: Option<ChainFocus>,
    order: &[ChainFocus],
    objects: &[(ChainFocus, ObjectKey)],
    start: Option<&ObjectKey>,
) -> Option<ObjectKey> {
    let pod = match crate::chain::focused_item(cursor, order) {
        Some(focus @ ChainFocus::Node(_)) => objects
            .iter()
            .find(|(candidate, _)| *candidate == focus)
            .map(|(_, key)| key.clone()),
        _ => start.cloned(),
    };
    pod.filter(|key| key.kind == Kind::Pod)
}

/// Starts an exec into `pod` (`s`, "Terminal", "Shell"): its detail opens (the
/// container chooser needs its containers and default container), then the chooser
/// opens once the detail is there ([`crate::protected::open_pending_exec`]).
pub fn start_exec(ui: &mut UiState, table: TableId, pod: ObjectKey) -> Vec<Effect> {
    let open = ui.detail.as_ref().is_some_and(|detail| detail.key == pod);
    let effects = if open {
        Vec::new()
    } else {
        open_detail(ui, table, pod.clone(), DetailTab::Overview)
    };
    ui.protected.chooser = None;
    ui.protected.exec_pending = Some(pod);
    effects
}

/// Keys while the table rows have the focus.
fn table_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    let view = cx.table;
    let table = view.table_id();
    if let Some(outcome) = check_key(ui, input, cx) {
        return outcome;
    }
    if input.is_char("/") {
        ui.table_mut(table).filter_focused = true;
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Filter)]);
    }
    if input.is_char("R") {
        return KeyOutcome::handled(vec![Effect::Send {
            table,
            command: Command::Reorder { table },
        }]);
    }
    if input.is_char("c") {
        // The column chooser of the list ("Colonnes").
        return KeyOutcome::handled(crate::columns::open_menu(ui));
    }
    if let Some(index) = crate::lists::digit(input) {
        let views = crate::lists::views(ui.screen, cx.kind_views);
        let mut effects = crate::lists::set_view_at(ui, table, &views, index);
        if index < views.len() {
            effects.extend(focus_after_pick(ui));
        }
        return KeyOutcome::handled(effects);
    }
    // `w`: the "Why?" of the selected row, in the Why tab of its drawer (a Pod, an
    // ExternalSecret, a Service, an Ingress, an HTTPRoute).
    // `l`: the logs of a Pod, or of the Pods of a workload.
    let detail_tab = if input.is(&KeyName::Enter) || input.is_char("d") {
        Some(DetailTab::Overview)
    } else if input.is_char("l")
        && ui
            .table(table)
            .displayed_selection(view.published_selection())
            .is_some_and(|key| crate::actions::has_logs(&key))
    {
        Some(DetailTab::Logs)
    } else if input.is_char("w") && ui.screen.has_why() {
        Some(DetailTab::Why)
    } else {
        None
    };
    if let Some(tab) = detail_tab {
        let selected = ui
            .table(table)
            .displayed_selection(view.published_selection());
        return match selected {
            Some(key) => KeyOutcome::handled(open_detail(ui, table, key, tab)),
            None => KeyOutcome::ignored(),
        };
    }
    if input.is(&KeyName::Escape) {
        // The checked rows go first: a group must never outlive the wish to leave it.
        // Then the filter is cleared.
        if rows_shown(ui)
            && let Some(effects) = crate::checks::clear(ui, view)
        {
            return KeyOutcome::handled(effects);
        }
        let state = ui.table_mut(table);
        if state.filter_draft.is_empty() {
            return KeyOutcome::ignored();
        }
        state.filter_draft.clear();
        return KeyOutcome::handled(vec![set_filter(table, "")]);
    }
    let state = ui.table(table);
    let checking = state.checks(view.checks()).any();
    let height = crate::table::free_height(state.viewport_height, checking);
    match step_of(input, height) {
        Some(step) => KeyOutcome::handled(move_selection(ui, view, step)),
        None => KeyOutcome::ignored(),
    }
}

/// The keys that check rows: `x`, ⇧↓, ⇧↑ and ⌘A. `None`: another key. A dialog or a menu
/// holds them.
fn check_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> Option<KeyOutcome> {
    let extend = input.shift && (input.is(&KeyName::ArrowDown) || input.is(&KeyName::ArrowUp));
    let all = input.command
        && !input.shift
        && !input.alt
        && matches!(&input.key, KeyName::Char(text) if text.eq_ignore_ascii_case("a"));
    let one = input.is_char("x");
    if !(extend || all || one) || !rows_shown(ui) {
        return None;
    }
    if shortcuts_locked(ui, cx) {
        return Some(KeyOutcome::handled(Vec::new()));
    }
    let view = cx.table;
    let effects = if all {
        crate::checks::check_shown(ui, view)
    } else if one {
        // A key held down would check and uncheck in turn.
        if input.repeat {
            Vec::new()
        } else {
            crate::checks::toggle_current(ui, view)
        }
    } else {
        let current = ui
            .table(view.table_id())
            .displayed_selection(view.published_selection())
            .and_then(|key| view.index_of(&key));
        match current {
            // With no current row, as ↓ and ↑: the first row, not checked.
            None => move_selection(ui, view, Step::By(1)),
            Some(index) => {
                match crate::checks::extend(ui, view, index, input.key == KeyName::ArrowDown) {
                    Some((target, key, mut effects)) => {
                        effects.extend(select_row(ui, view, target, key));
                        effects
                    }
                    None => Vec::new(),
                }
            }
        }
    };
    Some(KeyOutcome::handled(effects))
}

/// The move of the selection of a key: j/k and the arrows by one row, the page keys
/// by a page, Home and End to the ends.
fn step_of(input: &KeyInput, viewport_height: f64) -> Option<Step> {
    let page = crate::table::page_rows(viewport_height);
    if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        Some(Step::By(1))
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        Some(Step::By(-1))
    } else if input.is(&KeyName::PageDown) {
        Some(Step::By(page_offset(page)))
    } else if input.is(&KeyName::PageUp) {
        Some(Step::By(-page_offset(page)))
    } else if input.is(&KeyName::Home) {
        Some(Step::First)
    } else if input.is(&KeyName::End) {
        Some(Step::Last)
    } else {
        None
    }
}

/// A move of the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// By this many rows (negative: up), stopping at both ends.
    By(isize),
    /// To the first row.
    First,
    /// To the last row.
    Last,
}

fn page_offset(page: usize) -> isize {
    isize::try_from(page).unwrap_or(isize::MAX)
}

/// Moves the selection of `view` by `step`. With nothing selected, any move selects the
/// first row. j/k stop at both ends.
fn move_selection(ui: &mut UiState, view: &dyn NavTable, step: Step) -> Vec<Effect> {
    let count = view.row_count();
    if count == 0 {
        return Vec::new();
    }
    let table = view.table_id();
    let current = ui
        .table(table)
        .displayed_selection(view.published_selection())
        .and_then(|key| view.index_of(&key));
    let target = match (current, step) {
        (None, Step::Last) => count - 1,
        (None, _) | (_, Step::First) => 0,
        (Some(_), Step::Last) => count - 1,
        (Some(index), Step::By(offset)) => index.saturating_add_signed(offset).min(count - 1),
    };
    if current == Some(target) {
        return Vec::new();
    }
    match view.key_at(target) {
        Some(key) => select_row(ui, view, target, key),
        None => Vec::new(),
    }
}

/// Selects row `index` (whose key is `key`) of `view`: the selection shows at once, the
/// `Select` command goes to the core, which freezes the order, and an open drawer
/// follows the row ([`crate::drawer::follow`]: a generic kind once the selection
/// rests).
pub fn select_row(
    ui: &mut UiState,
    view: &dyn NavTable,
    index: usize,
    key: ObjectKey,
) -> Vec<Effect> {
    let table = view.table_id();
    ui.table_mut(table).pending_selection = Some(PendingSelection {
        key: Some(key.clone()),
        sent_at_view_gen: view.view_gen(),
    });
    let mut effects = vec![
        Effect::Send {
            table,
            command: Command::Select {
                table,
                key: Some(key.clone()),
            },
        },
        Effect::RevealRow { table, index },
    ];
    // From the ESO table, the chain follows the selected ExternalSecret: the cause
    // banner of its drawer reads it.
    if table == TableId::ExternalSecrets {
        effects.extend(request_chain(ui, table, key.clone()));
    }
    effects.extend(crate::drawer::follow(ui, table, &key));
    effects
}

/// Asks the core for the chain of `start` without showing it: the Why tab shows it, the
/// cause banner reads it. Asking again for the chain already asked for sends nothing
/// and keeps the expanded groups.
pub fn request_chain(ui: &mut UiState, table: TableId, start: ObjectKey) -> Vec<Effect> {
    if ui.chain.start.as_ref() == Some(&start) && ui.chain.request_sent {
        return Vec::new();
    }
    ui.chain = ChainUi {
        start: Some(start.clone()),
        request_sent: true,
        ..ChainUi::default()
    };
    vec![Effect::Send {
        table,
        command: Command::RequestChain { start },
    }]
}

/// A click on a row of a list (`ui::tables`, the generic table): its detail takes the place
/// of the list. The second click of a double click on the row then lands in that detail, so
/// the row and the time are kept for its click guard ([`UiState::drawer_click_origin`],
/// [`chain_click`], [`drawer_double_click`]).
pub fn note_row_click(ui: &mut UiState, table: TableId, key: ObjectKey) {
    let at = ui.clock.now();
    ui.row_click = Some(RowClick { table, key, at });
}

/// A click in a detail, or in the issue pane over the issues (a node of a chain, a group,
/// "Autres pistes", "Ouvrir", "Copier la chaîne", a link of a message, the way back):
/// ignored while its click guard runs, since it is the second click of a double click on
/// the row that opened it ([`UiState::drawer_click_origin`]). Otherwise `click` runs.
pub fn chain_click(
    ui: &mut UiState,
    click: impl FnOnce(&mut UiState) -> Vec<Effect>,
) -> Vec<Effect> {
    if ui.drawer_click_origin().is_some() {
        return Vec::new();
    }
    click(ui)
}

/// A double click in a detail. While its click guard runs, the double click started on the
/// row whose click opened it: the detail of that row stays, with the focus. Otherwise it
/// does nothing here.
pub fn drawer_double_click(ui: &mut UiState) -> Vec<Effect> {
    let Some(origin) = ui.drawer_click_origin().cloned() else {
        return Vec::new();
    };
    ui.row_click = None;
    ui.focus = Region::Table;
    open_detail(ui, origin.table, origin.key, DetailTab::Overview)
}

/// The object whose "Why?" is read from its summary (an Application, a Certificate, an object
/// that is being deleted, a Pod that waits for room)
/// when the chain keys apply to it: the Why tab of its detail, or the pane of the
/// Issues screen. `None`: the keys apply to the chain of the core
/// ([`crate::state::ChainUi`]).
pub fn summary_target(ui: &UiState) -> Option<ObjectKey> {
    match &ui.detail {
        Some(detail) => detail.why_comes_with_it().then(|| detail.key.clone()),
        // The full "Why?" of the cause of an issue (`w` on an Application or a
        // Certificate).
        None if ui.screen == Screen::Issues => ui.issues.why.clone(),
        None => None,
    }
}

/// The "Why?" of the issue pane is a chain of the core or a one-node "Why?": its cursor,
/// groups and "Other leads" are those of the Issues screen.
fn issue_chain(ui: &UiState) -> bool {
    ui.detail.is_none() && ui.screen == Screen::Issues && ui.issues.why.is_none()
}

/// The keyboard cursor of the chain the keys apply to.
fn chain_cursor(ui: &UiState) -> Option<ChainFocus> {
    if issue_chain(ui) {
        return ui.issues.cursor;
    }
    match summary_target(ui) {
        Some(key) => ui.why.cursor_for(&key),
        None => ui.chain.cursor,
    }
}

/// Puts the keyboard cursor of the chain the keys apply to on `focus`.
pub fn set_chain_cursor(ui: &mut UiState, focus: ChainFocus) {
    if issue_chain(ui) {
        ui.issues.cursor = Some(focus);
        return;
    }
    match summary_target(ui) {
        Some(key) => ui.why.set_cursor(&key, focus),
        None => ui.chain.cursor = Some(focus),
    }
}

/// Unfolds or folds "Autres pistes" of the chain of a detail, or of the full "Why?" of the
/// issue pane.
pub(crate) fn toggle_other_leads(ui: &mut UiState) {
    match summary_target(ui) {
        Some(key) => ui.why.toggle_leads(&key),
        None => ui.chain.other_leads_open = !ui.chain.other_leads_open,
    }
}

/// The tab "Open <kind> ↵" of a "Why?" shows: the Why tab of a Pod that keeps a Service from
/// answering, or that a scale-up waits for, where the explanation goes on; the Overview of any
/// other object.
pub fn opened_tab(ui: &UiState, target: &ObjectKey) -> DetailTab {
    let leaving = ui.detail.as_ref().is_some_and(|detail| detail.leaving);
    let goes_on = |kind: Kind| {
        kd_api::reach::has_reach(kind)
            || kd_api::scaling::has_scaling(kind)
            || kd_api::scaling::may_scale(kind)
    };
    let from_a_way = !leaving && summary_target(ui).is_some_and(|start| goes_on(start.kind));
    if from_a_way && target.kind == Kind::Pod {
        DetailTab::Why
    } else {
        DetailTab::Overview
    }
}

/// "Open <kind> ↵" of a "Why?", Enter and a double click on one of its nodes: the detail of
/// `key` over the list of its kind (V4), on [`opened_tab`]; the cause of `issue`, the problem
/// highlighted on "Problèmes", on the tab the list opens it on.
pub fn open_from_chain(
    ui: &mut UiState,
    kinds: &kd_api::resources::KindList,
    issue: Option<&kd_api::issues::Issue>,
    key: ObjectKey,
) -> Vec<Effect> {
    let own = issue.filter(|issue| issue_chain(ui) && issue.cause.key == key);
    let tab = own.map_or_else(|| opened_tab(ui, &key), crate::issues::opened_on);
    let list = crate::palette::list_screen(&key, kinds);
    crate::drawer::open_object(ui, list, key, tab)
}

/// Where ← or → goes in a chain that stands from left to right: the first stop of the step
/// beside. `None` past its ends, on "Autres pistes" and on a rail: there the arrows are
/// those of the tabs.
fn chain_step_key(ui: &UiState, input: &KeyInput, cx: &KeyContext<'_>) -> Option<ChainFocus> {
    let forward = input.is(&KeyName::ArrowRight);
    if !forward && !input.is(&KeyName::ArrowLeft) {
        return None;
    }
    let focused = crate::chain::focused_item(chain_cursor(ui), cx.chain_focus)?;
    let at = cx
        .chain_steps
        .iter()
        .position(|step| step.contains(&focused))?;
    let next = if forward {
        at.checked_add(1)
    } else {
        at.checked_sub(1)
    };
    cx.chain_steps.get(next?)?.first().copied()
}

/// The keys of the chain that also work in the Why tab of the detail: j/k,
/// Home/End, Enter, and `y` ("Copier la chaîne" in Markdown, on a chain shown only).
/// They move through the chain of the core and through the "Why?" of an Application or
/// a Certificate alike, and send nothing but the `OpenDetail` of Enter on a node.
pub(crate) fn chain_move_key(
    ui: &mut UiState,
    input: &KeyInput,
    cx: &KeyContext<'_>,
) -> KeyOutcome {
    let order = cx.chain_focus;
    if input.is_char("y") {
        if !cx.chain_shown {
            return KeyOutcome::ignored();
        }
        return KeyOutcome::handled(vec![Effect::CopyChain(CopyFormat::Markdown)]);
    }
    let summary = summary_target(ui);
    let focused = crate::chain::focused_item(chain_cursor(ui), order);
    let current = focused.and_then(|focus| order.iter().position(|item| *item == focus));
    let last = order.len().checked_sub(1);
    let target = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        current.map(|index| (index + 1).min(last.unwrap_or(0)))
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        current.map(|index| index.saturating_sub(1))
    } else if input.is(&KeyName::Home) {
        last.map(|_| 0)
    } else if input.is(&KeyName::End) {
        last
    } else if input.is(&KeyName::Enter) {
        // With the "⋯" menu of the chain open, Enter is for the menu item that has the
        // focus (the webview presses it), never "Ouvrir".
        let menu_open = match &ui.detail {
            Some(detail) => detail.why_menu,
            None => ui.pane.menu,
        };
        if menu_open {
            return KeyOutcome::ignored();
        }
        // Enter opens or folds "Autres pistes" and sibling groups (the cursor is on the
        // header, which stays drawn); on a node it is "Ouvrir": the drawer of what
        // [`KeyContext::chain_objects`] names (the node on a chain of the core, the
        // cause on an adapter, as "Open <kind> ↵"), over its own list, never of the
        // object shown.
        let mut effects = Vec::new();
        match focused {
            Some(ChainFocus::OtherLeads) if issue_chain(ui) => {
                ui.issues.other_leads_open = !ui.issues.other_leads_open;
            }
            Some(ChainFocus::OtherLeads) => toggle_other_leads(ui),
            Some(ChainFocus::Group(group)) if issue_chain(ui) => {
                crate::chain::flip_group(&mut ui.issues.expanded_groups, group);
            }
            Some(ChainFocus::Group(group)) => match &summary {
                Some(key) => ui.why.toggle_group(key),
                None => {
                    crate::chain::flip_group(&mut ui.chain.expanded_groups, group);
                }
            },
            Some(focus @ ChainFocus::Node(_)) => {
                let shown = ui.detail.as_ref().map(|detail| &detail.key);
                let object = cx
                    .chain_objects
                    .iter()
                    .find(|(candidate, _)| *candidate == focus)
                    .map(|(_, key)| key.clone())
                    .filter(|key| Some(key) != shown);
                if let Some(key) = object {
                    let issue = crate::issues::shown(cx.issues, &ui.issues).cloned();
                    effects = open_from_chain(ui, cx.kinds, issue.as_ref(), key);
                }
            }
            _ => {}
        }
        return KeyOutcome::handled(effects);
    } else {
        return KeyOutcome::ignored();
    };
    let Some(next) = target.and_then(|index| order.get(index).copied()) else {
        return KeyOutcome::handled(Vec::new());
    };
    set_chain_cursor(ui, next);
    // Every move key scrolls, even at an end: after a mouse scroll, j on the last item
    // brings it back into view (rule R3).
    KeyOutcome::handled(vec![Effect::RevealChainItem(next)])
}

/// Opens the detail of `key` on `tab` with the focus in it ([`open_drawer`]).
pub fn open_detail(
    ui: &mut UiState,
    table: TableId,
    key: ObjectKey,
    tab: DetailTab,
) -> Vec<Effect> {
    // A rule that a refusal names: the page of the rules knows which object it is.
    if let Some(name) = crate::compliance::rule_name(&key) {
        return crate::compliance::find(ui, name);
    }
    open_drawer(ui, table, key, tab, true)
}

/// Opens the detail of `key` on `tab`: `OpenDetail` goes to the core (tagged with the
/// generation of `table`), the detail takes the place of the screen shown, with the focus
/// when `focus` (always, but for the Job of a trigger, which leaves it where it is). A
/// detail already on `key` only shows `tab` (and sends the `OpenDetail` a move of the
/// selection left waiting). Opening another object from a detail keeps where Escape goes
/// back to. A caller that asks for the Why
/// tab saw the object fail: the detail starts with [`DetailUi::failing`]. For a kind that has
/// no "Why?" of its own, it saw an object that is being deleted ([`DetailUi::leaving`]).
pub fn open_drawer(
    ui: &mut UiState,
    table: TableId,
    key: ObjectKey,
    tab: DetailTab,
    focus: bool,
) -> Vec<Effect> {
    if ui.detail.as_ref().is_some_and(|detail| detail.key == key) {
        let mut effects = crate::drawer::send_due_now(ui);
        if focus {
            effects.extend(focus_region(ui, Region::Detail));
        }
        let shown = ui.detail.as_ref().map(|detail| detail.tab);
        if shown != Some(tab) {
            if tab == DetailTab::Why
                && let Some(detail) = ui.detail.as_mut()
            {
                detail.failing = true;
                detail.leaving |= !DetailTab::has_why(detail.key.kind);
            }
            if let Some(detail) = ui.detail.as_mut() {
                detail.scanned |= tab == DetailTab::Scans;
            }
            effects.extend(select_tab(ui, table, tab));
        }
        return effects;
    }
    let before = ui.place();
    let (return_focus, saved_chain) = match ui.detail.take() {
        Some(previous) => (previous.return_focus, previous.saved_chain),
        None if ui.focus == Region::Chain => (Region::Chain, None),
        None => (Region::Table, None),
    };
    // The "Why?" of a kind that has none is what keeps an object of it from going.
    let leaving = tab == DetailTab::Why && !DetailTab::has_why(key.kind);
    let tabs = if leaving {
        DetailTab::for_deleted(key.kind)
    } else {
        DetailTab::for_kind(key.kind)
    };
    // The page of the scans asks for this tab: there is a scanner.
    let scanned = tab == DetailTab::Scans && DetailTab::has_scans(key.kind);
    let tab = if scanned || tabs.contains(&tab) {
        tab
    } else {
        DetailTab::Overview
    };
    let failing = tab == DetailTab::Why;
    // The "Copié" note of the chain goes with its object.
    ui.chain.copied = None;
    ui.pane.menu = false;
    ui.row_menu = None;
    let mut detail = DetailUi::new(key.clone(), DetailTab::Overview, return_focus);
    detail.saved_chain = saved_chain;
    detail.failing = failing;
    detail.leaving = leaving;
    detail.scanned = scanned;
    // The second click of a double click lands on the drawer: its protected buttons
    // ignore clicks for a moment (`UiState::detail_click_guarded`).
    detail.opened_at = Some(ui.clock.now());
    ui.detail = Some(detail);
    let mut effects = vec![Effect::Send {
        table,
        command: Command::OpenDetail { key },
    }];
    if focus {
        let active = ui.active_table();
        ui.table_mut(active).filter_focused = false;
        ui.focus = Region::Detail;
        effects.push(Effect::Focus(FocusTarget::Detail));
    }
    effects.extend(select_tab(ui, table, tab));
    ui.note_navigation(before);
    effects
}

/// Shows `tab` of the open detail: the YAML tab asks for the YAML (its text is
/// dropped once the tab is left), the Logs tab opens the session the first time, the
/// Why tab asks for the chain of the object. The other tabs send nothing: the Overview
/// reads what the app already holds. This is a choice of the user (a click on the tab,
/// `w`, `e`, `v`, `l`, a link); the arrows go through [`browse_tab`].
pub fn select_tab(ui: &mut UiState, table: TableId, tab: DetailTab) -> Vec<Effect> {
    show_tab(ui, table, tab, true)
}

/// Shows `tab` of the open detail as the arrows reach it: as [`select_tab`], except
/// that the Why tab does not ask for the chain. A chain request widens the
/// Secret/ConfigMap watches to the namespaces of the chain (rule V6): passing over the
/// tab on the way to Events must not send it. The tab offers "See the chain `w`".
pub fn browse_tab(ui: &mut UiState, table: TableId, tab: DetailTab) -> Vec<Effect> {
    show_tab(ui, table, tab, false)
}

/// Whether the chain of the object of the detail was asked for (the Why tab shows it;
/// otherwise it offers to ask). An Application or a Certificate has no chain, nor has an
/// object that is being deleted: its "Why?" comes with its detail.
pub fn why_requested(ui: &UiState) -> bool {
    ui.detail.as_ref().is_some_and(|detail| {
        detail.why_comes_with_it()
            || (ui.chain.start.as_ref() == Some(&detail.key) && ui.chain.request_sent)
    })
}

/// Asks for the chain of the object of the detail for its Why tab (`w`, Enter or "See
/// the chain" on the tab): the chain of the list as it was is kept to be put back when
/// the detail closes. Asking again for the chain already asked for sends nothing.
pub fn request_why(ui: &mut UiState, table: TableId) -> Vec<Effect> {
    let shown = ui
        .detail
        .as_ref()
        .is_some_and(|detail| !detail.leaving && detail.tabs().contains(&DetailTab::Why));
    if !shown {
        return Vec::new();
    }
    request_detail_chain(ui, table)
}

/// Asks for the chain of the object of the detail (a Pod, an ExternalSecret), its Why
/// tab shown or not ("Copier la chaîne" of an object that does not fail): the chain
/// panel as it was is kept to be put back when the detail closes.
fn request_detail_chain(ui: &mut UiState, table: TableId) -> Vec<Effect> {
    let Some(detail) = ui.detail.as_mut() else {
        return Vec::new();
    };
    if !has_chain(&detail.key) {
        return Vec::new();
    }
    let key = detail.key.clone();
    if detail.saved_chain.is_none() {
        detail.saved_chain = Some(ui.chain.clone());
    }
    request_chain(ui, table, key)
}

/// [`select_tab`] (`ask_chain`) or [`browse_tab`].
fn show_tab(ui: &mut UiState, table: TableId, tab: DetailTab, ask_chain: bool) -> Vec<Effect> {
    let Some(detail) = ui.detail.as_mut() else {
        return Vec::new();
    };
    if !detail.tabs().contains(&tab) {
        return Vec::new();
    }
    if detail.tab != tab {
        // The Why tab and its "Copié" note go away, with the one of a command of the tab that
        // is left, and the menus close.
        ui.chain.copied = None;
        ui.live.copied = None;
        detail.copied = false;
        detail.menu = false;
        detail.why_menu = false;
        detail.mode_menu = false;
    }
    let key = detail.key.clone();
    let comes_with_it = detail.why_comes_with_it();
    if detail.tab == DetailTab::Yaml && tab != DetailTab::Yaml {
        detail.yaml_requested = false;
    }
    detail.tab = tab;
    detail.logs.search.focused = false;
    detail.logs.container_focused = false;
    if tab != DetailTab::Files {
        detail.files.leave();
    }
    detail.argo.filter_focused = false;
    let mut effects = Vec::new();
    match tab {
        // Reading a folder runs a program in the container: never as the arrows pass by.
        DetailTab::Files => detail.files.open |= ask_chain,
        DetailTab::Yaml if !detail.yaml_requested => {
            detail.yaml_requested = true;
            effects.push(Effect::Send {
                table,
                command: Command::RequestYaml { key },
            });
        }
        DetailTab::Logs if detail.logs.container.is_none() => {
            detail.logs.start_pending = true;
        }
        // The "Why?" of an Application or a Certificate comes with its detail: no chain.
        DetailTab::Why if ask_chain && !comes_with_it => {
            effects.extend(request_why(ui, table));
        }
        _ => {}
    }
    effects
}

/// Leaves the detail (Escape, its arrow back): `CloseDetail` goes to the core (it stops
/// the YAML request and the log session), the chain of the screen comes back as it was
/// (asked for again when the Why tab replaced it) and the focus goes back to where the
/// detail was opened from (the list, drawn again at its scroll with its row selected).
pub fn close_detail(ui: &mut UiState) -> Vec<Effect> {
    let Some(detail) = ui.detail.take() else {
        return Vec::new();
    };
    let table = ui.active_table();
    if let Some(saved) = detail.saved_chain {
        let same = saved.start == ui.chain.start;
        let sent = ui.chain.request_sent;
        ui.chain = saved;
        ui.chain.request_sent = same && sent;
    }
    ui.row_click = None;
    let mut effects = vec![Effect::Send {
        table,
        command: Command::CloseDetail,
    }];
    // So does the full "Why?" of the issue pane (`w` on an Application or a
    // Certificate) under a detail of another object, while the pane still shows it: the
    // app holds one detail, and the "Why?" reads that of its own object.
    // Otherwise the host holds no detail any more (this one replaced it, then closed):
    // nothing is asked, and leaving the screen has nothing to close.
    if ui.screen == Screen::Issues
        && let Some(key) = ui.issues.detail_sent.clone()
        && key != detail.key
    {
        if ui.issues.why.as_ref() == Some(&key) {
            effects.push(Effect::Send {
                table: TableId::Resources,
                command: Command::OpenDetail { key },
            });
        } else {
            ui.issues.detail_sent = None;
        }
    }
    let region = if ui.available_regions().contains(&detail.return_focus) {
        detail.return_focus
    } else {
        Region::Table
    };
    effects.extend(focus_region(ui, region));
    effects
}

/// The tab next to the one shown (`forward`: to the right), staying at both ends.
fn next_tab(detail: &DetailUi, forward: bool) -> DetailTab {
    let tabs = detail.tabs();
    let current = tabs.iter().position(|tab| *tab == detail.tab).unwrap_or(0);
    let next = if forward {
        (current + 1).min(tabs.len().saturating_sub(1))
    } else {
        current.saturating_sub(1)
    };
    tabs.get(next).copied().unwrap_or(detail.tab)
}

/// Keys while the drawer has the focus.
fn detail_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    let Some(detail) = ui.detail.as_ref() else {
        return KeyOutcome::ignored();
    };
    let table = ui.active_table();
    let tab = detail.tab;
    if (detail.menu || detail.why_menu || detail.mode_menu) && input.is(&KeyName::Escape) {
        // The "⋯" menu closes first, wherever the focus is (the search of the logs
        // keeps its text and its focus); the detail stays.
        let search = tab == DetailTab::Logs && detail.logs.search.focused;
        let mut effects = close_detail_menu(ui);
        if search {
            effects = vec![Effect::Focus(FocusTarget::LogSearch)];
        }
        return KeyOutcome::handled(effects);
    }
    // The text field of the editor types every key; Escape gives the focus back to the
    // drawer (a second Escape closes it, asking first for a changed draft).
    if tab == DetailTab::Yaml && detail.typing() {
        if !input.is(&KeyName::Escape) {
            return KeyOutcome::ignored();
        }
        crate::edit::focused(ui, false);
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Detail)]);
    }
    // The change of a release has the place of the Overview: its own keys, no tab.
    if tab == DetailTab::Overview && detail.release.change.is_some() {
        return crate::release_changes::key(ui, input);
    }
    if tab == DetailTab::Logs && detail.logs.search.focused {
        return log_search_key(ui, input, cx.logs);
    }
    // The path being typed, then the keys of the rows; the selector of the container takes
    // every key but Escape (its type-ahead), as the one of the logs.
    if tab == DetailTab::Files {
        if detail.files.container_focused && !input.is(&KeyName::Escape) {
            return KeyOutcome::ignored();
        }
        let typing = detail.files.path_focused;
        let own = crate::pod_files::key(ui, input);
        if own.handled || typing {
            return own;
        }
    }
    // The filter being typed, then the keys of the rows.
    if matches!(
        tab,
        DetailTab::Resources | DetailTab::History | DetailTab::Analyses | DetailTab::Applications
    ) {
        let typing = ui.detail.as_ref().is_some_and(DetailUi::typing);
        let own = crate::argo_tabs::key(ui, input, cx.kinds);
        if own.handled || typing {
            return own;
        }
    }
    let Some(detail) = ui.detail.as_ref() else {
        return KeyOutcome::ignored();
    };
    // The container selector takes every key but Escape (its type-ahead).
    if tab == DetailTab::Logs && detail.logs.container_focused && !input.is(&KeyName::Escape) {
        return KeyOutcome::ignored();
    }
    if input.is(&KeyName::Escape) {
        return KeyOutcome::handled(close_detail(ui));
    }
    // Along a chain that stands from left to right, ← and → go to the step beside.
    if tab == DetailTab::Why
        && let Some(next) = chain_step_key(ui, input, cx)
    {
        set_chain_cursor(ui, next);
        return KeyOutcome::handled(vec![Effect::RevealChainItem(next)]);
    }
    // The arrows pass over the tabs without asking for the chain ([`browse_tab`]).
    let arrow = if input.is(&KeyName::ArrowRight) {
        Some(next_tab(detail, true))
    } else if input.is(&KeyName::ArrowLeft) {
        Some(next_tab(detail, false))
    } else {
        None
    };
    if let Some(arrow) = arrow {
        if arrow == tab {
            return KeyOutcome::handled(Vec::new());
        }
        return KeyOutcome::handled(browse_tab(ui, table, arrow));
    }
    // On the Why tab reached with the arrows, `w` and Enter ask for the chain.
    if tab == DetailTab::Why
        && !why_requested(ui)
        && (input.is_char("w") || (input.key == KeyName::Enter && !input.command && !input.alt))
    {
        return KeyOutcome::handled(request_why(ui, table));
    }
    let wanted = if input.is_char("d") || input.is_char("o") {
        Some(DetailTab::Overview)
    } else if input.is_char("l") && detail.tabs().contains(&DetailTab::Logs) {
        Some(DetailTab::Logs)
    } else if input.is_char("w") && detail.tabs().contains(&DetailTab::Why) {
        Some(DetailTab::Why)
    } else if input.is_char("f") && detail.tabs().contains(&DetailTab::Files) {
        Some(DetailTab::Files)
    } else if input.is_char("r") && detail.tabs().contains(&DetailTab::Resources) {
        Some(DetailTab::Resources)
    } else if input.is_char("h") && detail.tabs().contains(&DetailTab::History) {
        Some(DetailTab::History)
    } else if input.is_char("c") && detail.tabs().contains(&DetailTab::Scans) {
        Some(DetailTab::Scans)
    } else if input.is_char("e") {
        Some(DetailTab::Events)
    } else if input.is_char("v") {
        Some(DetailTab::Yaml)
    } else {
        None
    };
    if let Some(wanted) = wanted {
        if wanted == tab {
            return KeyOutcome::handled(Vec::new());
        }
        return KeyOutcome::handled(select_tab(ui, table, wanted));
    }
    // `⇧Y`: the incident report of the object, when it fails.
    if input.is_char("Y") {
        let object = Some(detail.key.clone());
        return KeyOutcome::handled(vec![Effect::OpenIncident(object)]);
    }
    // `y` copies the chain of the object from every tab where a chain applies (a Pod,
    // an ExternalSecret); the Why tab keeps its own `y` (the chain shown).
    if input.is_char("y") && tab != DetailTab::Why && has_chain(&detail.key) {
        return KeyOutcome::handled(copy_detail_chain(ui, cx.known_chain));
    }
    match tab {
        DetailTab::Scans if input.is_char("r") => KeyOutcome::handled(crate::scans::tab::refresh()),
        DetailTab::Logs => logs_key(ui, input, cx.logs),
        DetailTab::Why => chain_move_key(ui, input, cx),
        // The charts of the CPU and memory as a table, and back.
        DetailTab::Overview if input.is_char("t") || input.is_char("T") => {
            if let Some(detail) = ui.detail.as_mut() {
                detail.usage.table = !detail.usage.table;
            }
            KeyOutcome::handled(Vec::new())
        }
        // The period of these charts, once they go back in time.
        DetailTab::Overview if crate::usage_history::range_of(ui, input).is_some() => {
            if let Some(range) = crate::usage_history::range_of(ui, input) {
                crate::usage_history::set_range(ui, range);
            }
            KeyOutcome::handled(focus_after_pick(ui))
        }
        // j/k go to the next and the previous row of the list the detail stands in the
        // place of; the arrows and the page keys scroll. On Issues, the dashboard or the
        // port-forwards `cx.table` is the Pods list, and the detail must not walk it. (The
        // kind of the key does not say which list: the generic table of the
        // ExternalSecrets holds ExternalSecret keys too.)
        DetailTab::Overview | DetailTab::Events
            if (input.is_char("j") || input.is_char("k"))
                && ui.screen.has_table()
                && ui
                    .detail
                    .as_ref()
                    .is_some_and(|detail| cx.table.index_of(&detail.key).is_some()) =>
        {
            let step = if input.is_char("j") {
                Step::By(1)
            } else {
                Step::By(-1)
            };
            KeyOutcome::handled(move_selection(ui, cx.table, step))
        }
        _ => KeyOutcome::ignored(),
    }
}

/// Whether a chain applies to `key`: a Pod or an ExternalSecret (the kinds a chain
/// starts from). The other kinds have no chain to copy.
pub fn has_chain(key: &ObjectKey) -> bool {
    matches!(key.kind, Kind::Pod | Kind::ExternalSecret)
}

/// "Copier la chaîne" of the detail (`y`, the cause banner, the "⋯" menu): the chain
/// the app already holds for the object is copied at once (`known`); otherwise the Why
/// tab of an object that fails opens, which asks for it as `w` does, and the chain of
/// an object that does not fail is asked for on the tab shown; it is copied once it is
/// there.
pub fn copy_detail_chain(ui: &mut UiState, known: bool) -> Vec<Effect> {
    let Some(detail) = ui.detail.as_mut() else {
        return Vec::new();
    };
    if !has_chain(&detail.key) {
        return Vec::new();
    }
    detail.menu = false;
    if known {
        return vec![Effect::CopyDetailChain];
    }
    let key = detail.key.clone();
    // The Why tab of an object that is being deleted, or of a Pod that waits for room, shows no
    // chain to wait for.
    let why = !detail.leaving && !detail.waits && detail.tabs().contains(&DetailTab::Why);
    let table = ui.active_table();
    let mut effects = if why {
        select_tab(ui, table, DetailTab::Why)
    } else {
        request_detail_chain(ui, table)
    };
    ui.chain_copy_pending = Some(key);
    effects.push(Effect::Focus(FocusTarget::Detail));
    effects
}

/// Closes the "⋯" menu of the detail; the focus goes back to the detail.
pub fn close_detail_menu(ui: &mut UiState) -> Vec<Effect> {
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu = false;
        detail.why_menu = false;
        detail.mode_menu = false;
    }
    vec![Effect::Focus(FocusTarget::Detail)]
}

/// The namespace among the facts of a detail: the list of the object (`screen`) with
/// the namespace of every list set to `namespace`, as the token itself sets it
/// ([`crate::lists::set_namespace`]). The detail stays over its own list.
pub fn drawer_namespace(ui: &mut UiState, screen: Screen, namespace: String) -> Vec<Effect> {
    if ui.detail.is_none() {
        return Vec::new();
    }
    let mut effects = if ui.screen == screen {
        Vec::new()
    } else {
        go_to(ui, screen)
    };
    effects.extend(crate::lists::set_namespace(
        ui,
        kd_api::view::NamespaceFilter::one(namespace),
    ));
    effects
}

/// Keys of the Logs tab (the search field does not have the focus).
fn logs_key(ui: &mut UiState, input: &KeyInput, nav: LogsNav<'_>) -> KeyOutcome {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return KeyOutcome::ignored();
    };
    if input.is_char("/") {
        logs.search.focused = true;
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::LogSearch)]);
    }
    if input.is_char("n") {
        return KeyOutcome::handled(go_to_match(ui, nav, true));
    }
    if input.is_char("N") {
        return KeyOutcome::handled(go_to_match(ui, nav, false));
    }
    if input.is_char("E") {
        // As a click on the level control: the search moves to its first match among
        // the lines now shown, once the buffer follows the new filter.
        let mut effects = toggle_errors_only(ui);
        effects.push(Effect::ShowLogMatch);
        effects.extend(focus_after_pick(ui));
        return KeyOutcome::handled(effects);
    }
    let bottom = nav.layout().bottom(logs.viewport_height);
    let page = (logs.viewport_height - LINE_HEIGHT).max(LINE_HEIGHT);
    let current = if logs.following() {
        bottom
    } else {
        logs.scroll_top.min(bottom)
    };
    let target = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        current + LINE_HEIGHT
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        current - LINE_HEIGHT
    } else if input.is(&KeyName::PageDown) {
        current + page
    } else if input.is(&KeyName::PageUp) {
        current - page
    } else if input.is(&KeyName::Home) {
        0.0
    } else if input.is(&KeyName::End) {
        bottom
    } else {
        return KeyOutcome::ignored();
    };
    KeyOutcome::handled(scroll_logs(ui, target.clamp(0.0, bottom), nav))
}

/// Scrolls the log lines to `top`: reaching the end follows it again, anything above
/// stops following.
pub fn scroll_logs(ui: &mut UiState, top: f64, nav: LogsNav<'_>) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    let bottom = nav.layout().bottom(logs.viewport_height);
    logs.scroll_top = top;
    if top >= bottom - crate::logs::BOTTOM_TOLERANCE {
        logs.scrolled_up_at = None;
    } else if logs.scrolled_up_at.is_none() {
        logs.scrolled_up_at = Some(nav.last_seq);
    }
    vec![Effect::ScrollLogs(top)]
}

/// A scroll of the log lines reported by the webview: `top` is the new offset,
/// `at_end` whether the end of the lines is in view. Moving up stops following the
/// end (the last line received is remembered for "Reprendre ↓ (n)"); reaching the end
/// follows it again. Scrolls made by the UI to follow the end only move down.
pub fn log_scrolled(ui: &mut UiState, top: f64, at_end: bool, last_seq: u64) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    let moved_up = top < logs.scroll_top - 1.0;
    logs.scroll_top = top.max(0.0);
    if at_end {
        logs.scrolled_up_at = None;
    } else if moved_up && logs.following() {
        logs.scrolled_up_at = Some(last_seq);
    }
    Vec::new()
}

/// The wheel moved the log lines up: the view stops following the end.
pub fn log_wheel_up(ui: &mut UiState, last_seq: u64) -> Vec<Effect> {
    if let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs)
        && logs.following()
    {
        logs.scrolled_up_at = Some(last_seq);
    }
    Vec::new()
}

/// "Suivre": follows the end of the lines, or stops following it (the view stays
/// where it is).
pub fn toggle_follow(ui: &mut UiState, nav: LogsNav<'_>) -> Vec<Effect> {
    let following = ui
        .detail
        .as_ref()
        .is_some_and(|detail| detail.logs.following());
    if !following {
        return follow_logs(ui, nav);
    }
    if let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) {
        logs.scroll_top = nav.layout().bottom(logs.viewport_height);
        logs.scrolled_up_at = Some(nav.last_seq);
    }
    Vec::new()
}

/// "Reprendre" of a log that ended or was cut, "Réessayer" of one that could not be read. The
/// button goes away with what it says: the keyboard goes to the detail.
pub fn resume_logs(ui: &mut UiState) -> Vec<Effect> {
    let mut effects = vec![Effect::Send {
        table: ui.active_table(),
        command: Command::ResumeLogs,
    }];
    effects.extend(focus_region(ui, Region::Detail));
    effects
}

/// "Réessayer" of a YAML that could not be read, whose button goes away as the one of
/// [`resume_logs`].
pub fn retry_yaml(ui: &mut UiState) -> Vec<Effect> {
    let Some(key) = ui.detail.as_ref().map(|detail| detail.key.clone()) else {
        return Vec::new();
    };
    let mut effects = vec![Effect::ReloadYaml(key)];
    effects.extend(focus_region(ui, Region::Detail));
    effects
}

/// "Réessayer" of the Events that could not be read: a detail opened again reads them.
pub fn retry_events(ui: &mut UiState) -> Vec<Effect> {
    let Some(key) = ui.detail.as_ref().map(|detail| detail.key.clone()) else {
        return Vec::new();
    };
    let mut effects = vec![Effect::Send {
        table: ui.active_table(),
        command: Command::OpenDetail { key },
    }];
    effects.extend(focus_region(ui, Region::Detail));
    effects
}

/// "Reprendre ↓ (n)" or "Suivre": back to the end of the lines, following it.
pub fn follow_logs(ui: &mut UiState, nav: LogsNav<'_>) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    let bottom = nav.layout().bottom(logs.viewport_height);
    logs.scrolled_up_at = None;
    logs.scroll_top = bottom;
    vec![Effect::ScrollLogs(bottom)]
}

/// Goes to the next (or previous) match of the search, wrapping around, and scrolls
/// it into view.
pub fn go_to_match(ui: &mut UiState, nav: LogsNav<'_>, forward: bool) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    let count = nav.matches.len();
    if count == 0 {
        return Vec::new();
    }
    let current = logs.search.current.min(count - 1);
    logs.search.current = if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    };
    show_match(ui, nav)
}

/// Scrolls the current match of the search into view.
pub fn show_match(ui: &mut UiState, nav: LogsNav<'_>) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_ref().map(|detail| &detail.logs) else {
        return Vec::new();
    };
    let Some(line) = nav.matches.get(logs.search.current).copied() else {
        return Vec::new();
    };
    let top = nav.layout().showing(line, logs.viewport_height);
    scroll_logs(ui, top, nav)
}

/// The webview measured a wrapped row ([`crate::logs::WrapMeasure`]): the width of its
/// text column, or the advance of a character (mono, CJK, emoji). The lines are laid
/// out in the geometry measured from now on ([`crate::logs::WrapGeometry`]); a view
/// that does not follow the end keeps the line a third down the view where it is (a
/// search match stays where it was shown), one that follows it goes to it. Changes under
/// a tenth of a pixel are ignored.
pub fn log_text_measured(
    ui: &mut UiState,
    measure: crate::logs::WrapMeasure,
    buffer: &LogBuffer,
) -> Vec<Effect> {
    use crate::logs::WrapMeasure;
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    let (slot, value) = match measure {
        WrapMeasure::TextWidth(value) => (&mut logs.text_width, value),
        WrapMeasure::Advance(value) => (&mut logs.advance, value),
        WrapMeasure::WideAdvance(value) => (&mut logs.wide_advance, value),
        WrapMeasure::EmojiAdvance(value) => (&mut logs.emoji_advance, value),
    };
    if !(value.is_finite() && value > 0.0 && (value - *slot).abs() >= 0.1) {
        return Vec::new();
    }
    let old = *slot;
    *slot = value;
    let after = logs.wrap_geometry();
    // The layout drawn before: the same geometry with the old measure.
    let mut previous = logs.clone();
    match measure {
        WrapMeasure::TextWidth(_) => previous.text_width = old,
        WrapMeasure::Advance(_) => previous.advance = old,
        WrapMeasure::WideAdvance(_) => previous.wide_advance = old,
        WrapMeasure::EmojiAdvance(_) => previous.emoji_advance = old,
    }
    if previous.wrap_geometry() == after {
        return Vec::new();
    }
    let before = buffer.row_layout(previous.wrap_geometry());
    keep_the_line_read(logs, &before, buffer)
}

/// Back to the end of the lines for a view that follows it: the webview keeps its offset when
/// the lines or the area change, and no new line may come to scroll it. The offset in the state
/// is the one the webview says next ([`log_scrolled`]).
fn end_followed(logs: &crate::state::LogsUi) -> Vec<Effect> {
    if logs.following() {
        vec![Effect::ScrollLogs(crate::logs::FOLLOW_END_SCROLL)]
    } else {
        Vec::new()
    }
}

/// After a change of the layout of the lines (from `before`): a view that does not
/// follow the end keeps the line a third down the view where it is, one that follows it
/// goes to it.
fn keep_the_line_read(
    logs: &mut crate::state::LogsUi,
    before: &crate::logs::RowLayout,
    buffer: &LogBuffer,
) -> Vec<Effect> {
    if logs.following() {
        return end_followed(logs);
    }
    let after = buffer.row_layout(logs.wrap_geometry());
    let top = after.keeping(before, logs.scroll_top, logs.viewport_height);
    if (top - logs.scroll_top).abs() < 0.5 {
        return Vec::new();
    }
    logs.scroll_top = top;
    vec![Effect::ScrollLogs(top)]
}

/// "Wrap" on or off: the lines are laid out again (in the geometry last measured, then
/// in the one the webview measures once the rows are drawn). A view that does not
/// follow the end keeps the line a third down the view where it is, one that follows it
/// goes to it.
pub fn toggle_wrap(ui: &mut UiState, buffer: &LogBuffer) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    let before = buffer.row_layout(logs.wrap_geometry());
    logs.wrap = !logs.wrap;
    keep_the_line_read(logs, &before, buffer)
}

/// The area of the log lines has the height `height`: a view that follows the end goes to it.
pub fn log_area_resized(ui: &mut UiState, height: f64) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    if logs.viewport_height == height {
        return Vec::new();
    }
    logs.viewport_height = height;
    end_followed(logs)
}

/// Shows the lines of `level` only (or every line): the search counts and moves among
/// the lines shown, from its first match. A view that follows the end goes to it.
pub fn set_log_level(ui: &mut UiState, level: LevelFilter) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    if logs.level == level {
        return Vec::new();
    }
    logs.level = level;
    logs.search.current = 0;
    end_followed(logs)
}

/// `⇧E`: the errors only, or every line again.
pub fn toggle_errors_only(ui: &mut UiState) -> Vec<Effect> {
    let current = ui
        .detail
        .as_ref()
        .map_or(LevelFilter::All, |detail| detail.logs.level);
    let next = if current == LevelFilter::Error {
        LevelFilter::All
    } else {
        LevelFilter::Error
    };
    set_log_level(ui, next)
}

/// "Current" or "Previous run": the session of the container shown opens again on that
/// run (the container the selector shows, `fallback` before a session named one).
pub fn set_previous_run(ui: &mut UiState, previous: bool, fallback: Option<String>) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    if logs.container.is_none() {
        logs.container = fallback;
    }
    if logs.previous != previous && logs.container.is_some() {
        logs.previous = previous;
        logs.start_pending = true;
    }
    Vec::new()
}

/// Keys while the search field of the logs has the focus.
fn log_search_key(ui: &mut UiState, input: &KeyInput, nav: LogsNav<'_>) -> KeyOutcome {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return KeyOutcome::ignored();
    };
    if input.is(&KeyName::Escape) {
        logs.search.focused = false;
        logs.search.draft.clear();
        logs.search.current = 0;
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Detail)]);
    }
    if input.key == KeyName::Enter && !input.command && !input.alt {
        return KeyOutcome::handled(go_to_match(ui, nav, !input.shift));
    }
    // Everything else types into the field.
    KeyOutcome::ignored()
}

/// The filter of `table` cleared (`text` empty) or set to a text with no translated
/// word ([`crate::lists::filter_command`] adds those of a typed text).
fn set_filter(table: TableId, text: &str) -> Effect {
    Effect::Send {
        table,
        command: Command::SetFilter {
            table,
            text: text.to_string(),
            words: Default::default(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_digits_and_modifiers_are_read() {
        let command = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        // AZERTY: the Digit2 key produces "é" without Shift.
        let input = KeyInput::from_dioxus(&Key::Character("é".to_string()), Code::Digit2, command);
        assert_eq!(input.digit, Some(2));
        assert!(input.command);
        let shift_r = KeyInput::from_dioxus(
            &Key::Character("R".to_string()),
            Code::KeyR,
            Modifiers::SHIFT,
        );
        assert!(shift_r.is_char("R"));
    }

    /// "Open" on an object of a chain: over the list of its kind, its row selected there (V4),
    /// and a Secret over the screen shown.
    #[test]
    fn a_node_of_a_chain_opens_over_the_list_of_its_kind() {
        use kd_api::resources::ResourceId;
        let kinds = crate::fixture::access::kinds();
        let services = Screen::Kind(ResourceId::of("", "services"));
        let service = ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("", "services")),
            "payments",
            "late",
        );
        // On the "Why?" of a Service, over its list.
        let on_service = || {
            let mut ui = UiState {
                screen: services,
                ..UiState::default()
            };
            let _ = open_detail(&mut ui, TableId::Resources, service.clone(), DetailTab::Why);
            ui
        };
        let shown = |ui: &UiState| {
            let detail = ui.detail.as_ref().expect("a detail");
            (ui.screen, detail.key.clone(), detail.tab)
        };

        let mut ui = on_service();
        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "late-6476d9f874-gggq6");
        let effects = open_from_chain(&mut ui, &kinds, None, pod.clone());
        assert_eq!(shown(&ui), (Screen::Pods, pod.clone(), DetailTab::Why));
        assert_eq!(
            ui.show_pending.as_ref().map(|pending| &pending.key),
            Some(&pod)
        );
        assert!(effects.contains(&Effect::Send {
            table: TableId::Pods,
            command: Command::OpenDetail { key: pod },
        }));
        // One press comes back to the Service.
        let _ = go_back(&mut ui);
        assert_eq!(shown(&ui), (services, service.clone(), DetailTab::Overview));

        let mut ui = on_service();
        let deployments = ResourceId::of("apps", "deployments");
        let deployment = ObjectKey::namespaced(Kind::Resource(deployments), "payments", "asleep");
        let _ = open_from_chain(&mut ui, &kinds, None, deployment.clone());
        assert_eq!(
            shown(&ui),
            (Screen::Kind(deployments), deployment, DetailTab::Overview)
        );

        let mut ui = on_service();
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db-credentials");
        let _ = open_from_chain(&mut ui, &kinds, None, secret.clone());
        assert_eq!(shown(&ui), (services, secret, DetailTab::Overview));
    }

    /// GTK has a key of its own for Shift+Tab, which WebKitGTK gives without a name.
    #[test]
    fn shift_tab_is_read_from_the_place_of_its_key() {
        for key in [Key::Tab, Key::Unidentified] {
            let input = KeyInput::from_dioxus(&key, Code::Tab, Modifiers::SHIFT);
            assert_eq!(input.key, KeyName::Tab, "{key:?}");
            assert!(input.shift);
        }
        let other = KeyInput::from_dioxus(&Key::Unidentified, Code::F13, Modifiers::empty());
        assert_eq!(other.key, KeyName::Other);
    }
}
