//! Keyboard input and the reducer that turns a key into state changes and effects.
//!
//! Rules:
//! - letter shortcuts follow the produced character (`j`, `k`, `/`, `R` for Shift+R),
//!   and so do the command chords ⌘K, ⌘O and ⌘⇧N (Ctrl outside macOS);
//! - Cmd+1 to Cmd+4 (Ctrl outside macOS) follow the physical key, so that they work on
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
//!   filter of a list, the search of the logs, the palette field, the typed
//!   confirmation, the picker search): they type;
//! - while a protected flow (the exec waiting for its detail, the container chooser,
//!   the confirmation) or a dialog (live mode, the diagnostic preview, a menu of the
//!   sidebar foot) is open, ⌘K, `?`, ⌘O, ⌘⇧N, the G keys and ⌘[ do nothing (the lock
//!   of the language button); over the context picker only ⌘O (it closes) and, while
//!   no context is open, ⌘K (the palette over it) act;
//! - Cmd+0 shows the Issues screen (the start screen) from anywhere; on it, the list
//!   takes j/k and the arrows (headers and rows), ← and → (fold), `1` to `3` (tabs),
//!   Enter (the cause), `w`, `y`, and the pane the chain keys, see [`crate::issues`];
//!   on the dashboard, the content region takes `1` `2` `3` (range), j/k and the
//!   arrows (card cursor), h/l (a mark of the card, with its tooltip) and Enter (opens
//!   the card's section), see [`crate::overview`];
//! - Tab and Shift+Tab move between the open regions;
//! - a key acts only in the region that has the focus; while the filter field has the
//!   focus, j/k type into it, Escape clears it and gives the focus back to the table,
//!   Enter gives the focus back and keeps the filter;
//! - while the context picker is open, it gets every key ([`crate::picker`]): ↑ ↓
//!   move, Enter opens the highlighted context, ⌘E sets its environment, Escape and ⌘O
//!   close it when a context is open (with none open, it cannot close);
//! - a selection (a click, j/k) opens the peek pane on the selected row
//!   ([`crate::peek`]): docked from 1 280 px, a drawer below; `w` swaps its content for
//!   the "Why?" chain of the row (and back); selecting an ExternalSecret asks for its
//!   chain, as the docked panel did, so the chain view follows it there; each screen
//!   keeps its own chain, so the ESO view never shows the chain of a Pod; showing a
//!   screen closes the peek;
//! - `1` to `4` show the n-th saved view of the list ([`crate::lists`]), but in a text
//!   field; a list with fewer views takes the key and does nothing;
//! - Escape in the table leaves the chain view of the peek first, then closes the
//!   peek, then clears the filter;
//! - Enter or `d` on the selected row opens its detail view, `l` on a Pod
//!   opens it on the Logs tab; Escape closes the detail and gives the focus back to the
//!   row (or to the chain it was opened from). In the detail, the arrows Left and Right
//!   move between the tabs; `o` (or `d`), `w`, `e`, `l` and `v` show the Overview, Why,
//!   Events, Logs and YAML tabs; `y` copies the chain of a Pod or an ExternalSecret
//!   from every tab (at once when the app holds it, else once the Why tab showed it);
//!   in the Logs tab, j/k and the page keys scroll (scrolling up stops following the
//!   end, End follows it again), `/` focuses the search of the logs, `n` and `N` go to
//!   the next and previous match (Enter and Shift+Enter in the search field), Escape in
//!   the field clears it, `⇧E` shows the errors only (and every line again); while the
//!   container selector has the focus, every key but Escape goes to it (its
//!   type-ahead), `s` included; in the Why tab the chain keys apply;
//! - in the peek (Cmd+3, Tab), j/k move the selection of the list, Enter opens the
//!   full detail, `l` its logs (a Pod), `w` the chain view, Escape closes the peek and
//!   gives the focus back to the row; in its chain view, j/k and the arrows move
//!   between the nodes, then the "Autres pistes (n)" header and, when it is open, its
//!   rows (rule R2); every move scrolls the new focus into view at the nearest edge
//!   (rule R3). Enter on the header opens or folds it; on a node, Enter is "Ouvrir":
//!   the detail view of that object. `y` is "Copier la chaîne" in Markdown (the JSON
//!   form has its button only), also in the Why tab of the detail. Escape or `w`
//!   goes back to the content of the peek;
//! - `s` (like k9s) opens a shell: on the selected Pod row, in the detail of a
//!   Pod, on a Pod node of the chain. The detail of the Pod opens, then the container
//!   chooser (on the default container), then the confirmation of the host
//!   ([`crate::protected`]). While the identity is not confirmed, `s` only says why
//!   exec is disabled.
//!
//! The reducer is pure: [`handle_key`] changes a [`UiState`] and returns [`Effect`]s,
//! which the UI then runs (send a command, move the DOM focus, scroll a row into view).

use dioxus::prelude::{Code, Key, Modifiers};
use kd_api::detail::DetailTab;
use kd_api::view::{HasKey, ListView, TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};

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
    /// Backspace (⌫): with the command modifier, "Supprimer…" (⌘⌫, Ctrl+⌫ outside
    /// macOS); alone it does nothing.
    Backspace,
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
        }
    }

    /// Reads a Dioxus keyboard event.
    pub fn from_dioxus(key: &Key, code: Code, modifiers: Modifiers) -> KeyInput {
        let command_modifier = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        KeyInput {
            key: key_name(key),
            digit: physical_digit(code),
            bracket_key: code == Code::BracketLeft,
            shift: modifiers.contains(Modifiers::SHIFT),
            command: modifiers.contains(command_modifier),
            alt: modifiers.contains(Modifiers::ALT),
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
    /// The chain panel.
    Chain,
    /// The detail view.
    Detail,
    /// The search field of the logs.
    LogSearch,
    /// The language button of the sidebar foot (when its menu closes).
    LanguageButton,
    /// The "⋯" button of the sidebar foot (when its menu closes).
    MoreButton,
    /// The field of the command palette.
    PaletteInput,
    /// The shortcuts sheet.
    Sheet,
    /// The first "Révéler…" of the key list of a Secret ("Révéler une clé…" of the
    /// palette).
    FirstReveal,
    /// The composer of the assistant panel (⌘J), or "Configurer…" while it is not set up.
    Composer,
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
    /// Scroll the chain panel so that this item is visible, at the nearest edge
    /// (rule R3).
    RevealChainItem(ChainFocus),
    /// Scroll the log lines to this offset, in pixels.
    ScrollLogs(f64),
    /// Copy the text of the YAML tab (the element of its own id).
    CopyYaml,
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
    /// Tell the host the palette is open (`true`, its index is kept up to date) or
    /// closed (`false`). Nothing is sent to the cluster.
    PaletteIndex(bool),
    /// Open the preview of the diagnostic report, as "⋯" does.
    OpenDiagnostic,
    /// Scroll the palette so that its row `index` is visible (nearest edge).
    RevealPaletteRow(usize),
    /// Copy the chain the app already holds for the object of the detail (`y`, the
    /// cause banner, the "⋯" menu), then say so.
    CopyDetailChain,
    /// Scroll the current match of the log search into view, once the log buffer follows
    /// the level filter and the search of the tab (`⇧E` changes the filter).
    ShowLogMatch,
    /// Scroll the row (or group header) of the Issues screen with this key into view,
    /// at the nearest edge ([`crate::issues::stop_key`]).
    RevealIssue(String),
    /// Open this context (Enter or a click in the picker, a context of the palette):
    /// the pick path of rule L2 ([`crate::live::choose_context`]), which starts the
    /// host of a launch with `--context`, or asks first when a dialog or a chain is
    /// open.
    PickContext(String),
    /// Set the environment of a context ("Set environment"; `None`: back to the guess):
    /// saved in the preferences, the list in memory follows. Nothing is sent.
    SetEnvironment {
        /// The context name.
        context: String,
        /// The environment set by hand, `None` for the guess.
        env: Option<kd_shell::Env>,
    },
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
    /// What the keyboard moves through in the chain panel, top to bottom
    /// ([`crate::chain::focus_order`]).
    pub chain_focus: &'a [ChainFocus],
    /// What Enter opens on each node of the chain shown
    /// ([`crate::why_chain::node_objects`]: the node on a chain of the core, the cause
    /// on the "Why?" of an Application or a Certificate).
    pub chain_objects: &'a [(ChainFocus, ObjectKey)],
    /// A chain is shown (the chain view of the peek, the Why tab), a quiet one too:
    /// `y` copies it.
    pub chain_shown: bool,
    /// The logs shown in the Logs tab of the detail.
    pub logs: LogsNav<'a>,
    /// The app already holds the chain of the object of the detail (`y` copies it at
    /// once; otherwise the Why tab asks for it first).
    pub known_chain: bool,
    /// Why exec is disabled right now (an identity not confirmed,
    /// [`crate::protected::block_reason`]); `None`: `s` starts an exec.
    pub exec_block: Option<(kd_api::Code, kd_api::Params)>,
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
    // The popover of a port-forward closes on Escape wherever the focus went.
    if input.is(&KeyName::Escape) && ui.port_forward.popover.take().is_some() {
        return KeyOutcome::handled(Vec::new());
    }
    // An open "⋯" menu (of the detail or of the peek) closes on Escape wherever the
    // focus went, as a dialog keeps its keys: the window shortcuts it holds come back.
    // In the detail, its own keys close it (the search of the logs keeps its focus).
    if input.is(&KeyName::Escape) && ui.focus != Region::Detail && close_menus(ui) {
        return KeyOutcome::handled(Vec::new());
    }
    // The assistant panel closes on Escape before the peek, the detail or a filter:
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
    if input.command
        && let Some(digit) = input.digit
    {
        return match Region::from_digit(digit) {
            Some(region) if ui.available_regions().contains(&region) => {
                KeyOutcome::handled(focus_region_and_reveal(ui, region, cx.chain_focus))
            }
            // Cmd+3 with no chain panel: nothing to focus, but the key is ours.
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
    }
    if input.is_char("s")
        && let Some(pod) = exec_target(ui, cx)
    {
        let effects = match &cx.exec_block {
            Some((code, params)) => vec![Effect::ProtectedReason {
                code: *code,
                params: params.clone(),
            }],
            None => start_exec(ui, table, pod),
        };
        return KeyOutcome::handled(effects);
    }
    // ⇧F: "Redirection de port…" of the open detail or the selected row (a Pod, Service,
    // Deployment or StatefulSet). It only asks the host, which answers with the dialog
    // (or a toast): nothing starts before its Start.
    if input.is_char("F") && input.shift && !in_text_field(ui) {
        if shortcuts_locked(ui, cx) {
            return KeyOutcome::handled(Vec::new());
        }
        if let Some(object) = delete_target(ui, cx).filter(crate::port_forward::offered) {
            return KeyOutcome::handled(vec![Effect::Send {
                table,
                command: crate::port_forward::request(&object, None, None),
            }]);
        }
    }
    // ⌘⌫: "Supprimer…" of the open detail or the selected row. It only asks the host,
    // which answers with the dialog: nothing is deleted before the object name is
    // typed. A text field keeps it (its own editing), a dialog or a menu holds it.
    if input.command
        && input.key == KeyName::Backspace
        && !input.shift
        && !input.alt
        && !in_text_field(ui)
    {
        if shortcuts_locked(ui, cx) {
            return KeyOutcome::handled(Vec::new());
        }
        if let Some(object) = delete_target(ui, cx) {
            return KeyOutcome::handled(vec![Effect::Send {
                table,
                command: crate::protected::delete_request(&object),
            }]);
        }
    }
    match ui.focus {
        Region::Sidebar => sidebar_key(ui, input, cx),
        Region::Table if ui.screen == Screen::Overview => crate::overview::overview_key(ui, input),
        Region::Table if ui.screen == Screen::Issues => crate::issues::list_key(ui, input, cx),
        Region::Table => table_key(ui, input, cx),
        Region::Chain if ui.screen == Screen::Issues => crate::issues::pane_key(ui, input, cx),
        Region::Chain => peek_key(ui, input, cx),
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
            Chord::Namespaces => {
                crate::palette::open_palette(ui, crate::palette::PaletteMode::Namespace)
            }
            Chord::Picker => open_picker(ui, cx.current_context.map(str::to_string)),
            Chord::Back => go_back(ui),
            Chord::Assistant => crate::assistant::toggle(ui),
        }
    }
}

/// Whether `input` is a command shortcut of the window: ⌘K, ⌘O, ⌘⇧N, ⌘[, ⌘J, ⌘0 to ⌘9 (Ctrl
/// outside macOS). The command palette holds them while it is open and lets every other
/// command chord reach its field (⌘A, ⌘⌫, ⌘←…).
pub fn is_window_chord(input: &KeyInput) -> bool {
    Chord::of(input).is_some() || (input.command && input.digit.is_some())
}

/// Whether the window shortcuts (⌘K, `?`, ⌘O, ⌘⇧N, ⌘J, the G keys, ⌘[) are locked: a
/// protected flow is under way (the exec waiting for its detail, the container
/// chooser, a confirmation), or a dialog, a menu or the popover of a port-forward is
/// open. The same lock as the language button of the sidebar foot.
pub fn shortcuts_locked(ui: &UiState, cx: &KeyContext<'_>) -> bool {
    cx.dialog_open
        || ui.protected.exec_pending.is_some()
        || ui.protected.chooser.is_some()
        || ui.port_forward.popover.is_some()
        || ui.diagnostic.is_some()
        || ui.assistant.settings.is_some()
        || ui.language_menu.open
        || ui.more_menu
        || ui.peek.menu
        || ui
            .detail
            .as_ref()
            .is_some_and(|detail| detail.menu || detail.why_menu)
        || ui.picker.open
}

/// Whether the focus is in a text field the reducer knows of: the filter of the list,
/// the search of the logs or its container selector, the composer of the assistant
/// (their keys type). The palette, the picker and the confirmation keep their keys
/// before this is asked.
pub fn in_text_field(ui: &UiState) -> bool {
    if ui.assistant.focused {
        return true;
    }
    if ui.focus == Region::Table && ui.table(ui.active_table()).filter_focused {
        return true;
    }
    ui.focus == Region::Detail
        && ui.detail.as_ref().is_some_and(|detail| {
            detail.tab == DetailTab::Logs
                && (detail.logs.search.focused || detail.logs.container_focused)
        })
}

/// G then I, P, E or O within [`crate::state::GO_WINDOW`]: Issues, Pods, External
/// Secrets or the dashboard. G starts the sequence (`started`: when the G before this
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
    ui.sidebar_cursor = screen.into();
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
    if ui.screen != target.screen || (ui.detail.is_some() && target.detail.is_none()) {
        effects.extend(go_to(ui, target.screen));
    }
    if let Some(key) = target.detail {
        let table = ui.active_table();
        effects.extend(open_detail(ui, table, key, DetailTab::Overview));
    }
    ui.history = history;
    effects
}

/// Moves the focus to `region`.
pub fn focus_region(ui: &mut UiState, region: Region) -> Vec<Effect> {
    if region == Region::Chain && !ui.peek_visible() {
        return Vec::new();
    }
    // A "⋯" menu closes when the focus leaves its region (Tab, ⌘1…⌘4, a click on the
    // sidebar): it never holds the window shortcuts from a region the user left. So
    // does the popover of a port-forward, whatever the region.
    ui.port_forward.popover = None;
    if region != Region::Detail
        && let Some(detail) = ui.detail.as_mut()
    {
        detail.menu = false;
        detail.why_menu = false;
    }
    // The "⋯" of the issue pane closes when the list takes the focus back.
    if !matches!(region, Region::Table | Region::Chain)
        || (ui.screen == Screen::Issues && region == Region::Table)
    {
        ui.peek.menu = false;
    }
    ui.focus = region;
    let table = ui.active_table();
    ui.table_mut(table).filter_focused = false;
    if region == Region::Sidebar {
        ui.sidebar_cursor = ui.screen.into();
    }
    vec![Effect::Focus(FocusTarget::of_region(region))]
}

/// [`focus_region`] from the keyboard: entering the chain panel also scrolls its
/// keyboard cursor into view (rule R3) when the panel gets the focus.
fn focus_region_and_reveal(ui: &mut UiState, region: Region, order: &[ChainFocus]) -> Vec<Effect> {
    let mut effects = focus_region(ui, region);
    if ui.focus == Region::Chain
        && region == Region::Chain
        && let Some(item) = crate::chain::focused_item(chain_cursor(ui), order)
    {
        effects.push(Effect::RevealChainItem(item));
    }
    effects
}

/// Closes the "⋯" menus of the detail and of the peek, and the popover of a
/// port-forward; whether one was open.
fn close_menus(ui: &mut UiState) -> bool {
    let detail = ui.detail.as_mut().is_some_and(|detail| {
        let open = detail.menu || detail.why_menu;
        detail.menu = false;
        detail.why_menu = false;
        open
    });
    let peek = std::mem::replace(&mut ui.peek.menu, false);
    let popover = ui.port_forward.popover.take().is_some();
    detail || peek || popover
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

/// Keys while the filter field has the focus.
fn filter_key(ui: &mut UiState, input: &KeyInput, table: TableId) -> KeyOutcome {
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
/// screen, as from the list (its tabs are in the main bar; not under a detail, which
/// hides them).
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
    if ui.screen != Screen::Overview
        && ui.detail.is_none()
        && let Some(index) = crate::lists::digit(input)
    {
        let views = crate::lists::views(ui.screen, cx.kind_views);
        let table = ui.active_table();
        return KeyOutcome::handled(crate::lists::set_view_at(ui, table, &views, index));
    }
    if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        ui.sidebar_cursor = ui.kinds.step(ui.sidebar_cursor, true);
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        ui.sidebar_cursor = ui.kinds.step(ui.sidebar_cursor, false);
        return KeyOutcome::handled(Vec::new());
    }
    match ui.sidebar_cursor {
        SidebarStop::Screen(screen) if input.is(&KeyName::Enter) => {
            let mut effects = show_screen(ui, screen);
            effects.extend(focus_region(ui, Region::Table));
            KeyOutcome::handled(effects)
        }
        // A section title: Enter opens or folds it, → opens it, ← folds it; the
        // cursor stays on the title (j then walks into its kinds).
        SidebarStop::Section(category) => {
            let folded = ui.kinds.folded.contains(&category);
            let fold = if input.is(&KeyName::Enter) {
                !folded
            } else if input.is(&KeyName::ArrowRight) {
                false
            } else if input.is(&KeyName::ArrowLeft) {
                true
            } else {
                return KeyOutcome::ignored();
            };
            if fold {
                ui.kinds.folded.insert(category);
            } else {
                ui.kinds.folded.remove(&category);
            }
            KeyOutcome::handled(Vec::new())
        }
        // A row of the port-forwards: Enter opens its popover, whose first button
        // takes the focus (its other buttons are a Tab away).
        SidebarStop::Forward(id) if input.is(&KeyName::Enter) => {
            ui.port_forward.popover = Some(id);
            KeyOutcome::handled(Vec::new())
        }
        SidebarStop::Screen(_) | SidebarStop::Forward(_) => KeyOutcome::ignored(),
    }
}

/// Shows `screen` (sidebar): an open detail view closes first, so that the table of
/// the screen is shown. A generic kind opens its table (`OpenKind`); leaving it closes
/// the table (`CloseKind`, its watch stops a little later).
pub fn show_screen(ui: &mut UiState, screen: Screen) -> Vec<Effect> {
    let before = ui.place();
    let mut effects = Vec::new();
    // A copy of a chain asked from the palette waits for the screen it was asked on.
    ui.chain_copy_pending = None;
    let previous = ui.screen;
    let leaving_why = previous.has_why() && screen != previous;
    let leaving_issues = previous == Screen::Issues && screen != previous;
    if ui.detail.is_some() {
        // Leaving the Argo CD or cert-manager view: the `CloseDetail` of the detail
        // stops the detail of its "Why?" too, nothing is asked again. So does leaving
        // the Issues screen for the detail its `w` asked for.
        if leaving_why {
            ui.why.key = None;
        }
        if leaving_issues {
            ui.issues.why = None;
            ui.issues.detail_sent = None;
        }
        effects = close_detail(ui);
    }
    if leaving_why {
        effects.extend(crate::why::close_why(ui));
    }
    if leaving_issues {
        effects.extend(crate::issues::close_why(ui));
    }
    ui.show_screen(screen);
    // The generic tables, the Argo CD view (the table of Applications) and the
    // cert-manager view (the table of Certificates) open their kind; leaving them for
    // another screen closes it.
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

/// The object ⌘⌫ asks to delete: the object of the open detail (not while a field of
/// its Logs tab is typed in), otherwise the selected row of the list shown. Never the
/// sidebar, the Issues or dashboard rows (not objects), the chain or the peek, and never
/// an owner (no group, version or plural).
pub fn delete_target(ui: &UiState, cx: &KeyContext<'_>) -> Option<ObjectKey> {
    let object = match ui.focus {
        Region::Detail => {
            let detail = ui.detail.as_ref()?;
            let typing = detail.tab == DetailTab::Logs
                && (detail.logs.search.focused || detail.logs.container_focused);
            (!typing).then(|| detail.key.clone())
        }
        Region::Table if matches!(ui.screen, Screen::Overview | Screen::Issues) => None,
        Region::Table if ui.detail.is_none() => {
            let table = cx.table.table_id();
            ui.table(table)
                .displayed_selection(cx.table.published_selection())
        }
        Region::Sidebar | Region::Table | Region::Chain => None,
    };
    object.filter(|key| key.kind != Kind::Owner)
}

/// The Pod `s` opens a shell in (like k9s): the selected row of the Pods
/// table, the Pod of the detail, or a Pod node of the chain panel (the focused node,
/// else the starting point). `None` elsewhere: `s` does nothing.
fn exec_target(ui: &UiState, cx: &KeyContext<'_>) -> Option<ObjectKey> {
    let pod = match ui.focus {
        Region::Sidebar => None,
        // The dashboard has no row.
        Region::Table if ui.screen == Screen::Overview => None,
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
            // A form control of the Logs tab takes the typed letters.
            let typing = detail.tab == DetailTab::Logs
                && (detail.logs.search.focused || detail.logs.container_focused);
            (!typing).then(|| detail.key.clone())
        }
        Region::Chain if ui.chain_visible() => chain_exec_target(
            ui.chain.cursor,
            cx.chain_focus,
            cx.chain_objects,
            ui.chain.start.as_ref(),
        ),
        // The content of the peek: its object.
        Region::Chain => {
            crate::peek::object(ui, cx.table.table_id(), cx.table.published_selection())
        }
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

/// The Pod `s` opens a shell in from the chain of the core shown in the peek, and the
/// one its "Open a shell" offers: the focused node when it is a Pod (none when it is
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
    if input.is_char("c") && table == TableId::Resources {
        // "Toutes les colonnes" / "Colonnes principales" of the generic table.
        ui.kinds.all_columns = !ui.kinds.all_columns;
        return KeyOutcome::handled(Vec::new());
    }
    if let Some(index) = crate::lists::digit(input) {
        let views = crate::lists::views(ui.screen, cx.kind_views);
        return KeyOutcome::handled(crate::lists::set_view_at(ui, table, &views, index));
    }
    if input.is_char("w") && crate::peek::has_chain_view(ui.screen) {
        // The chain of the selected row, in the peek (and back to its content).
        let selected = ui
            .table(table)
            .displayed_selection(view.published_selection());
        return match selected {
            Some(key) => KeyOutcome::handled(crate::peek::toggle_chain(ui, table, key)),
            None => KeyOutcome::ignored(),
        };
    }
    let detail_tab = if input.is(&KeyName::Enter) || input.is_char("d") {
        Some(DetailTab::Overview)
    } else if input.is_char("l") && table == TableId::Pods {
        Some(DetailTab::Logs)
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
        // The chain view of the peek goes back to its content first, then the peek
        // closes (the row stays selected); the filter is cleared only without a peek.
        if ui.peek_visible() && ui.chain.open {
            return KeyOutcome::handled(crate::peek::back_to_content(ui));
        }
        if ui.peek_visible() {
            return KeyOutcome::handled(crate::peek::close(ui));
        }
        let state = ui.table_mut(table);
        if state.filter_draft.is_empty() {
            return KeyOutcome::ignored();
        }
        state.filter_draft.clear();
        return KeyOutcome::handled(vec![set_filter(table, "")]);
    }
    match step_of(input, ui.table(table).viewport_height) {
        Some(step) => KeyOutcome::handled(move_selection(ui, view, step)),
        None => KeyOutcome::ignored(),
    }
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

/// Keys while the peek has the focus: its chain view takes the chain keys; its content
/// takes j/k (the selection of the list moves, the focus stays), Enter (the full
/// detail), `l` (the logs of a Pod), `w` (the chain view), `1` to `4` (the views) and
/// Escape (closes it, the focus goes back to the row).
fn peek_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    let table = cx.table.table_id();
    if ui.chain_visible() || ui.why_visible() {
        if input.is(&KeyName::Escape) || input.is_char("w") {
            return KeyOutcome::handled(crate::peek::back_to_content(ui));
        }
        // The same keys on the chain of the core and on the "Why?" of an Application
        // or a Certificate: moving through it sends nothing.
        return chain_move_key(ui, input, cx);
    }
    if input.is(&KeyName::Escape) {
        return KeyOutcome::handled(crate::peek::close(ui));
    }
    if let Some(index) = crate::lists::digit(input) {
        let views = crate::lists::views(ui.screen, cx.kind_views);
        return KeyOutcome::handled(crate::lists::set_view_at(ui, table, &views, index));
    }
    let object = crate::peek::object(ui, table, cx.table.published_selection());
    let Some(object) = object else {
        return KeyOutcome::ignored();
    };
    if input.is_char("w") && crate::peek::has_chain_view(ui.screen) {
        return KeyOutcome::handled(crate::peek::toggle_chain(ui, table, object));
    }
    let tab = if input.is(&KeyName::Enter) || input.is_char("d") {
        Some(DetailTab::Overview)
    } else if input.is_char("l") && object.kind == Kind::Pod {
        Some(DetailTab::Logs)
    } else {
        None
    };
    if let Some(tab) = tab {
        return KeyOutcome::handled(open_detail(ui, table, object, tab));
    }
    match step_of(input, ui.table(table).viewport_height) {
        Some(step) => KeyOutcome::handled(move_selection(ui, cx.table, step)),
        None => KeyOutcome::ignored(),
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
/// `Select` command goes to the core, which freezes the order, and the peek opens on
/// the row (or follows it).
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
    // From the ESO table, the chain follows the selected ExternalSecret, as the docked
    // panel asked for it: the chain view of the peek follows it too.
    if table == TableId::ExternalSecrets {
        effects.extend(request_chain(ui, table, key.clone()));
    }
    crate::peek::follow(ui, &key);
    effects
}

/// Opens the peek on `start` with its chain view and asks the core for its chain (the
/// command carries the generation of `table`, the view the object was picked from).
/// Asking again for the chain already shown sends nothing and keeps the expanded
/// groups.
pub fn open_chain(ui: &mut UiState, table: TableId, start: ObjectKey) -> Vec<Effect> {
    let effects = request_chain(ui, table, start.clone());
    crate::peek::follow(ui, &start);
    ui.chain.open = true;
    effects
}

/// Asks the core for the chain of `start` without showing it: the chain view of the
/// peek shows it (`w`), the cause banner reads it. Asking again for the chain already
/// shown sends nothing and keeps the expanded groups.
pub fn request_chain(ui: &mut UiState, table: TableId, start: ObjectKey) -> Vec<Effect> {
    if ui.chain.start.as_ref() == Some(&start) && ui.chain.request_sent {
        return Vec::new();
    }
    ui.chain = ChainUi {
        open: ui.chain.open,
        start: Some(start.clone()),
        request_sent: true,
        ..ChainUi::default()
    };
    vec![Effect::Send {
        table,
        command: Command::RequestChain { start },
    }]
}

/// Leaves the chain view of the peek (its back button, Escape, `w`): the content of
/// the peek shows again.
pub fn close_chain(ui: &mut UiState) -> Vec<Effect> {
    ui.chain_copy_pending = None;
    crate::peek::back_to_content(ui)
}

/// A click on a row of a list (`ui::tables`, the generic table): the peek opens on it,
/// in a drawer over the table under 1 280 px. The second click of a double click on the
/// row then lands in that drawer, so the row and the time are kept for the drawer's
/// click guard ([`UiState::drawer_click_origin`], [`chain_click`],
/// [`drawer_double_click`]).
pub fn note_row_click(ui: &mut UiState, table: TableId, key: ObjectKey) {
    let at = ui.clock.now();
    ui.chain.row_click = (!ui.chain_docked()).then_some(RowClick { table, key, at });
}

/// A click in the chain panel (a node, a group, "Autres pistes", "Ouvrir", "Copier la
/// chaîne", "Copier en JSON", the close button): ignored while the drawer's click guard
/// runs, since it is the second click of a double click on the row that opened the
/// drawer ([`UiState::drawer_click_origin`]). Otherwise `click` runs.
pub fn chain_click(
    ui: &mut UiState,
    click: impl FnOnce(&mut UiState) -> Vec<Effect>,
) -> Vec<Effect> {
    if ui.drawer_click_origin().is_some() {
        return Vec::new();
    }
    click(ui)
}

/// A double click in the chain drawer. While its click guard runs, the double click
/// started on the row whose click opened the drawer: it opens the detail of that row,
/// as the row's own double click does (Escape goes back to the row). Otherwise it does
/// nothing here (a node opens its own detail).
pub fn drawer_double_click(ui: &mut UiState) -> Vec<Effect> {
    let Some(origin) = ui.drawer_click_origin().cloned() else {
        return Vec::new();
    };
    ui.chain.row_click = None;
    ui.focus = Region::Table;
    open_detail(ui, origin.table, origin.key, DetailTab::Overview)
}

/// The object whose "Why?" is read from its summary (an Application, a Certificate)
/// when the chain keys apply to it: the Why tab of its detail, or the chain view of its
/// peek. `None`: the keys apply to the chain of the core ([`crate::state::ChainUi`]).
pub fn summary_target(ui: &UiState) -> Option<ObjectKey> {
    match &ui.detail {
        Some(detail) => matches!(detail.key.kind, Kind::Resource(_)).then(|| detail.key.clone()),
        // The full "Why?" of the cause of an issue (`w` on an Application or a
        // Certificate).
        None if ui.screen == Screen::Issues => ui.issues.why.clone(),
        None if ui.why_visible() => ui.why.key.clone(),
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
            None => ui.peek.menu,
        };
        if menu_open {
            return KeyOutcome::ignored();
        }
        // Enter opens or folds "Autres pistes" and sibling groups (the cursor is on the
        // header, which stays drawn); on a node it is "Ouvrir": the detail view of what
        // [`KeyContext::chain_objects`] names (the node on a chain of the core, the
        // cause on an adapter, as "Open <kind> ↵"), never of the detail shown.
        let mut effects = Vec::new();
        match focused {
            Some(ChainFocus::OtherLeads) if issue_chain(ui) => {
                ui.issues.other_leads_open = !ui.issues.other_leads_open;
            }
            Some(ChainFocus::OtherLeads) if summary.is_none() => {
                ui.chain.other_leads_open = !ui.chain.other_leads_open;
            }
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
                    let table = ui.active_table();
                    effects = open_detail(ui, table, key, DetailTab::Overview);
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

/// Opens the detail view of `key` on `tab`: `OpenDetail` goes to the core
/// (tagged with the generation of `table`), the detail takes the focus and the place
/// of the table. Opening another object from the detail (its Why tab, its related
/// objects, a link of a message) keeps where Escape goes back to.
pub fn open_detail(
    ui: &mut UiState,
    table: TableId,
    key: ObjectKey,
    tab: DetailTab,
) -> Vec<Effect> {
    let before = ui.place();
    let (return_focus, saved_chain) = match ui.detail.take() {
        Some(previous) => (previous.return_focus, previous.saved_chain),
        None if ui.focus == Region::Chain => (Region::Chain, None),
        None => (Region::Table, None),
    };
    let tabs = DetailTab::for_kind(key.kind);
    let tab = if tabs.contains(&tab) {
        tab
    } else {
        DetailTab::Overview
    };
    // The panel goes away: so does its "Copié" note.
    ui.chain.copied = None;
    ui.peek.menu = false;
    // The detail asks the core for its object itself; the peek asks again for its own
    // once the detail closes.
    ui.peek.detail_sent = None;
    let mut detail = DetailUi::new(key.clone(), DetailTab::Overview, return_focus);
    detail.saved_chain = saved_chain;
    // The second click of a double click lands on the detail: its protected buttons
    // ignore clicks for a moment (`UiState::detail_click_guarded`).
    detail.opened_at = Some(ui.clock.now());
    ui.detail = Some(detail);
    let active = ui.active_table();
    ui.table_mut(active).filter_focused = false;
    ui.focus = Region::Detail;
    let mut effects = vec![
        Effect::Send {
            table,
            command: Command::OpenDetail { key },
        },
        Effect::Focus(FocusTarget::Detail),
    ];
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
/// otherwise it offers to ask). A generic kind has no chain: its relations come with
/// its detail.
pub fn why_requested(ui: &UiState) -> bool {
    ui.detail.as_ref().is_some_and(|detail| {
        matches!(detail.key.kind, Kind::Resource(_))
            || (ui.chain.start.as_ref() == Some(&detail.key) && ui.chain.request_sent)
    })
}

/// Asks for the chain of the object of the detail for its Why tab (`w`, Enter or "See
/// the chain" on the tab): the chain panel as it was is kept to be put back when the
/// detail closes. Asking again for the chain already asked for sends nothing.
pub fn request_why(ui: &mut UiState, table: TableId) -> Vec<Effect> {
    let Some(detail) = ui.detail.as_mut() else {
        return Vec::new();
    };
    if matches!(detail.key.kind, Kind::Resource(_)) || !detail.tabs().contains(&DetailTab::Why) {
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
        // The Why tab and its "Copié" note go away, and the menus close.
        ui.chain.copied = None;
        detail.copied = false;
        detail.menu = false;
        detail.why_menu = false;
    }
    let key = detail.key.clone();
    if detail.tab == DetailTab::Yaml && tab != DetailTab::Yaml {
        detail.yaml_requested = false;
    }
    detail.tab = tab;
    detail.logs.search.focused = false;
    detail.logs.container_focused = false;
    let mut effects = Vec::new();
    match tab {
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
        // The relations of a generic kind come with its detail: no chain.
        DetailTab::Why if ask_chain && !matches!(key.kind, Kind::Resource(_)) => {
            effects.extend(request_why(ui, table));
        }
        _ => {}
    }
    effects
}

/// Closes the detail view (Escape): `CloseDetail` goes to the core (it stops the YAML
/// request and the log session), the chain panel comes back as it was (asked for
/// again when the Why tab replaced it) and the focus goes back to where the
/// detail was opened from.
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
    // The peek under the detail shows again and asks for its detail again.
    ui.peek.detail_sent = None;
    let mut effects = vec![Effect::Send {
        table,
        command: Command::CloseDetail,
    }];
    // So does the "Why?" of an Application or a Certificate under it when the detail
    // closed was another object (its cause, opened from it): the app holds one detail,
    // and the "Why?" reads that of its own object. Only a "Why?" on screen again asks:
    // the object of a "Why?" the user left (another row selected since) is not read.
    if ui.why_visible()
        && let Some(key) = ui.why.key.clone()
        && key != detail.key
    {
        effects.push(Effect::Send {
            table: TableId::Resources,
            command: Command::OpenDetail { key },
        });
    }
    // The same for the full "Why?" of the issue pane (`w` on an Application or a
    // Certificate) under a detail of another object, while the pane still shows it.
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

/// Keys while the detail view has the focus.
fn detail_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    let Some(detail) = ui.detail.as_ref() else {
        return KeyOutcome::ignored();
    };
    let table = ui.active_table();
    let tab = detail.tab;
    if (detail.menu || detail.why_menu) && input.is(&KeyName::Escape) {
        // The "⋯" menu closes first, wherever the focus is (the search of the logs
        // keeps its text and its focus); the detail stays.
        let search = tab == DetailTab::Logs && detail.logs.search.focused;
        let mut effects = close_detail_menu(ui);
        if search {
            effects = vec![Effect::Focus(FocusTarget::LogSearch)];
        }
        return KeyOutcome::handled(effects);
    }
    if tab == DetailTab::Logs && detail.logs.search.focused {
        return log_search_key(ui, input, cx.logs);
    }
    // The container selector takes every key but Escape (its type-ahead).
    if tab == DetailTab::Logs && detail.logs.container_focused && !input.is(&KeyName::Escape) {
        return KeyOutcome::ignored();
    }
    if input.is(&KeyName::Escape) {
        return KeyOutcome::handled(close_detail(ui));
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
    } else if input.is_char("l") && detail.key.kind == Kind::Pod {
        Some(DetailTab::Logs)
    } else if input.is_char("w") && detail.tabs().contains(&DetailTab::Why) {
        Some(DetailTab::Why)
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
    // `y` copies the chain of the object from every tab where a chain applies (a Pod,
    // an ExternalSecret); the Why tab keeps its own `y` (the chain shown).
    if input.is_char("y") && tab != DetailTab::Why && has_chain(&detail.key) {
        return KeyOutcome::handled(copy_detail_chain(ui, cx.known_chain));
    }
    match tab {
        DetailTab::Logs => logs_key(ui, input, cx.logs),
        DetailTab::Why => chain_move_key(ui, input, cx),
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
/// tab opens, which asks for it as `w` does, and it is copied once it is shown.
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
    let table = ui.active_table();
    let mut effects = select_tab(ui, table, DetailTab::Why);
    ui.chain_copy_pending = Some(key);
    effects.push(Effect::Focus(FocusTarget::Detail));
    effects
}

/// Closes the "⋯" menu of the detail; the focus goes back to the detail.
pub fn close_detail_menu(ui: &mut UiState) -> Vec<Effect> {
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu = false;
        detail.why_menu = false;
    }
    vec![Effect::Focus(FocusTarget::Detail)]
}

/// The ← of the breadcrumb: ⌘[ (the last place of the history); with no place to go
/// back to, the detail closes onto its list.
pub fn crumb_back(ui: &mut UiState) -> Vec<Effect> {
    let effects = go_back(ui);
    if effects.is_empty() && ui.detail.is_some() {
        return close_detail(ui);
    }
    effects
}

/// The kind crumb of the breadcrumb: the list of the object (`screen`), its row
/// selected and its peek open. When that list is under the detail with the object
/// selected, the detail only closes; otherwise the list shows and selects the row once
/// it holds it, as "open in peek" of the palette does.
pub fn crumb_list(ui: &mut UiState, screen: Screen, selected: Option<&ObjectKey>) -> Vec<Effect> {
    let Some(key) = ui.detail.as_ref().map(|detail| detail.key.clone()) else {
        return Vec::new();
    };
    let table = screen.table();
    let shown = ui.table(table).displayed_selection(selected);
    if ui.screen == screen && shown.as_ref() == Some(&key) {
        return close_detail(ui);
    }
    crate::palette::show_in_list(ui, key, screen)
}

/// The namespace crumb of the breadcrumb: the list of the object (`screen`) with its
/// namespace token set to `namespace`, as the token itself sets it.
pub fn crumb_namespace(ui: &mut UiState, screen: Screen, namespace: String) -> Vec<Effect> {
    if ui.detail.is_none() {
        return Vec::new();
    }
    let mut effects = go_to(ui, screen);
    let table = screen.table();
    let command = match table {
        TableId::Resources => Command::SetKindNamespace {
            namespace: Some(namespace),
        },
        _ => Command::SetNamespace {
            table,
            namespace: Some(namespace),
        },
    };
    effects.push(Effect::Send { table, command });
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
/// search match stays where it was shown). Changes under a tenth of a pixel are
/// ignored.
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

/// After a change of the layout of the lines (from `before`): a view that does not
/// follow the end keeps the line a third down the view where it is.
fn keep_the_line_read(
    logs: &mut crate::state::LogsUi,
    before: &crate::logs::RowLayout,
    buffer: &LogBuffer,
) -> Vec<Effect> {
    if logs.following() {
        return Vec::new();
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
/// follow the end keeps the line a third down the view where it is.
pub fn toggle_wrap(ui: &mut UiState, buffer: &LogBuffer) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    let before = buffer.row_layout(logs.wrap_geometry());
    logs.wrap = !logs.wrap;
    keep_the_line_read(logs, &before, buffer)
}

/// Shows the lines of `level` only (or every line): the search counts and moves among
/// the lines shown, from its first match.
pub fn set_log_level(ui: &mut UiState, level: LevelFilter) -> Vec<Effect> {
    let Some(logs) = ui.detail.as_mut().map(|detail| &mut detail.logs) else {
        return Vec::new();
    };
    if logs.level != level {
        logs.level = level;
        logs.search.current = 0;
    }
    Vec::new()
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

fn set_filter(table: TableId, text: &str) -> Effect {
    Effect::Send {
        table,
        command: Command::SetFilter {
            table,
            text: text.to_string(),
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
}
