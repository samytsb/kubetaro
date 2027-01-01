//! The Dioxus components.
//!
//! [`App`] is the only component with hooks. It holds the UI state in a signal, takes one
//! [`Frame`] from the [`Source`] per render, and calls plain render functions, one module
//! per part of the window (sidebar and its foot, main bar, the Issues screen [`issues`]
//! and its pane, Pods screen, ESO view, the page of the port-forwards [`port_forward`],
//! the shared "Why?" [`why`], context picker), plus the banner slot, the dialogs of live
//! mode, the command
//! palette ([`palette`], ⌘K), the shortcuts sheet ([`shortcuts`], `?`), and the
//! assistant panel ([`assistant`], ⌘J) with its settings dialog
//! ([`assistant_settings`]).
//!
//! # The window
//!
//! From back to front (the layers are the table at the top of `assets/frame.css`): the
//! picture of the header ([`header`]), mounted on every screen and seen on the Overview only;
//! the main panel; the sidebar on the window background, full height (the traffic lights in
//! its top 44 px), or its rail ([`crate::frame`]). On the Overview the panel has no ground
//! (`.main.over`): the picture shows through it. On the other screens (`.main.triage`) it is
//! inset by 8 px at the top, right and bottom. Its main bar ([`mainbar`], with the saved views
//! of a list, [`lists`], and the light of the frame, [`light`]) is on top, then the one banner
//! slot (rule L6), then the screen, or the detail of an object in its place ([`detail`],
//! [`crate::drawer`]); the Issues screen has the issue pane on its right, docked from
//! 1 280 px and over the issues below ([`issues`]).
//!
//! # Focus
//!
//! The keys of the window are read by one `onkeydown` on `.app`: they work only while
//! the DOM focus is inside it. Every focus move ([`Effect::Focus`]) checks that its
//! element is still in the page; when it is gone (or never mounted), the focus goes to
//! `.app` itself, never to `<body>`. An overlay that goes away (the palette, the sheet,
//! a menu, the drawer, a dialog) gives the focus back to its region the same way.
//! Those functions receive a [`View`] and return an [`Element`]; their event handlers
//! change the state and run [`Effect`]s through [`run_effects`].
//!
//! # Re-rendering
//!
//! The engine thread signals a notifier when it has news (kd-shell waker). A task of
//! [`App`] awaits that notifier, drains the events into [`HostData`], reconciles the
//! selections in flight, then bumps a revision signal that [`App`] reads: the whole
//! window re-renders from a fresh frame. Scrolling re-renders on its own (the scroll
//! offset is UI state), and slices the published view synchronously.

pub mod access;
pub mod actions;
pub mod application_set;
pub mod argo_rollout;
pub mod argo_tabs;
pub mod assistant;
pub mod assistant_settings;
pub mod badges;
pub mod banner;
pub mod cause;
pub mod cert_manager;
pub mod changes;
pub mod charts;
pub mod checks;
pub mod clusters;
pub mod compare;
pub mod compliance;
pub mod compliance_orders;
pub mod create;
mod debug_shell;
pub mod detail;
pub mod diagnostic;
pub mod dialogs;
pub mod edit;
pub mod eso;
pub mod eso_history;
pub mod files_tab;
pub mod foot;
pub mod group;
pub mod header;
mod helm;
pub mod icons;
pub mod incident;
pub mod issues;
pub mod kinds;
pub mod light;
pub mod lists;
pub mod logs_tab;
pub mod mainbar;
pub mod new_version;
pub mod notify;
pub mod operate;
pub mod overview;
pub mod palette;
pub mod picker;
pub mod port_forward;
pub mod ports;
pub mod prometheus_setting;
pub mod protected;
pub mod quit;
pub mod release_changes;
pub mod rollout;
pub mod row_menu;
mod saved_forwards;
pub mod scans;
pub mod scans_tab;
pub mod secret_values;
pub mod shell_panel;
pub mod shortcuts;
pub mod sidebar;
pub mod sizing;
pub mod tables;
pub mod talk;
pub mod typed;
pub mod upgrade;
pub mod usage;
pub mod usage_history;
pub mod volume_usage;
pub mod why;
mod why_deletion;
mod why_scaling;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::codes::CodeFamily;
use kd_api::view::TableId;
use kd_api::{Code, Event, Params};
use kd_catalog::Catalog;

use crate::chain::{ChainFocus, below_filter_row, nearest_scroll_top, why_clear_area};
use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, close_picker, handle_key};
use crate::live::{
    ContextChoice, ModalKey, approval_to_show, choose_context, context_named, modal, modal_key,
};
use crate::logs::Reading;
use crate::shortcuts::Stroke;
use crate::source::{Frame, HostData, IssueNarrowing, Source};
use crate::state::{Region, Screen, UiState, WindowSize};
use crate::table::{free_height, reveal_scroll_top};

/// What the app is launched with (given to Dioxus as a root context).
#[derive(Debug, Clone)]
pub struct AppContext {
    /// Where the data comes from.
    pub source: Source,
    /// The text catalog. Its locale is the language the window opens in ([`App`]
    /// replaces the `language` of `initial` with it); each render then uses it in
    /// [`UiState::language`].
    pub catalog: Catalog,
    /// Where the language picked in the sidebar foot is saved; `None` saves nothing
    /// (tests, no `HOME`).
    pub preferences: Option<kd_shell::settings::PreferencesWriter>,
    /// The UI state at start (tests open the picker this way).
    pub initial: UiState,
    /// The folder a download of the logs goes to (the Downloads folder of the user);
    /// `None` turns the download off (no `HOME`, the fixtures). The tests give a
    /// temporary folder: they never write to the real one.
    pub downloads: Option<std::path::PathBuf>,
}

/// The mounted elements that can get the DOM focus or be scrolled.
#[derive(Clone, Copy)]
pub struct Handles {
    /// The root `.app` element: the focus falls back to it ([`focus`]).
    pub app: Signal<Option<Rc<MountedData>>>,
    /// Whether the host keeps the index of the palette up to date (the palette or the
    /// drawer is open): the last value sent.
    pub index_wanted: CopyValue<bool>,
    /// The sidebar.
    pub sidebar: Signal<Option<Rc<MountedData>>>,
    /// The scrolled rows of the table of the screen (also its focus target).
    pub table: Signal<Option<Rc<MountedData>>>,
    /// The filter field.
    pub filter: Signal<Option<Rc<MountedData>>>,
    /// The filter field of the context picker.
    pub picker_search: Signal<Option<Rc<MountedData>>>,
    /// The scrolled main panel of the context picker.
    pub picker_scroll: Signal<Option<Rc<MountedData>>>,
    /// The mounted rows of the context picker by context name, to scroll the
    /// highlighted one into view. A row mounted again replaces its entry.
    pub picker_rows: CopyValue<HashMap<String, Rc<MountedData>>>,
    /// The mounted lines of the files box of the picker by position, to scroll the
    /// highlighted one into view. A line is keyed by its position, so after a forget
    /// the element at a position stays and shows the next file without being mounted
    /// again: the position, not the path, finds it. A line created again replaces its
    /// entry; the entries past the last line are never looked up.
    pub picker_files: CopyValue<HashMap<usize, Rc<MountedData>>>,
    /// The issue pane of the Issues screen (its focus target).
    pub chain: Signal<Option<Rc<MountedData>>>,
    /// The scrolled area of the "Why?" shown (the issue pane, the Why tab).
    pub chain_scroll: Signal<Option<Rc<MountedData>>>,
    /// The mounted lines of the chain shown the keyboard can focus, to scroll them into
    /// view (rule R3). A line mounted again replaces its entry.
    pub chain_items: CopyValue<HashMap<ChainFocus, Rc<MountedData>>>,
    /// The detail drawer (its focus target).
    pub detail: Signal<Option<Rc<MountedData>>>,
    /// The scrolled area of the log lines.
    pub log_scroll: Signal<Option<Rc<MountedData>>>,
    /// How far they are scrolled sideways ("Wrap" off).
    pub log_left: CopyValue<f64>,
    /// The search field of the logs.
    pub log_search: Signal<Option<Rc<MountedData>>>,
    /// The scrolled rows of the Files tab.
    pub files_scroll: Signal<Option<Rc<MountedData>>>,
    /// The field of the Files tab a path is typed in.
    pub files_path: Signal<Option<Rc<MountedData>>>,
    /// The scrolled rows of the tab of an Application on screen.
    pub argo_scroll: Signal<Option<Rc<MountedData>>>,
    /// The filter field of what an Application deploys.
    pub argo_filter: Signal<Option<Rc<MountedData>>>,
    /// The mounted rows and group headers of the Issues screen, and the rows of the page of
    /// what changed, by their key, to scroll
    /// the keyboard cursor into view. A row mounted again replaces its entry.
    pub issue_rows: CopyValue<HashMap<String, Rc<MountedData>>>,
    /// The scroll offset of the Issues screen, kept while it is not mounted (a detail,
    /// another screen): it scrolls back there when it is drawn again (not reactive).
    pub issues_scroll: CopyValue<f64>,
    /// The scroll offset of the page of what changed, kept as the one of the Issues screen.
    pub changes_scroll: CopyValue<f64>,
    /// The answer the page of the access rights showed last, and its scroll offset then.
    pub access_scroll: CopyValue<(String, f64)>,
    /// The answer the page "Who can talk to whom" showed last, and its scroll offset then.
    pub talk_scroll: CopyValue<(String, f64)>,
    /// The scroll offset of the page "Right-sizing", kept as the one of the Issues screen.
    pub sizing_scroll: CopyValue<f64>,
    /// The row of that page whose containers were brought into view: once, as it unfolds.
    pub sizing_open: CopyValue<Option<String>>,
    /// The tab the page "Before an upgrade" showed last, and its scroll offset then.
    pub upgrade_scroll: CopyValue<(crate::upgrade::UpgradeTab, f64)>,
    /// The scroll offset of the page "Scan results", kept as the one of the Issues screen.
    pub scans_scroll: CopyValue<f64>,
    /// The tab the page "Compliance" showed last, and its scroll offset then.
    pub compliance_scroll: CopyValue<(crate::compliance::ComplianceTab, f64)>,
    /// The two sides the page "Compare" showed last, and its scroll offset then.
    pub compare_scroll: CopyValue<(String, f64)>,
    /// The filter row that stays over the rows of the page: the one of the Issues screen, of
    /// what changed, of the access rights, of the right-sizing, of the page "Before an
    /// upgrade" or of "Who can talk to whom", the last one mounted.
    pub filter_row: Signal<Option<Rc<MountedData>>>,
    /// The names of the two sides of the page "Compare", which stay under its filter row.
    pub compare_sides: Signal<Option<Rc<MountedData>>>,
    /// The field of the namespace of the other cluster, on the page "Compare".
    pub compare_field: Signal<Option<Rc<MountedData>>>,
    /// The field of the choice of the page "All my clusters".
    pub cluster_find: Signal<Option<Rc<MountedData>>>,
    /// The slab of the Overview: it scrolls when a sentence needs more than its place.
    pub deck: Signal<Option<Rc<MountedData>>>,
    /// The mounted stops of the slab, to bring that of the keyboard into view. A stop
    /// mounted again replaces its entry.
    pub deck_stops: CopyValue<HashMap<crate::overview::Stop, Rc<MountedData>>>,
    /// The Pods counted for the last question the Overview asked: a movement of
    /// the pointer that changes nothing counts nothing again (not reactive).
    pub tally: CopyValue<Option<(crate::overview::Question, Rc<crate::overview::Tally>)>>,
    /// The language button of the sidebar foot.
    pub language_button: Signal<Option<Rc<MountedData>>>,
    /// The "⋯" button of the sidebar foot.
    pub more_button: Signal<Option<Rc<MountedData>>>,
    /// The field of the command palette.
    pub palette_input: Signal<Option<Rc<MountedData>>>,
    /// The scrolled list of the command palette.
    pub palette_list: Signal<Option<Rc<MountedData>>>,
    /// The mounted rows of the palette by their key, to scroll the highlighted one into
    /// view. A row mounted again replaces its entry.
    pub palette_rows: CopyValue<HashMap<String, Rc<MountedData>>>,
    /// The scrolled list of the popover of the namespace token.
    pub namespace_list: Signal<Option<Rc<MountedData>>>,
    /// The mounted rows of that popover by namespace ("*" for "Tous les namespaces"), to
    /// scroll the keyboard row into view. A row mounted again replaces its entry.
    pub namespace_rows: CopyValue<HashMap<String, Rc<MountedData>>>,
    /// The shortcuts sheet.
    pub sheet: Signal<Option<Rc<MountedData>>>,
    /// The buttons of the unfolded row of the port-forwards by position (0: "Copier
    /// l'URL"), for Tab to move between them. A button mounted again replaces its
    /// entry; the entries past the last button are never looked up.
    pub forward_buttons: CopyValue<HashMap<usize, Rc<MountedData>>>,
    /// The two buttons of the confirmation popup of a protected action, for Tab to move
    /// between them. A button mounted again replaces its entry.
    pub popup_buttons: CopyValue<HashMap<crate::protected::ConfirmButton, Rc<MountedData>>>,
    /// The wanted widths of the columns of the lists, kept across renders so that they
    /// only grow while a list scrolls (written while a list renders: not reactive).
    pub columns: CopyValue<crate::table::ColumnMemory>,
    /// The composer of the assistant panel ("Configurer…" while the assistant is not
    /// set up: the panel's first control).
    pub composer: Signal<Option<Rc<MountedData>>>,
    /// The text of the incident report.
    pub incident_text: Signal<Option<Rc<MountedData>>>,
    /// The scrolled conversation of the assistant panel.
    pub assistant_list: Signal<Option<Rc<MountedData>>>,
    /// The items of the open "⋯" menu of the sidebar foot by position, for the arrows
    /// to move between them. An item mounted again replaces its entry.
    pub more_items: CopyValue<HashMap<usize, Rc<MountedData>>>,
    /// The position of the item of the "⋯" menu that has the focus.
    pub more_index: CopyValue<usize>,
    /// The text field of the editor of the YAML tab.
    pub editor: Signal<Option<Rc<MountedData>>>,
    /// The field of the terminal of the panel of the shells.
    pub shell: Signal<Option<Rc<MountedData>>>,
    /// The tabs of that panel, for the arrows.
    pub shell_tabs: CopyValue<HashMap<kd_api::pod_shell::ShellId, Rc<MountedData>>>,
    /// How many times the focus was asked for: the last one asked has it, whichever answer of
    /// the page comes last ([`focus`], [`take_focus`]).
    focus_turn: CopyValue<u64>,
}

/// Remembers a mounted line of the chain shown that the keyboard can focus.
pub fn remember_chain_item(handles: Handles, focus: ChainFocus, element: Rc<MountedData>) {
    let mut items = handles.chain_items;
    items.write().insert(focus, element);
}

impl Handles {
    fn new() -> Handles {
        Handles {
            app: Signal::new(None),
            index_wanted: CopyValue::new(false),
            sidebar: Signal::new(None),
            table: Signal::new(None),
            filter: Signal::new(None),
            picker_search: Signal::new(None),
            picker_scroll: Signal::new(None),
            picker_rows: CopyValue::new(HashMap::new()),
            picker_files: CopyValue::new(HashMap::new()),
            chain: Signal::new(None),
            chain_scroll: Signal::new(None),
            chain_items: CopyValue::new(HashMap::new()),
            detail: Signal::new(None),
            log_scroll: Signal::new(None),
            log_left: CopyValue::new(0.0),
            log_search: Signal::new(None),
            files_scroll: Signal::new(None),
            files_path: Signal::new(None),
            argo_scroll: Signal::new(None),
            argo_filter: Signal::new(None),
            issue_rows: CopyValue::new(HashMap::new()),
            issues_scroll: CopyValue::new(0.0),
            changes_scroll: CopyValue::new(0.0),
            access_scroll: CopyValue::new((String::new(), 0.0)),
            talk_scroll: CopyValue::new((String::new(), 0.0)),
            sizing_scroll: CopyValue::new(0.0),
            sizing_open: CopyValue::new(None),
            upgrade_scroll: CopyValue::new((crate::upgrade::UpgradeTab::All, 0.0)),
            scans_scroll: CopyValue::new(0.0),
            compliance_scroll: CopyValue::new((crate::compliance::ComplianceTab::Rules, 0.0)),
            compare_scroll: CopyValue::new((String::new(), 0.0)),
            filter_row: Signal::new(None),
            compare_sides: Signal::new(None),
            compare_field: Signal::new(None),
            cluster_find: Signal::new(None),
            deck: Signal::new(None),
            deck_stops: CopyValue::new(HashMap::new()),
            tally: CopyValue::new(None),
            language_button: Signal::new(None),
            more_button: Signal::new(None),
            palette_input: Signal::new(None),
            palette_list: Signal::new(None),
            palette_rows: CopyValue::new(HashMap::new()),
            namespace_list: Signal::new(None),
            namespace_rows: CopyValue::new(HashMap::new()),
            sheet: Signal::new(None),
            forward_buttons: CopyValue::new(HashMap::new()),
            popup_buttons: CopyValue::new(HashMap::new()),
            columns: CopyValue::new(crate::table::ColumnMemory::default()),
            composer: Signal::new(None),
            incident_text: Signal::new(None),
            assistant_list: Signal::new(None),
            more_items: CopyValue::new(HashMap::new()),
            more_index: CopyValue::new(0),
            editor: Signal::new(None),
            shell: Signal::new(None),
            shell_tabs: CopyValue::new(HashMap::new()),
            focus_turn: CopyValue::new(0),
        }
    }

    /// Asks for the focus: says, later, whether nobody asked for it since.
    fn focus_turn(self) -> impl Fn() -> bool {
        let mut turn = self.focus_turn;
        turn += 1;
        let mine = *turn.peek();
        move || *turn.peek() == mine
    }

    fn get(&self, target: FocusTarget) -> Option<Rc<MountedData>> {
        let signal = match target {
            FocusTarget::Sidebar => self.sidebar,
            FocusTarget::Table => self.table,
            FocusTarget::Filter => self.filter,
            FocusTarget::PickerSearch => self.picker_search,
            FocusTarget::Chain => self.chain,
            FocusTarget::Detail => self.detail,
            FocusTarget::LogSearch => self.log_search,
            FocusTarget::FilesPath => self.files_path,
            FocusTarget::ArgoFilter => self.argo_filter,
            FocusTarget::LanguageButton => self.language_button,
            FocusTarget::MoreButton => self.more_button,
            FocusTarget::PaletteInput => self.palette_input,
            FocusTarget::Sheet => self.sheet,
            FocusTarget::Composer => self.composer,
            FocusTarget::IncidentText => self.incident_text,
            FocusTarget::Editor => self.editor,
            FocusTarget::Shell => self.shell,
        };
        signal.peek().clone()
    }
}

/// Everything a render function reads, and the handles its event handlers need.
#[derive(Clone)]
pub struct View {
    /// The launch context (source, catalog); its catalog speaks the language of this
    /// render ([`UiState::language`]).
    pub app: AppContext,
    /// The data of this render.
    pub frame: Frame,
    /// A copy of the UI state for this render.
    pub ui: UiState,
    /// What the events said (chain, ESO summary, notices).
    pub data: HostData,
    /// What the events said, to reset it from a handler (context switch).
    pub host_data: Signal<HostData>,
    /// The UI state, to change it from a handler.
    pub state: Signal<UiState>,
    /// The mounted elements.
    pub handles: Handles,
    /// Rows whose status changed recently (status wash).
    pub wash: Rc<RefCell<WashTracker>>,
}

impl View {
    /// The catalog, in the language of this render.
    pub fn catalog(&self) -> &Catalog {
        &self.app.catalog
    }

    /// The keycap of a press ([`Stroke::cap`]).
    pub fn cap(&self, stroke: Stroke) -> String {
        stroke.cap(self.ui.keyboard, self.catalog())
    }

    /// The keycaps of a press, one for each key ([`Stroke::caps`]).
    pub fn caps(&self, stroke: Stroke) -> Vec<String> {
        stroke.caps(self.ui.keyboard, self.catalog())
    }

    /// Changes the UI state with `change`, then runs the effects it returns. Whether
    /// the object of the detail fails is noted first, as this render shows it (its Why
    /// tab, [`detail::note_failing`]). A change that would leave a changed draft of the
    /// editor waits for "Abandonner les modifications ?" ([`crate::edit::hold_leave`]).
    pub fn update(&self, change: impl FnOnce(&mut UiState) -> Vec<Effect>) {
        let mut state = self.state;
        let mut next = state.peek().clone();
        detail::note_failing(self, &mut next);
        let mut effects = change(&mut next);
        crate::edit::hold_leave(&state.peek(), &mut next, &mut effects);
        refocus_after_overlay(&state.peek(), &next, &mut effects);
        if next != *state.peek() {
            state.set(next);
        }
        run_effects(effects, self);
        after_drawer(
            &self.app.source,
            &mut self.state.clone(),
            &self.frame,
            self.handles,
        );
        send_pending_logs(
            &self.app.source,
            &mut self.state.clone(),
            &self.host_data,
            &self.frame,
        );
        sync_files(
            &self.app.source,
            self.app.downloads.as_deref(),
            &mut self.state.clone(),
            &self.host_data,
        );
        sync_releases(
            &self.app.source,
            &mut self.state.clone(),
            &mut self.host_data.clone(),
        );
        if let Some(target) = protected::after_change(
            &self.app.source,
            &mut self.state.clone(),
            &mut self.host_data.clone(),
            &self.frame,
        ) {
            focus(self.handles, target);
        }
        subscribe_overview(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_issues(&self.app.source, &mut self.host_data.clone(), &self.frame);
        incident::follow(
            &self.app.source,
            &mut self.state.clone(),
            &mut self.host_data.clone(),
            &self.frame,
        );
        show_usage_history(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_changes(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_access(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_talk(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_sizing(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_scans(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_compliance(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_upgrade(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_compare(
            &self.app.source,
            &mut self.state.clone(),
            &mut self.host_data.clone(),
            &self.frame,
        );
        clusters::after_change(self.state);
        let moved = narrow_issues(
            &mut self.state.clone(),
            &mut self.host_data.clone(),
            self.catalog(),
        );
        let mut shown = resolve_show_pending(&mut self.state.clone(), &self.frame);
        shown.extend(settle_rule(&mut self.state.clone(), self.host_data));
        shown.extend(moved.map(Effect::RevealIssue));
        run_effects(shown, self);
    }
}

/// The overlays that hold the focus while they are open: the palette, the sheet, the
/// menus of the sidebar foot, the popovers of the namespace token and of the columns,
/// the menus of the issue pane, of the drawer and of a row, the diagnostic preview, the
/// incident report,
/// the context picker, the dialogs of live mode and of the protected actions (the
/// container chooser, the scale dialog), the unfolded row of a port-forward, the issue
/// pane and the drawer themselves, the assistant panel and its settings dialog, the table of
/// a chart of the Overview, the pinned moment of its slab (its button in the main bar).
fn overlays(ui: &UiState) -> [bool; 26] {
    [
        ui.palette.open,
        ui.shortcuts_open,
        ui.language_menu.open,
        ui.namespace_menu.is_some(),
        ui.access.menu.is_some(),
        ui.talk.menu.is_some(),
        ui.compare.menu.is_some(),
        ui.columns.menu.is_some(),
        ui.more_menu,
        ui.diagnostic.is_some(),
        ui.incident.is_some(),
        ui.picker.open,
        ui.live.confirm_switch.is_some(),
        ui.protected.chooser.is_some(),
        ui.protected.scale.is_some(),
        ui.port_forward.open.is_some(),
        ui.pane_visible(),
        ui.pane.menu,
        ui.detail.is_some(),
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.menu || detail.why_menu || detail.mode_menu),
        ui.row_menu.is_some(),
        ui.assistant.open,
        ui.assistant.settings.is_some(),
        ui.prometheus_setting.is_some(),
        ui.marks.table.is_some(),
        ui.marks.pin.moment.is_some(),
    ]
}

/// An overlay that a change closed without saying where the focus goes gives it back to
/// the region of the state ([`focus`] falls back on `.app` when that element is gone):
/// the focus never stays on an element that left the page.
pub fn refocus_after_overlay(before: &UiState, after: &UiState, effects: &mut Vec<Effect>) {
    let closed = overlays(before)
        .iter()
        .zip(overlays(after))
        .any(|(was, is)| *was && !is);
    // The settings dialog of the assistant gives the focus to its first empty field, the
    // setting of Prometheus to its field.
    let moves = after.prometheus_setting.is_some()
        || effects
            .iter()
            .any(|effect| matches!(effect, Effect::Focus(_) | Effect::OpenAssistantSettings));
    if closed && !moves {
        // Under an overlay, the open context picker holds the focus in its field.
        let target = if after.picker.open {
            FocusTarget::PickerSearch
        } else {
            FocusTarget::of_region(after.focus)
        };
        effects.push(Effect::Focus(target));
    }
}

/// After a change: the drawer that followed the selection of a generic list asks the
/// cluster for its object once the selection rests ([`crate::drawer::take_due`]), and
/// the host keeps the index of the palette up to date while the palette or the drawer
/// is open (the names the drawer links, the states of its related objects), and the
/// snapshot of the Nodes while the Overview is in sight. A new one forgets the seats of the
/// last one.
pub fn after_drawer(source: &Source, state: &mut Signal<UiState>, frame: &Frame, handles: Handles) {
    let mut next = state.peek().clone();
    let due = crate::drawer::take_due(&mut next);
    // The issue pane links nothing: it never keeps the index.
    let wanted = next.palette.open || next.detail.is_some();
    next.marks.follow(frame.fleet.epoch);
    // Said each time: a context switch starts a host that nobody told yet.
    source.want_fleet(crate::overview::in_sight(&next, frame));
    if next != *state.peek() {
        state.set(next);
    }
    if let Some((table, command)) = due {
        // A stopped host shows in the sidebar foot.
        let _ = source.send(frame.generation_for(table), command);
    }
    let mut index_wanted = handles.index_wanted;
    if *index_wanted.peek() != wanted {
        index_wanted.set(wanted);
        source.want_palette(wanted);
    }
}

/// Selects the row that waits for its list once the list shown holds it
/// ([`crate::palette::resolve_in_frame`]); returns its effects.
pub fn resolve_show_pending(state: &mut Signal<UiState>, frame: &Frame) -> Vec<Effect> {
    if state.peek().show_pending.is_none() {
        return Vec::new();
    }
    let mut next = state.peek().clone();
    let effects = crate::palette::resolve_in_frame(&mut next, frame);
    if next != *state.peek() {
        state.set(next);
    }
    effects
}

/// Opens the rule that "Why?" named, once the page "Compliance" was read
/// ([`crate::compliance::settle`]); returns its effects.
fn settle_rule(state: &mut Signal<UiState>, data: Signal<HostData>) -> Vec<Effect> {
    if state.peek().compliance.finding.is_none() {
        return Vec::new();
    }
    let mut next = state.peek().clone();
    let effects = crate::compliance::settle(&mut next, data.peek().compliance.as_deref());
    if next != *state.peek() {
        state.set(next);
    }
    effects
}

/// The context the picker highlights when ⌘O, the context switcher or "Changer de
/// contexte…" opens it: the open one, else the kubeconfig's `current-context`
/// ([`crate::picker::default_highlight`]).
pub fn current_context_name(view: &View) -> Option<String> {
    crate::picker::default_highlight(&view.frame.contexts)
}

/// Whether the screen of `ui` draws the namespace token, with the kinds of `frame`
/// ([`crate::lists::shows_namespace_token`]).
pub fn shows_namespace_token(ui: &UiState, frame: &Frame) -> bool {
    let namespaced = match ui.screen {
        Screen::Kind(id) => frame.kinds.get(id).map(|kind| kind.namespaced),
        _ => crate::lists::token_of_page(ui),
    };
    crate::lists::shows_namespace_token(ui.screen, ui.list_covered(), namespaced)
}

/// Subscribes to the dashboard data once per context generation and range
/// ([`crate::overview::subscription_due`]): at start, after an engine rebuild or a
/// context switch, and when the range changes. The subscription lasts the session.
pub fn subscribe_overview(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    // Before the first pick nothing is sent: no host runs.
    if frame.no_context() {
        return;
    }
    let range = state.peek().overview.range;
    let context_gen = frame.context_gen();
    let sent = data.peek().overview_sent;
    let Some(command) = crate::overview::subscription_due(sent, context_gen, range) else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| data.overview_sent = Some((context_gen, range)));
    }
}

/// Tells the host which past the charts of the CPU and memory show, and when they are gone
/// ([`crate::usage_history::due`]), and the same for the claims whose volumes show
/// ([`crate::volume_usage::due`]). Without a Prometheus picked it is told nothing.
pub fn show_usage_history(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    watch_volumes(source, state, data, frame);
    show_volumes(source, state, data, frame);
    let wanted = {
        let ui = state.peek();
        crate::incident::usage_wanted(&ui).or_else(|| crate::usage_history::shown(&ui))
    };
    let context_gen = frame.context_gen();
    let sent = data.peek().usage_history_sent.clone();
    let Some(command) = crate::usage_history::due(sent.as_ref(), context_gen, wanted.as_ref())
    else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        let sent = wanted.map(|wanted| (context_gen, wanted));
        data.with_mut(|data| data.usage_history_sent = sent);
    }
}

/// Tells the host which Prometheus to ask for the volumes nearly full, once per context and when
/// it changes.
fn watch_volumes(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    let picked = state.peek().prometheus.clone();
    let context_gen = frame.context_gen();
    let sent = data.peek().volumes_watched.clone();
    let Some(command) = crate::volume_usage::watch_due(sent.as_ref(), context_gen, picked.as_ref())
    else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| data.volumes_watched = Some((context_gen, picked)));
    }
}

/// Tells the host which claims show, and when they are gone.
fn show_volumes(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    let wanted = crate::volume_usage::wanted(&state.peek());
    let context_gen = frame.context_gen();
    let sent = data.peek().volumes_sent.clone();
    let Some(command) = crate::volume_usage::due(sent.as_ref(), context_gen, wanted.as_ref())
    else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        let sent = wanted.map(|wanted| (context_gen, wanted));
        data.with_mut(|data| data.volumes_sent = sent);
    }
}

/// Subscribes to the issue list once per context generation, for the session
/// ([`crate::issues::subscription`]): the sidebar shows the count of open issues on
/// every screen.
pub fn subscribe_issues(source: &Source, data: &mut Signal<HostData>, frame: &Frame) {
    // Before the first pick nothing is sent: no host runs.
    if frame.no_context() {
        return;
    }
    let sent = data.peek().issues_sent;
    let Some((command, next)) = crate::issues::subscription(sent, frame.context_gen()) else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| data.issues_sent = next);
    }
}

/// Asks the host for the page of what changed while it is open, again when its period, its
/// namespaces or the failure it is around change, and stops it when it is left
/// ([`crate::changes::subscription`]).
pub fn subscribe_changes(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let wanted = {
        let ui = state.peek();
        crate::incident::changes_wanted(&ui).or_else(|| crate::changes::query(&ui))
    };
    let sent = crate::changes::subscription(
        data.peek().changes_sent.as_ref(),
        frame.context_gen(),
        wanted,
    );
    let Some((command, next)) = sent else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| data.changes_sent = next);
    }
}

/// Asks the host for the answer of the page of the access rights while it is open, again
/// when its question changes, and says when it is left ([`crate::access::subscription`]).
pub fn subscribe_access(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let sent = {
        let data = data.peek();
        let you = data.access.as_ref().and_then(|report| report.you.as_ref());
        let wanted = crate::access::query(&state.peek(), &frame.kinds, you);
        crate::access::subscription(data.access_sent.as_ref(), frame.context_gen(), wanted)
    };
    let Some((command, next)) = sent else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| data.access_sent = next);
    }
}

/// Asks the host for the answer of the page "Who can talk to whom" while it is open, again when
/// its question changes, and says when it is left ([`crate::talk::subscription`]).
pub fn subscribe_talk(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let wanted = crate::talk::query(&state.peek());
    let sent =
        crate::talk::subscription(data.peek().talk_sent.as_ref(), frame.context_gen(), wanted);
    let Some((command, next)) = sent else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| data.talk_sent = next);
    }
}

/// Asks the host for what the page "Right-sizing" shows while it is open, and says when it is
/// left ([`crate::sizing::subscription`]).
pub fn subscribe_sizing(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let wanted = crate::sizing::wanted(&state.peek());
    let context_gen = frame.context_gen();
    let commands = crate::sizing::subscription(
        data.peek().sizing_sent.as_ref(),
        context_gen,
        wanted.as_ref(),
    );
    if commands.is_empty() {
        return;
    }
    // A stopped host shows in the sidebar foot; the next wake tries again.
    let sent = commands.into_iter().all(|command| {
        source
            .send(frame.generation_for(TableId::Pods), command)
            .is_ok()
    });
    if sent {
        data.with_mut(|data| data.sizing_sent = wanted.map(|wanted| (context_gen, wanted)));
    }
}

/// Asks the host for what the page "Scan results" and the tab "Scans" of a detail show while
/// they are open, and says when they are left ([`crate::scans::subscription`],
/// [`crate::scans::tab::subscription`]).
pub fn subscribe_scans(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let context_gen = frame.context_gen();
    // A stopped host shows in the sidebar foot; the next wake tries again.
    let send = |command| {
        source
            .send(frame.generation_for(TableId::Pods), command)
            .is_ok()
    };
    let wanted = crate::scans::wanted(&state.peek());
    let commands = crate::scans::subscription(
        data.peek().scans_sent.as_ref(),
        context_gen,
        wanted.as_ref(),
    );
    if !commands.is_empty() && commands.into_iter().all(send) {
        data.with_mut(|data| data.scans_sent = wanted.map(|wanted| (context_gen, wanted)));
    }
    let next = crate::scans::tab::subscription(
        data.peek().workload_scans_sent.as_ref(),
        context_gen,
        crate::scans::tab::wanted(&state.peek()),
    );
    if let Some((command, sent)) = next
        && send(command)
    {
        data.with_mut(|data| data.workload_scans_sent = sent);
    }
}

/// Asks the host for the rules while the page "Compliance" or the detail of a rule is open, and
/// says when they are left ([`crate::compliance::subscription`]).
pub fn subscribe_compliance(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let context_gen = frame.context_gen();
    let wanted = crate::compliance::wanted(&state.peek(), &frame.kinds);
    let command = crate::compliance::subscription(
        data.peek().compliance_sent.as_ref(),
        context_gen,
        wanted.as_ref(),
    );
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if let Some(command) = command
        && source
            .send(frame.generation_for(TableId::Pods), command)
            .is_ok()
    {
        data.with_mut(|data| {
            data.compliance_sent = wanted.map(|wanted| (context_gen, wanted));
        });
    }
}

/// Asks the host for the answer of the page "Before an upgrade" while it is open, again when
/// its target changes, and says when it is left ([`crate::upgrade::subscription`]).
pub fn subscribe_upgrade(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if frame.no_context() {
        return;
    }
    let wanted = crate::upgrade::query(&state.peek());
    let sent = crate::upgrade::subscription(
        data.peek().upgrade_sent.as_ref(),
        frame.context_gen(),
        wanted,
    );
    let Some((command, next)) = sent else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| data.upgrade_sent = next);
    }
}

/// Asks the host for the two sides of the page "Compare" while it is open, again when one
/// changes, and says when it is left ([`crate::compare::subscription`]). The exec plugin of the
/// other cluster that waits for an answer is taken from its report here too.
pub fn subscribe_compare(
    source: &Source,
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    let mut ui = state.peek().clone();
    crate::compare::follow(&mut ui, data.peek().compare.as_deref());
    if ui.compare != state.peek().compare {
        state.set(ui);
    }
    if frame.no_context() {
        return;
    }
    let wanted = crate::compare::query(&state.peek(), frame.open_context());
    let sent = crate::compare::subscription(
        data.peek().compare_sent.as_ref(),
        frame.context_gen(),
        wanted,
    );
    let Some((command, next)) = sent else {
        return;
    };
    // A stopped host shows in the sidebar foot; the next wake tries again.
    if source
        .send(frame.generation_for(TableId::Pods), command)
        .is_ok()
    {
        data.with_mut(|data| {
            // What was being read is given up with the page: coming back asks again.
            if next.is_none() {
                data.compare.take_if(|report| report.reading);
            }
            data.compare_sent = next;
        });
    }
}

/// Narrows the issue list to the namespaces picked for every list and to the search of
/// the Issues screen (its titles in the language of the UI, from `catalog`), when they
/// changed ([`HostData::narrow_issues`]), then keeps the highlight of the Issues screen
/// on an issue of what is shown ([`reconcile_issues`]). Returns the DOM key of the row
/// it moved to.
pub(crate) fn narrow_issues(
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    catalog: &Catalog,
) -> Option<String> {
    let narrowing = {
        let ui = state.peek();
        IssueNarrowing {
            namespace: ui.namespace.clone(),
            search: ui.issues.search.clone(),
            catalog: catalog.clone().with_locale(ui.language),
        }
    };
    if data.peek().issues_narrowing == narrowing {
        return None;
    }
    data.with_mut(|data| data.narrow_issues(&narrowing));
    reconcile_issues(state, data)
}

/// Keeps the highlight of the Issues screen on an issue of its tab when a new list
/// arrives ([`crate::issues::reconcile`]); returns the DOM key of the row it moved to, while
/// the list is on screen: elsewhere the rows are not in the page.
pub(crate) fn reconcile_issues(
    state: &mut Signal<UiState>,
    data: &Signal<HostData>,
) -> Option<String> {
    let data = data.peek();
    let mut next = state.peek().clone();
    let moved = crate::issues::reconcile(&mut next, data.shown_issues());
    let moved = crate::clusters::show_awaited(&mut next, data.shown_issues()).or(moved);
    let listed = next.screen == Screen::Issues && next.detail.is_none();
    if next != *state.peek() {
        state.set(next);
    }
    moved.filter(|_| listed)
}

/// Sends the `StartLogs` the UI waits to send, once the detail of its Pod is there
/// ([`crate::logs::start_pending_logs`]), and empties the log buffer for the new
/// session.
pub fn send_pending_logs(
    source: &Source,
    state: &mut Signal<UiState>,
    data: &Signal<HostData>,
    frame: &Frame,
) {
    let detail = data.peek().detail.clone();
    let mut next = state.peek().clone();
    // The buffer follows the level filter and the search of the tab (a walk of its lines
    // only when one of them changed).
    logs_tab::sync_view(&next, &data.peek().logs);
    let command = crate::logs::start_pending_logs(&mut next, detail.as_deref());
    let table = next.active_table();
    if next != *state.peek() {
        state.set(next);
    }
    if let Some(command) = command {
        data.peek().logs.write().expect_new_session();
        // A stopped host shows in the sidebar foot.
        let _ = source.send(frame.generation_for(table), command);
    }
}

/// Makes the host hold the folder the Files tab shows ([`crate::pod_files::sync`]).
fn sync_files(
    source: &Source,
    downloads: Option<&std::path::Path>,
    state: &mut Signal<UiState>,
    data: &Signal<HostData>,
) {
    let detail = data.peek().detail.clone();
    crate::pod_files::sync(source, state, detail.as_deref(), downloads);
}

/// Keeps the page of a release and the host together, and tells the changes that ended
/// ([`crate::release_changes`]).
fn sync_releases(source: &Source, state: &mut Signal<UiState>, data: &mut Signal<HostData>) {
    let host = source.releases();
    let mut next = state.peek().clone();
    crate::release_changes::follow(&host, &mut next, data.peek().detail.as_deref());
    let toast = crate::release_changes::tell(&host, &mut next);
    if next != *state.peek() {
        state.set(next);
    }
    if let Some(toast) = toast {
        data.with_mut(|data| data.protected.toast(toast));
    }
}

/// Runs effects: sends commands with the generation of the view this render shows (offline,
/// what would read a page again says why instead), moves the DOM focus, scrolls a row into
/// view.
pub fn run_effects(effects: Vec<Effect>, view: &View) {
    for effect in effects {
        match effect {
            Effect::Send { table, command } => {
                // Before the first pick nothing is sent (no host runs); a stopped host
                // shows in the sidebar foot. A question or a test of the assistant that
                // no host can answer (the offline window, a stopped engine) ends at once.
                let away = command
                    .reads_again()
                    .then(|| crate::protected::offline(&view.frame))
                    .flatten();
                if let Some((code, params)) = away.filter(|_| !view.frame.no_context()) {
                    protected::show_reason(view, code, params);
                } else if !view.frame.no_context() {
                    let unanswered = crate::assistant::unanswered(&command);
                    let asked = crate::secret_values::asked(&command).cloned();
                    let sent = view
                        .app
                        .source
                        .send(view.frame.generation_for(table), command);
                    if sent.is_ok() {
                        secret_values::note_sent(view.host_data, asked);
                    }
                    let stopped = view.frame.status.phase == kd_shell::HostPhase::Stopped;
                    if let Some(event) = unanswered
                        && (sent.is_err() || stopped)
                    {
                        let mut data = view.host_data;
                        data.with_mut(|data| data.assistant.apply(event));
                    }
                }
            }
            Effect::Focus(target) => focus(view.handles, target),
            Effect::RevealRow { table, index } => {
                reveal_row(&view.frame, view.state, view.handles, table, index)
            }
            Effect::RevealChainItem(focus) => reveal_chain_item(view.handles, focus),
            Effect::ScrollLogs(top) => {
                // A wrapped view that follows the end goes to its real end.
                let wrapped_end = view
                    .state
                    .peek()
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail.logs.wrap && detail.logs.following());
                if wrapped_end || top == crate::logs::FOLLOW_END_SCROLL {
                    scroll_logs_down_to(view.handles, crate::logs::FOLLOW_END_SCROLL)
                } else {
                    scroll_logs_to(view.handles, top)
                }
            }
            Effect::ScrollFiles(top) => scroll_to(view.handles.files_scroll, top),
            Effect::ScrollArgo(top) => scroll_to(view.handles.argo_scroll, top),
            Effect::CopyYaml => detail::copy_yaml(view),
            Effect::ReloadYaml(key) => {
                let mut data = view.host_data;
                data.with_mut(|data| {
                    if data
                        .yaml
                        .as_deref()
                        .is_some_and(|answer| answer.key() == &key)
                    {
                        data.yaml = None;
                    }
                });
                let table = view.state.peek().active_table();
                run_effects(
                    vec![Effect::Send {
                        table,
                        command: kd_api::Command::RequestYaml { key },
                    }],
                    view,
                );
            }
            Effect::ReadFolder | Effect::CopyFile => {
                let gone = view.state.peek().detail.as_ref().and_then(|detail| {
                    crate::protected::gone_block(&view.frame, &view.data.protected, &detail.key)
                });
                let away = gone.or_else(|| crate::protected::offline(&view.frame));
                if let Some((code, params)) = away {
                    protected::show_reason(view, code, params);
                } else {
                    let mut state = view.state;
                    state.with_mut(match effect {
                        Effect::CopyFile => crate::pod_files::get_current,
                        _ => crate::pod_files::read_again,
                    });
                }
            }
            Effect::CopyChain(format) => why::copy_chain(view, format),
            Effect::ProtectedReason { code, params } => protected::show_reason(view, code, params),
            Effect::SaveLanguage(language) => {
                crate::notify::speak(language);
                if let Some(writer) = &view.app.preferences {
                    // Written on a thread of its own; a failure is logged there.
                    // Only the language changes: the other preferences stay.
                    let _ = writer.set_language(language);
                }
            }
            Effect::SaveLight(light) => {
                if let Some(writer) = &view.app.preferences {
                    // As the language: on a thread of its own, the other preferences stay.
                    let _ = writer.set_light(light.map(crate::light::to_pref));
                }
            }
            Effect::SaveSidebar(sidebar) => {
                if let Some(writer) = &view.app.preferences {
                    let _ = writer.set_sidebar(sidebar);
                }
            }
            Effect::SaveCompareHidden(hidden) => {
                if let Some(writer) = &view.app.preferences {
                    // On a thread of its own, the other preferences stay.
                    let _ = writer.set_compare_hidden(&hidden);
                }
            }
            Effect::SaveNotifications(on) => {
                crate::notify::save(view.app.preferences.as_ref(), on);
            }
            Effect::TurnNewVersion(on) => crate::new_version::turn(on),
            Effect::DismissVersion(version) => crate::new_version::save_dismissed(version),
            Effect::SaveNamespaces(namespaces) => {
                save_namespaces(view.app.preferences.as_ref(), &view.frame, &namespaces);
            }
            Effect::SavePrometheus(target) => {
                // The curves of another Prometheus are not those of this one.
                let mut data = view.host_data;
                let asked = data.peek().usage_history_sent.clone();
                if asked.map(|(_, asked)| asked.prometheus) != target {
                    data.with_mut(|data| {
                        data.usage_history = None;
                        data.volumes = None;
                    });
                }
                if let (Some(writer), Some(context)) =
                    (&view.app.preferences, view.frame.context_name())
                {
                    // On a thread of its own, the other preferences stay.
                    let _ = writer.set_prometheus(context, target.as_ref());
                }
            }
            Effect::SaveDebugImage(image) => {
                save_debug_image(view.app.preferences.as_ref(), &image);
            }
            Effect::RevealNamespaceRow(index) => reveal_namespace_row(view, index),
            Effect::PaletteIndex(wanted) => {
                // The drawer keeps the index wanted too (the names it links, the states
                // of its related objects).
                let wanted = wanted || view.state.peek().detail.is_some();
                let mut index_wanted = view.handles.index_wanted;
                index_wanted.set(wanted);
                view.app.source.want_palette(wanted);
            }
            Effect::OpenDiagnostic => diagnostic::open(view),
            Effect::OpenIncident(object) => incident::open(view, object.as_ref()),
            Effect::RevealPaletteRow(index) => reveal_palette_row(view, index),
            Effect::CopyDetailChain => detail::copy_known_chain(view),
            Effect::ShowLogMatch => logs_tab::show_current_match(view),
            Effect::RevealIssue(key) => {
                // The names of the two sides cover the rows of "Compare" too.
                let sides = view.handles.compare_sides.peek().clone();
                let compares = view.state.peek().screen == Screen::Compare;
                reveal_under(view.handles, &key, sides.filter(|_| compares));
            }
            Effect::CopySizing => sizing::copy(view),
            Effect::CopyUpgrade => upgrade::copy(view),
            Effect::CopyCompare => compare::copy(view),
            Effect::CopyScans => scans::copy(view),
            Effect::CopyCompliance => compliance::copy(view),
            Effect::Clusters(ask) => clusters::run(view, ask),
            Effect::PickContext(name) => {
                // Another way than the page "All my clusters": it lands where it always did.
                let mut state = view.state;
                if state.peek().clusters.landing.is_some() {
                    state.write().clusters.landing = None;
                }
                pick_context(view, &name);
            }
            Effect::OpenKubeconfigFile => picker::open_file_dialog(view),
            Effect::RevealPickerRow(name) => reveal_picker_row(view.handles, &name),
            Effect::ForgetKubeconfigFile(path) => picker::forget_file(view, &path),
            Effect::RevealPickerFile(path) => reveal_picker_file(view, &path),
            Effect::OpenAssistantSettings => assistant_settings::open(view),
            Effect::FollowAssistant => scroll_assistant_to_end(view.handles),
            Effect::CopyName(name) => row_menu::copy_name(view, &name),
            Effect::CopyNames(names) => group::copy_names(view, &names),
        }
    }
}

/// Scrolls the conversation of the assistant panel to its end, without animation (best
/// effort: the element may be gone).
pub fn scroll_assistant_to_end(handles: Handles) {
    if let Some(scroller) = handles.assistant_list.peek().clone() {
        spawn(async move {
            let _ = scroller
                .scroll(
                    PixelsVector2D::new(0.0, crate::assistant::SCROLL_TO_END),
                    ScrollBehavior::Instant,
                )
                .await;
        });
    }
}

/// Scrolls the main panel of the context picker so that the row of `name` is visible,
/// at the nearest edge, without animation (best effort).
fn reveal_picker_row(handles: Handles, name: &str) {
    let item = handles.picker_rows.read().get(name).cloned();
    let scroller = handles.picker_scroll.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return;
    };
    spawn(async move {
        let _ = scroll_into_view(&item, &scroller).await;
    });
}

/// Scrolls the main panel of the context picker so that the line of the file `path` of
/// its files box is visible, at the nearest edge, without animation (best effort). The
/// line is found by its position in the files box the key was read with.
fn reveal_picker_file(view: &View, path: &std::path::Path) {
    let files = crate::picker::file_keys(
        &view.frame.kubeconfig,
        &view.frame.contexts,
        view.frame.kubeconfig_unread(),
    );
    let Some(position) = files.iter().position(|file| file.path == path) else {
        return;
    };
    let handles = view.handles;
    let item = handles.picker_files.read().get(&position).cloned();
    let scroller = handles.picker_scroll.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return;
    };
    spawn(async move {
        let _ = scroll_into_view(&item, &scroller).await;
    });
}

/// Scrolls the main panel of the context picker so that `item` (a row or a line of
/// the files box just mounted with the highlight) is visible, at the nearest edge,
/// without animation (best effort). The panel is looked up once the mount events of
/// the render are delivered, so that its handle is set.
pub(crate) fn reveal_in_picker(handles: Handles, item: Rc<MountedData>) {
    spawn(async move {
        let Some(scroller) = handles.picker_scroll.peek().clone() else {
            return;
        };
        let _ = scroll_into_view(&item, &scroller).await;
    });
}

/// Scrolls the list of the sidebar so that `stop`, where the cursor just got, is visible, at
/// the nearest edge, without animation (best effort). Unless the keyboard is `walking` in the
/// list, a stop that shows already, even in part, stays where it is: it was clicked, and what
/// is under the pointer does not move ([`crate::frame::nav_scroll_top`]).
pub(crate) fn reveal_in_sidebar(handles: Handles, stop: Rc<MountedData>, walking: bool) {
    spawn(async move {
        let Some(list) = handles.sidebar.peek().clone() else {
            return;
        };
        let _ = scroll_sidebar(&stop, &list, walking).await;
    });
}

/// The queries and the move of [`reveal_in_sidebar`].
async fn scroll_sidebar(
    stop: &Rc<MountedData>,
    list: &Rc<MountedData>,
    walking: bool,
) -> Result<(), dioxus::html::MountedError> {
    let entry = stop.get_client_rect().await?;
    let area = list.get_client_rect().await?;
    let offset = list.get_scroll_offset().await?;
    if let Some(top) = crate::frame::nav_scroll_top(
        (entry.min_y(), entry.max_y()),
        (area.min_y(), area.max_y()),
        offset.y,
        walking,
    ) {
        list.scroll(PixelsVector2D::new(offset.x, top), ScrollBehavior::Instant)
            .await?;
    }
    Ok(())
}

/// Scrolls the page (Issues, what changed, the access rights, right-sizing, before an upgrade, "Compare") so
/// that its row (or group
/// header) `key` is visible, at the nearest edge below the filter row, without animation (best
/// effort).
fn reveal_issue(handles: Handles, key: &str) {
    reveal_under(handles, key, None);
}

/// [`reveal_issue`], with the row `second` that stays under the filter row.
fn reveal_under(handles: Handles, key: &str, second: Option<Rc<MountedData>>) {
    let Some(scroller) = handles.table.peek().clone() else {
        return;
    };
    let key = key.to_string();
    spawn(async move {
        // A row the same change adds, and the filter row of the page that opens on it, are
        // mounted once they are drawn: before the page answers.
        if scroller.get_scroll_offset().await.is_err() {
            return;
        }
        let bar = handles.filter_row.peek().clone();
        let bars: Vec<Rc<MountedData>> = bar.into_iter().chain(second).collect();
        let item = handles.issue_rows.read().get(&key).cloned();
        if let Some(item) = item {
            let _ = scroll_below(&item, &scroller, &bars).await;
        }
    });
}

/// Scrolls the list of the palette so that its row `index` is visible, at the nearest
/// edge, without animation (best effort: the row may not be mounted yet).
fn reveal_palette_row(view: &View, index: usize) {
    let mut fresh = view.clone();
    fresh.ui = view.state.peek().clone();
    let model = palette::model(&fresh);
    let Some(row) = model.rows.get(index) else {
        return;
    };
    let key = palette::row_key(row);
    let item = view.handles.palette_rows.read().get(&key).cloned();
    let scroller = view.handles.palette_list.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return;
    };
    spawn(async move {
        let _ = scroll_into_view(&item, &scroller).await;
    });
}

/// Saves the namespaces picked for every list for the context of `frame`, in
/// `preferences.toml` only (written on a thread of its own; a failure is logged there,
/// nothing is written when they did not change). Nothing without preferences or before
/// a context is open.
fn save_namespaces(
    preferences: Option<&kd_shell::settings::PreferencesWriter>,
    frame: &Frame,
    namespaces: &kd_api::view::NamespaceFilter,
) {
    let (Some(writer), Some(context)) = (preferences, frame.context_name()) else {
        return;
    };
    let names = namespaces.iter().map(str::to_string).collect();
    let _ = writer.set_namespaces(context, &names);
}

/// Scrolls the popover of the namespace token so that its row `index` is visible, at
/// the nearest edge, without animation (best effort).
fn reveal_namespace_row(view: &View, index: usize) {
    let ui = view.state.peek().clone();
    if ui.access.menu.is_some() {
        access::reveal_choice(view, index);
        return;
    }
    if ui.talk.menu.is_some() {
        talk::reveal_choice(view, index);
        return;
    }
    if ui.compare.menu.is_some() {
        compare::reveal_choice(view, index);
        return;
    }
    let Some(menu) = ui.namespace_menu.as_ref() else {
        return;
    };
    let choices = crate::lists::namespace_choices(&view.frame, &ui.namespace);
    let rows = crate::lists::namespace_menu_rows(menu, &choices);
    let Some(row) = rows.get(index) else {
        return;
    };
    let key = row
        .clone()
        .unwrap_or_else(|| lists::ALL_ROW_KEY.to_string());
    let item = view.handles.namespace_rows.read().get(&key).cloned();
    let scroller = view.handles.namespace_list.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return;
    };
    spawn(async move {
        let _ = scroll_into_view(&item, &scroller).await;
    });
}

/// Brings the stop of the keyboard on the slab of the Overview into view, when the slab
/// scrolls (best effort).
fn reveal_stop(handles: Handles, stop: crate::overview::Stop) {
    let item = handles.deck_stops.read().get(&stop).cloned();
    let scroller = handles.deck.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return;
    };
    spawn(async move {
        let _ = scroll_into_view(&item, &scroller).await;
    });
}

/// Brings `item` into the scrolled `scroller` at the nearest edge, without animation
/// ([`nearest_scroll_top`]).
async fn scroll_into_view(
    item: &Rc<MountedData>,
    scroller: &Rc<MountedData>,
) -> Result<(), dioxus::html::MountedError> {
    scroll_below(item, scroller, &[]).await
}

/// [`scroll_into_view`], with the rows `bars` that stay over the top of the scroller, one under
/// the other ([`below_filter_row`]).
async fn scroll_below(
    item: &Rc<MountedData>,
    scroller: &Rc<MountedData>,
    bars: &[Rc<MountedData>],
) -> Result<(), dioxus::html::MountedError> {
    let line = item.get_client_rect().await?;
    let area = scroller.get_client_rect().await?;
    let mut covered = 0.0;
    for bar in bars {
        covered += bar.get_client_rect().await.map_or(0.0, |bar| bar.height());
    }
    let offset = scroller.get_scroll_offset().await?;
    if let Some(top) = nearest_scroll_top(
        (line.min_y(), line.max_y()),
        below_filter_row((area.min_y(), area.max_y()), covered),
        offset.y,
    ) {
        scroller
            .scroll(PixelsVector2D::new(offset.x, top), ScrollBehavior::Instant)
            .await?;
    }
    Ok(())
}

/// Gives the DOM focus to the element of `target`, or to `.app` when that element is
/// gone: a removed element answers its rectangle query with an error or an empty
/// rectangle (a detached element has no box). The handle is read again after the
/// check, so that an element mounted by the render that removed the old one gets the
/// focus. The keys of the window keep working either way: `.app` holds them. When the focus was
/// asked for again meanwhile, this one gives up.
pub fn focus(handles: Handles, target: FocusTarget) {
    let element = handles.get(target);
    let app = handles.app.peek().clone();
    let last = handles.focus_turn();
    spawn(async move {
        if let Some(element) = element
            && in_page(&element).await
        {
            if last() {
                // Dioxus 0.7.10 reports an error for every `set_focus`: best effort.
                let _ = element.set_focus(true).await;
            }
            return;
        }
        if let Some(element) = handles.get(target)
            && in_page(&element).await
        {
            if last() {
                let _ = element.set_focus(true).await;
            }
            return;
        }
        // The terminal of a shell that just opened: it takes the focus as it is drawn.
        if target == FocusTarget::Shell {
            return;
        }
        if let Some(app) = app.filter(|_| last()) {
            let _ = app.set_focus(true).await;
        }
    });
}

/// The tooltip of a button or of a field: its name, then the key that does the same.
fn with_key(label: &str, key: &str) -> String {
    format!("{label} ({key})")
}

/// The button that reads a page again (`r`), an icon of `size`: dimmed while it reads, and
/// offline with the reason. Never `disabled`, so that it keeps the focus.
fn read_again(
    view: &View,
    class: &'static str,
    size: u32,
    label: &str,
    reading: bool,
    click: impl Fn(&View) + 'static,
) -> Element {
    let offline = offline_reason(view);
    let dimmed = reading || offline.is_some();
    let title = offline.unwrap_or_else(|| with_key(label, "r"));
    let click_view = view.clone();
    rsx! {
        button {
            class,
            r#type: "button",
            title: "{title}",
            "aria-label": "{label}",
            "aria-disabled": if dimmed { "true" },
            onclick: move |_| {
                if !dimmed {
                    click(&click_view);
                }
            },
            {icons::sync(size)}
        }
    }
}

/// "Lu à 14:06" beside that button, or "Essayé à 14:06" when nothing could be read then.
fn read_at(view: &View, at: kd_api::UnixMillis, nothing_read: bool) -> String {
    let catalog = view.catalog();
    let key = match nothing_read {
        true => kd_catalog::clusters::keys::TRIED_AT,
        false => kd_catalog::rights::keys::READ_AT,
    };
    let time = catalog.date_time(at, view.frame.now);
    catalog.text_with(key, &[("time", &time)])
}

/// "Recharger" of an editor: what it reads takes the place of the draft. Offline the draft
/// stays.
fn reload_button(
    view: &View,
    reload: impl Fn(&mut UiState) -> Vec<Effect> + Copy + 'static,
) -> Element {
    ask_button(view, kd_catalog::keys::EDIT_RELOAD, reload)
}

/// A button that asks the cluster for something, with its words (`key`): offline it is dimmed
/// with the reason. Never `disabled`, so that it keeps the focus.
fn ask_button(
    view: &View,
    key: &str,
    ask: impl Fn(&mut UiState) -> Vec<Effect> + Copy + 'static,
) -> Element {
    let label = view.catalog().text(key);
    let offline = offline_reason(view);
    let dimmed = offline.is_some();
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn small",
            r#type: "button",
            title: offline,
            "aria-disabled": if dimmed { "true" },
            onclick: move |_| {
                if !dimmed {
                    click_view.update(ask);
                }
            },
            "{label}"
        }
    }
}

/// Whether another try may give what was read once and failed with `code`: the network, the
/// cluster or the credentials kept it back. A right that misses, an object that is gone or too
/// large has a sentence of its own, and the same answer the next time.
fn may_come(code: Code) -> bool {
    let of_the_way = matches!(
        code.family(),
        CodeFamily::Read | CodeFamily::Watch | CodeFamily::Auth
    );
    (of_the_way && code != Code::ReadForbidden) || code == Code::DetailOffline
}

/// The button of a form that asks the host for the next step of an action: `disabled` until the
/// form is complete (`ready`). While the host has not answered (`sent`), and offline with the
/// reason, it is dimmed and never `disabled`, so that it keeps the focus. `press` then does
/// nothing: Enter in a field calls it too.
fn next_step(view: &View, label: &str, ready: bool, sent: bool, press: fn(&View)) -> Element {
    let offline = offline_reason(view);
    let dimmed = sent || offline.is_some();
    let click_view = view.clone();
    rsx! {
        button {
            class: "btn primary",
            r#type: "button",
            title: offline,
            disabled: !ready,
            "aria-disabled": if dimmed { "true" },
            onclick: move |_| press(&click_view),
            "{label}"
        }
    }
}

/// Why nothing can be asked of the cluster ([`crate::protected::offline`]), as text.
fn offline_reason(view: &View) -> Option<String> {
    let (code, params) = crate::protected::offline(&view.frame)?;
    Some(protected::reason_text(view, code, &params))
}

/// Gives the DOM focus to a field that just came on screen, unless it is asked for again
/// meanwhile.
pub(super) fn take_focus(handles: Handles, element: Rc<MountedData>) {
    let last = handles.focus_turn();
    spawn(async move {
        if last() {
            let _ = element.set_focus(true).await;
        }
    });
}

/// Whether a mounted element is still in the page: it answers its rectangle query with
/// a box (a removed one answers an error or an empty rectangle).
async fn in_page(element: &Rc<MountedData>) -> bool {
    element
        .get_client_rect()
        .await
        .is_ok_and(|rect| rect.width() > 0.0 || rect.height() > 0.0)
}

/// Scrolls the rows so that `index` is visible, and clear of the bar of the checked rows.
fn reveal_row(
    frame: &Frame,
    mut state: Signal<UiState>,
    handles: Handles,
    table: TableId,
    index: usize,
) {
    let current = state.peek().table(table).clone();
    let list = row_menu::nav_table(frame, table);
    let checking = current.checks(list.checks()).any();
    let height = free_height(current.viewport_height, checking);
    let Some(top) = reveal_scroll_top(index, current.scroll_top, height) else {
        return;
    };
    state.with_mut(|ui| ui.table_mut(table).scroll_top = top);
    if let Some(scroller) = handles.table.peek().clone() {
        spawn(async move {
            let _ = scroller
                .scroll(PixelsVector2D::new(0.0, top), ScrollBehavior::Instant)
                .await;
        });
    }
}

/// Scrolls the log lines to `top` pixels, without animation.
pub fn scroll_logs_to(handles: Handles, top: f64) {
    scroll_to(handles.log_scroll, top);
}

/// Scrolls the log lines to `top` for lines that came in, or that changed: they stay where the
/// user scrolled them sideways.
fn scroll_logs_down_to(handles: Handles, top: f64) {
    let left = *handles.log_left.peek();
    scroll_at(handles.log_scroll, left, top);
}

/// Scrolls an area to `top` ([`scroll_at`]).
fn scroll_to(area: Signal<Option<Rc<MountedData>>>, top: f64) {
    scroll_at(area, 0.0, top);
}

/// Scrolls an area to `left` and `top`, once what changed with it is drawn: the page would
/// stop at the end of the rows it has.
fn scroll_at(area: Signal<Option<Rc<MountedData>>>, left: f64, top: f64) {
    if let Some(scroller) = area.peek().clone() {
        dioxus::core::queue_effect(move || {
            // An effect runs in no component.
            dioxus::core::spawn_forever(async move {
                // The element may be gone by now; the scroll is best effort.
                let _ = scroller
                    .scroll(PixelsVector2D::new(left, top), ScrollBehavior::Instant)
                    .await;
            });
        });
    }
}

/// Scrolls the chain shown so that `focus` is visible, to the nearest edge and without
/// animation (rule R3). The line may be gone by the time the queries run: the scroll
/// is best effort.
fn reveal_chain_item(handles: Handles, focus: ChainFocus) {
    spawn(async move {
        let _ = scroll_chain_item_into_view(handles, focus).await;
    });
}

/// Brings the mounted line of `focus` into the scrolled area of the chain shown, at
/// the nearest edge, with no animation. Dioxus 0.7.10 hands `scrollIntoView` options
/// it does not read (`vertical` instead of `block`), so the offset is computed here
/// from the two rectangles ([`nearest_scroll_top`]), the area ending above the fade at
/// the bottom of the scroller ([`why_clear_area`]). Returns the line and area
/// rectangles after the scroll, as (top, bottom) pairs.
pub async fn scroll_chain_item_into_view(
    handles: Handles,
    focus: ChainFocus,
) -> Result<((f64, f64), (f64, f64)), String> {
    let item = handles.chain_items.read().get(&focus).cloned();
    let scroller = handles.chain_scroll.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return Err(format!("{focus:?} is not mounted"));
    };
    let query = |error: dioxus::html::MountedError| format!("element query failed: {error}");
    let line = item.get_client_rect().await.map_err(query)?;
    let area = scroller.get_client_rect().await.map_err(query)?;
    let offset = scroller.get_scroll_offset().await.map_err(query)?;
    let line_span = (line.min_y(), line.max_y());
    // The bottom of the scroller fades: the line is brought above the fade.
    let area_span = why_clear_area((area.min_y(), area.max_y()));
    let Some(top) = nearest_scroll_top(line_span, area_span, offset.y) else {
        return Ok((line_span, area_span));
    };
    scroller
        .scroll(PixelsVector2D::new(offset.x, top), ScrollBehavior::Instant)
        .await
        .map_err(query)?;
    let moved = item.get_client_rect().await.map_err(query)?;
    Ok(((moved.min_y(), moved.max_y()), area_span))
}

/// The root component.
#[component]
pub fn App() -> Element {
    let mut app = use_context::<AppContext>();
    // The window opens in the language of the catalog it is launched with.
    let state = use_signal(|| {
        let mut ui = UiState {
            language: app.catalog.locale(),
            ..app.initial.clone()
        };
        ui.light.system = light::of_window().unwrap_or(ui.light.system);
        ui
    });
    let data = use_signal(|| app.source.initial_data());
    let revision = use_signal(|| 0_u64);
    let handles = use_hook(Handles::new);
    let wash = use_hook(|| Rc::new(RefCell::new(WashTracker::default())));
    // The end of the last click guard a wake was asked for (`protected`).
    let guard_wake = use_hook(|| CopyValue::new(None::<Instant>));
    // The object whose chain copy (from the palette) is scheduled.
    let copy_scheduled = use_hook(|| CopyValue::new(None::<kd_api::ObjectKey>));
    use_hook(|| start_wake_loop(app.clone(), state, data, revision, handles));
    use_hook(|| {
        let source = app.source.clone();
        protected::watch_window(move || quit::asks(&source));
    });
    quit::use_quit(&app.source, state);
    use_hook(notify::watch_focus);
    use_hook(|| new_version::follow(state));
    use_hook(|| clusters::follow(state));
    use_hook(|| light::follow_system(state));
    let (typed, mut on_typed) = typed::count();
    // The tests reach the UI state through this context, to change it between two
    // renders (`ui::foot::tests`). No release build has it.
    #[cfg(any(test, feature = "fixtures"))]
    use_context_provider(|| state);
    // And what the events said, to change it between two renders (`ui::detail::tests`).
    #[cfg(any(test, feature = "fixtures"))]
    use_context_provider(|| data);

    // Reading the revision subscribes this component to the engine's news.
    let _ = revision();
    let ui = state();
    // Every text of this render is in the language of the state: a new language shows
    // everywhere at once.
    app.catalog = app.catalog.with_locale(ui.language);
    let language = ui.language.code();
    let view = View {
        frame: app.source.frame(),
        ui,
        data: data(),
        host_data: data,
        app,
        state,
        handles,
        wash,
    };
    new_version::begin(&view);
    protected::wake_after_click_guard(&view, guard_wake);
    copy_chain_when_shown(&view, copy_scheduled);
    let key_view = view.clone();
    let resize_view = view.clone();
    // A detail stands in the place of the screen. The issue pane is docked beside the
    // issues from 1 280 px, over them below.
    let covered = view.ui.list_covered();
    let pane = view.ui.pane_visible();
    let docked = view.ui.pane_docked();
    let columns = if view.ui.shells.covers() {
        // An enlarged panel of shells takes the place of the screen.
        "cols covered"
    } else if pane && docked {
        "cols with-pane"
    } else {
        "cols"
    };
    let mut app_handle = view.handles.app;
    // While a dialog is open, everything under its scrim is inert: Tab cannot reach it
    // and it takes no click (rule L4). The context switcher and the language button stay
    // usable.
    let inert = behind_inert(&view);
    let mut app_class = String::from("app");
    if crate::frame::folded(&view.ui) {
        app_class.push_str(" rail");
    }
    if let Some(size) = crate::overview::deck::WindowClass::of(view.ui.window).code() {
        app_class.push(' ');
        app_class.push_str(size);
    }
    // The mode: in the first drawing already, so nothing changes colour when the window
    // opens.
    let light = view.ui.light.shown().code();
    // The Overview has the picture of its header behind it. Every other screen, and the
    // context picker, keep the Triage panel.
    let over = crate::overview::in_sight(&view.ui, &view.frame);
    let main_class = if over {
        "main over"
    } else {
        "main triage on-slab"
    };
    // A moment of the past is marked: the counts that have no history go away.
    if over && view.ui.marks.shown().moment.is_some() {
        app_class.push_str(" past");
    }
    rsx! {
        div {
            class: "{app_class}",
            lang: "{language}",
            "data-light": light,
            tabindex: "-1",
            // The focus falls back here when its element is gone ([`focus`]).
            onmounted: move |event| app_handle.set(Some(event.data())),
            onkeydown: move |event: KeyboardEvent| on_key(&key_view, &event),
            oninput: move |_| on_typed(),
            onresize: move |event| {
                if let Ok(size) = event.get_content_box_size() {
                    on_window_resize(&resize_view, size.width, size.height);
                }
            },
            {skip_link(&view, inert)}
            {header::render(&view)}
            {sidebar::render(&view)}
            // The context picker fills the main panel (frame A7): no main bar.
            if view.ui.picker.open {
                div {
                    class: "main triage on-slab",
                    "inert": dialog_shown(&view).then_some("true"),
                    {picker::render(&view)}
                }
            } else {
                div { class: main_class, "inert": inert,
                    {mainbar::render(&view)}
                    {banner::render(&view)}
                    div { class: columns,
                        if covered {
                            {detail::render(&view)}
                        } else {
                            {screen(&view)}
                        }
                        // One slot for the issue pane: crossing the breakpoint changes the
                        // class of the same element, so the focus it holds stays.
                        if pane {
                            {issues::pane(&view, !docked)}
                        }
                        // The assistant panel, over the screen (absent while closed).
                        if view.ui.assistant.open {
                            {assistant::panel(&view)}
                        }
                    }
                    // The shells, under the screen, whatever it is.
                    {shell_panel::render(&view)}
                }
            }
            if view.ui.palette.open {
                {palette::render(&view)}
            }
            if view.ui.shortcuts_open {
                {shortcuts::render(&view)}
            }
            {dialogs::render(&view)}
            {protected::dialogs(&view)}
            {port_forward::dialog(&view)}
            if diagnostic_shown(&view) {
                {diagnostic::render(&view)}
            }
            if incident_shown(&view) {
                {incident::dialog(&view)}
            }
            {assistant_settings::dialog(&view)}
            {prometheus_setting::dialog(&view)}
            {protected::toast(&view)}
            {logs_tab::download_toast(&view)}
            {files_tab::copy_toast(&view)}
            {typed}
        }
    }
}

/// The first stop of the page: past the sidebar, to the list or the dashboard. Seen only
/// while it has the focus.
fn skip_link(view: &View, inert: Option<&'static str>) -> Element {
    let text = view.catalog().text(kd_catalog::room::keys::SKIP);
    let click_view = view.clone();
    let key_view = view.clone();
    let to_content = |ui: &mut UiState| crate::keys::focus_region(ui, Region::Table);
    rsx! {
        button {
            id: "skip",
            class: "skip on-slab",
            r#type: "button",
            "inert": inert,
            onclick: move |_| click_view.update(to_content),
            onkeydown: move |event: KeyboardEvent| {
                let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
                // Its own keys: the window would open the selected row.
                if input.is(&crate::keys::KeyName::Enter) || input.is_char(" ") {
                    event.prevent_default();
                    event.stop_propagation();
                    key_view.update(to_content);
                }
            },
            "{text}"
        }
    }
}

/// "Copier la chaîne en Markdown" of the palette, "Copy chain" of a detail whose chain
/// the app did not hold yet, or "Copier la chaîne" of the menu of a row: once the chain
/// of its object is there (the drawer of the object on any
/// tab: its Why tab, or the copy sources of the page; the pane of the issue whose cause
/// it is), it is copied as `y` copies it ([`why::copy_chain`]: the "Copié" note shows
/// next to the panel buttons). Scheduled once per object.
fn copy_chain_when_shown(view: &View, mut scheduled: CopyValue<Option<kd_api::ObjectKey>>) {
    let Some(key) = view.ui.chain_copy_pending.clone() else {
        if scheduled.peek().is_some() {
            scheduled.set(None);
        }
        return;
    };
    // The drawer of the object (`y` or "Copy chain" of a drawer whose chain the app did
    // not hold yet: its Why tab when it fails).
    let in_detail = view
        .ui
        .detail
        .as_ref()
        .is_some_and(|detail| detail.key == key);
    // The pane of the issue highlighted, its cause the object, with its chain.
    let in_issue_pane = view.ui.screen == Screen::Issues
        && view.ui.pane_visible()
        && crate::issues::shown(view.data.shown_issues(), &view.ui.issues).is_some_and(|issue| {
            issue.cause.key == key && issue.chain.as_ref().is_some_and(|chain| chain.start == key)
        });
    let shown = in_issue_pane
        || (in_detail
            && view.ui.chain.start.as_ref() == Some(&key)
            && view
                .data
                .chain
                .as_deref()
                .is_some_and(|chain| chain.start == key));
    if !shown || scheduled.peek().as_ref() == Some(&key) {
        return;
    }
    scheduled.set(Some(key));
    let copy_view = view.clone();
    spawn(async move {
        why::copy_chain(&copy_view, crate::chain::CopyFormat::Markdown);
        let mut state = copy_view.state;
        state.with_mut(|ui| ui.chain_copy_pending = None);
    });
}

/// `inert` for what lies under the scrim of an open dialog (a dialog of live mode, of a
/// protected action, the diagnostic preview, the incident report, the settings of the
/// assistant, the command
/// palette or the shortcuts sheet): the main panel, the entries of the sidebar and the
/// parts of its foot but the language button (rule L4). The focus stays in the dialog.
///
/// The open context picker takes the place of the dialog, and nothing else can be used: the
/// palette would close it, and the dialog come back over the palette.
pub fn behind_inert(view: &View) -> Option<&'static str> {
    let waits = || {
        let mut under = view.clone();
        under.ui.picker.open = false;
        dialog_shown(&under)
    };
    (dialog_shown(view) || (view.ui.picker.open && waits())).then_some("true")
}

/// Whether a dialog is on screen, with its scrim.
fn dialog_shown(view: &View) -> bool {
    modal(&view.ui, &view.frame).is_some()
        || protected::dialog_open(view)
        || diagnostic_shown(view)
        || incident_shown(view)
        || assistant_settings::shown(view)
        || prometheus_setting::shown(view)
        || view.ui.palette.open
        || view.ui.shortcuts_open
}

/// Whether the preview of the diagnostic report shows: it is open, and neither the
/// context picker nor a dialog of live mode or of a protected action is (they come
/// first, and keep the keys).
fn diagnostic_shown(view: &View) -> bool {
    view.ui.diagnostic.is_some() && nothing_comes_first(view)
}

/// Whether the incident report shows: it is open, and nothing comes first, as for
/// [`diagnostic_shown`].
fn incident_shown(view: &View) -> bool {
    view.ui.incident.is_some() && nothing_comes_first(view)
}

fn nothing_comes_first(view: &View) -> bool {
    !view.ui.picker.open && modal(&view.ui, &view.frame).is_none() && !protected::dialog_open(view)
}

/// Picks the context `name` (Enter or a click in the picker, a context of the palette):
/// it opens that context ([`open_context`]: the host of a launch with `--context`; on
/// fixed data the switch is only recorded), or asks first when a dialog (the picker may
/// cover it) or a chain is open or a group action runs (rule L2); the picker closes, or
/// stays while a pick that cannot start leaves no context open. The open context, or one
/// whose auth is not supported, only closes the
/// picker; a host that never read its kubeconfig has no open context
/// ([`Frame::kubeconfig_unread`]): a pick of its context starts a new host.
pub fn pick_context(view: &View, name: &str) {
    let unread = view.frame.kubeconfig_unread();
    let context = context_named(&view.frame.contexts, name)
        .cloned()
        .map(|mut context| {
            context.current &= !unread;
            context
        });
    // What a running group did not send yet would never be sent.
    let dialog_open = approval_to_show(&view.state.peek(), &view.frame).is_some()
        || crate::protected::dialog_waits(
            &view.state.peek().protected,
            &view.host_data.peek().protected,
        )
        || view.host_data.peek().port_forward.dialog.is_some()
        || view.host_data.peek().protected.group.runs()
        || !view.frame.changing.is_empty()
        || crate::create::holds(
            &view.state.peek().protected,
            &view.host_data.peek().protected,
        );
    let mut choice = ContextChoice::Stay;
    view.update(|ui| {
        choice = choose_context(ui, context.as_ref(), dialog_open);
        match choice {
            // The picker closes once the new host runs ([`UiState::reset_for_new_context`]).
            ContextChoice::Switch(_) => Vec::new(),
            // From the palette the picker is not open: the focus stays where the
            // palette gives it back.
            ContextChoice::Stay | ContextChoice::Confirm(_) if ui.picker.open => close_picker(ui),
            ContextChoice::Stay | ContextChoice::Confirm(_) => Vec::new(),
        }
    });
    if let ContextChoice::Switch(name) = choice {
        open_context(view, &name);
    }
}

/// Opens the context `name` (rule L2): the host is started again on it,
/// and everything that belonged to the previous context is forgotten (selections,
/// scroll, chains, dialogs, the data of its events, its port-forwards, which the old
/// host kills: a toast says how many were running); the filter texts and the saved
/// views are sent again to the new host, with the namespaces saved for the new
/// context ([`crate::lists::saved_namespaces`]). On an error the previous context stays, and
/// the error goes to the sidebar foot.
pub fn open_context(view: &View, name: &str) {
    let mut data = view.host_data;
    // The port-forwards belong to the context: the old host kills them when it stops.
    let stopped = crate::port_forward::running(&view.frame.status.forwards);
    let previous = view.frame.context_name().unwrap_or_default().to_string();
    let conversation = !data.peek().assistant.messages.is_empty();
    match view.app.source.switch_context(name) {
        Ok(()) => {
            // What the source knew at start stays: the restart notice, and the offline
            // notice of a window that runs no host (its switch does nothing). The
            // conversation of the assistant belonged to the previous context: the panel
            // says it was cleared.
            data.set(view.app.source.initial_data());
            if stopped > 0 {
                data.with_mut(|data| data.protected.forwards_stopped(stopped, previous));
            }
            // The filter texts and the saved views are sent again to the new host
            // (rule L2): its lists start on no filter and "All". The namespaces are
            // those picked the last time this context was open.
            let frame = view.app.source.frame();
            let saved = crate::lists::saved_namespaces(view.app.preferences.as_ref(), name);
            let prometheus = crate::prometheus_setting::saved(view.app.preferences.as_ref(), name);
            let mut commands = Vec::new();
            // The draft of the editor belonged to the previous context (the switch
            // confirmation said it would be lost).
            let mut state = view.state;
            state.with_mut(crate::edit::drop_for_switch);
            view.update(|ui| {
                ui.reset_for_new_context();
                ui.namespace = saved;
                ui.prometheus = prometheus;
                crate::assistant::context_switched(ui, conversation, name);
                // Opened from the page "All my clusters": on its problems.
                let effects = crate::clusters::arrived(ui, name);
                commands = ui.commands_for_new_context();
                effects
            });
            for (table, command) in commands {
                // A stopped host shows in the sidebar foot.
                let _ = view.app.source.send(frame.generation_for(table), command);
            }
        }
        Err(error) => {
            // The previous context stays (or, before a first pick, the picker).
            view.update(|ui| {
                ui.live.confirm_switch = None;
                if ui.picker.open {
                    close_picker(ui)
                } else {
                    Vec::new()
                }
            });
            if let Some(code) = error.code() {
                data.with_mut(|data| data.notices.push((code, Params::new())));
            }
        }
    }
}

/// A new size of the window content.
fn on_window_resize(view: &View, width: f64, height: f64) {
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    view.update(|ui| {
        let docked = ui.pane_docked();
        ui.window = WindowSize { width, height };
        // A pane that just became docked (or the reverse) keeps the focus only while
        // it is on screen; when it is, the focus goes to it again (the same element,
        // whatever its place: never `<body>`).
        if ui.focus == Region::Chain && !ui.pane_visible() {
            ui.focus = Region::Table;
            return vec![Effect::Focus(FocusTarget::Table)];
        }
        if ui.pane_docked() != docked && ui.focus == Region::Chain {
            return vec![Effect::Focus(FocusTarget::Chain)];
        }
        Vec::new()
    });
}

/// The center of the window for the screen shown.
fn screen(view: &View) -> Element {
    match view.ui.screen {
        Screen::Issues => issues::issues_screen(view),
        Screen::Changes => changes::screen(view),
        Screen::Access => access::screen(view),
        Screen::Sizing => sizing::screen(view),
        Screen::Scans => scans::screen(view),
        Screen::Compliance => compliance::screen(view),
        Screen::Talk => talk::screen(view),
        Screen::Upgrade => upgrade::screen(view),
        Screen::Compare => compare::screen(view),
        Screen::Clusters => clusters::screen(view),
        Screen::Overview => overview::overview_screen(view),
        Screen::Pods => tables::pods_screen(view),
        Screen::ExternalSecrets => eso::eso_screen(view),
        Screen::PortForwards => port_forward::page(view),
        Screen::Kind(kind) => kinds::kind_screen(view, kind),
    }
}

/// The keyboard handler of the whole window.
fn on_key(view: &View, event: &KeyboardEvent) {
    let input = KeyInput {
        repeat: event.is_auto_repeating(),
        ..KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers())
    };
    // The language menu of the sidebar foot is drawn over everything, dialogs included:
    // while it is open, it keeps the keys.
    if view.state.peek().language_menu.open {
        let mut handled = false;
        view.update(|ui| {
            let outcome = crate::language::menu_key(ui, &input);
            handled = outcome.handled;
            outcome.effects
        });
        if handled {
            event.prevent_default();
            event.stop_propagation();
        }
        return;
    }
    // A dialog of live mode keeps the keys: only Escape is ours, the window shortcuts
    // are off, and its buttons take Tab, Enter and Space.
    let open_modal = modal(&view.state.peek(), &view.frame);
    if let Some(open_modal) = open_modal {
        match modal_key(&open_modal, &input) {
            ModalKey::Reject(fingerprint) => {
                event.prevent_default();
                dialogs::answer_approval(view, &fingerprint, false);
            }
            ModalKey::KeepContext => {
                event.prevent_default();
                view.update(|ui| {
                    ui.live.confirm_switch = None;
                    Vec::new()
                });
            }
            ModalKey::Open(name) => {
                event.prevent_default();
                open_context(view, &name);
            }
            ModalKey::KeepEditing => {
                event.prevent_default();
                view.update(crate::edit::keep_editing);
            }
            ModalKey::Stay => {
                event.prevent_default();
                view.update(crate::shell_panel::stay);
            }
            ModalKey::Hold => event.prevent_default(),
            ModalKey::Pass => {}
        }
        return;
    }
    // A protected dialog (container chooser, confirmation) keeps the keys too, and so
    // does the port-forward dialog.
    if protected::on_modal_key(view, event, &input) {
        return;
    }
    if port_forward::on_modal_key(view, event, &input) {
        return;
    }
    // So does the "⋯" menu of the sidebar foot while it is open, and the unfolded row of
    // a port-forward (Escape goes on to the reducer, which closes it).
    if foot::more_menu_key(view, event, &input) {
        return;
    }
    if port_forward::row_key(view, event, &input) {
        return;
    }
    // So does the preview of the diagnostic report, and the settings of the assistant.
    if diagnostic::on_modal_key(view, event, &input) {
        return;
    }
    if incident::on_modal_key(view, event, &input) {
        return;
    }
    if assistant_settings::on_modal_key(view, event, &input) {
        return;
    }
    if prometheus_setting::on_modal_key(view, event, &input) {
        return;
    }
    // The composer of the assistant types its keys; Enter sends, Escape closes.
    if assistant::on_composer_key(view, event, &input) {
        return;
    }
    // So does the popover of the namespace token: its search field types the other keys.
    if namespace_menu_key(view, event, &input) {
        return;
    }
    // So do those of the page of the access rights.
    if access::menu_key(view, event, &input) {
        return;
    }
    // And those of the page "Who can talk to whom".
    if talk::menu_key(view, event, &input) {
        return;
    }
    // And the one of a side of "Compare".
    if compare::menu_key(view, event, &input) {
        return;
    }
    // So does the column chooser, and the menu of a row.
    if columns_menu_key(view, event, &input) {
        return;
    }
    if row_menu_key(view, event, &input) {
        return;
    }
    if key_down(view, &input) {
        event.prevent_default();
        event.stop_propagation();
    }
}

/// A key while the popover of the namespace token is open: it keeps them
/// ([`crate::lists::namespace_menu_key`]); returns whether it is open.
fn namespace_menu_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let (choices, shown) = {
        let ui = view.state.peek();
        if ui.namespace_menu.is_none() {
            return false;
        }
        (
            crate::lists::namespace_choices(&view.frame, &ui.namespace),
            shows_namespace_token(&ui, &view.frame),
        )
    };
    // A popover whose token left the screen (a detail opened by a click) holds nothing;
    // its filter field left with it, so the focus goes to the region.
    if !shown {
        view.update(|ui| {
            ui.namespace_menu = None;
            Vec::new()
        });
        return false;
    }
    let mut handled = false;
    view.update(|ui| {
        let outcome = crate::lists::namespace_menu_key(ui, input, &choices);
        handled = outcome.handled;
        outcome.effects
    });
    if handled {
        event.prevent_default();
        event.stop_propagation();
    }
    true
}

/// A key while the column chooser is open: it keeps them but the shortcuts of the
/// window ([`crate::columns::menu_key`]); returns whether it is open.
fn columns_menu_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let rows = {
        let ui = view.state.peek();
        if ui.columns.menu.is_none() {
            return false;
        }
        // A chooser whose list left the screen (a detail in its place) holds nothing.
        (crate::columns::has_chooser(ui.screen) && !ui.list_covered())
            .then(|| crate::columns::shown_list(&ui, &view.frame, view.data.volumes.as_ref()))
            .map(crate::columns::menu_rows)
    };
    let Some(rows) = rows else {
        view.update(crate::columns::close_menu);
        return false;
    };
    let mut handled = false;
    view.update(|ui| {
        let outcome = crate::columns::menu_key(ui, input, &rows);
        handled = outcome.handled;
        outcome.effects
    });
    if handled {
        event.prevent_default();
        event.stop_propagation();
    }
    true
}

/// A key while the menu of a row is open: it keeps them but the shortcuts of the window
/// ([`crate::row_menu::menu_key`]); returns whether it is open. A menu whose row left
/// the list (gone, filtered out, another screen, a detail in its place) closes and holds
/// nothing.
fn row_menu_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    let enabled = {
        let ui = view.state.peek();
        let Some(menu) = ui.row_menu.as_ref() else {
            return false;
        };
        let shown = !ui.list_covered()
            && match &menu.issue {
                Some(id) => {
                    ui.screen == Screen::Issues
                        && view.data.shown_issues().is_some_and(|list| {
                            crate::issues::find(list, ui.issues.tab, id).is_some()
                        })
                }
                None => {
                    ui.screen.table() == menu.table
                        && row_menu::nav_table(&view.frame, menu.table)
                            .index_of(&menu.key)
                            .is_some()
                }
            };
        shown.then(|| {
            let list = row_menu::nav_table(&view.frame, menu.table);
            let checked = ui.table(menu.table).checks(list.checks()).count();
            crate::row_menu::gated(&view.frame, &view.data.protected, menu, checked)
                .into_iter()
                .map(|(action, block)| (action, block.is_none()))
                .collect::<Vec<_>>()
        })
    };
    let Some(drawn) = enabled else {
        view.update(|ui| {
            ui.row_menu = None;
            Vec::new()
        });
        return false;
    };
    let mut handled = false;
    view.update(|ui| {
        let table = ui
            .row_menu
            .as_ref()
            .map_or(TableId::Pods, |menu| menu.table);
        let list = row_menu::nav_table(&view.frame, table);
        let outcome = crate::row_menu::menu_key(ui, input, &drawn, list);
        handled = outcome.handled;
        outcome.effects
    });
    if handled {
        event.prevent_default();
        event.stop_propagation();
    }
    true
}

/// A key of the window once no dialog or menu holds it: the reducer
/// ([`handle_key`]), its effects, then what follows any change (the drawer, the logs,
/// the protected actions, the subscriptions). Returns whether the key was used (its
/// default action is then prevented).
pub(crate) fn key_down(view: &View, input: &KeyInput) -> bool {
    let mut state = view.state;
    let mut next = state.peek().clone();
    // `w`, the arrows and `y` offer the Why tab only while the object fails.
    detail::note_failing(view, &mut next);
    let (picker_rows, picker_files) = if next.picker.open {
        let unread = view.frame.kubeconfig_unread();
        let rows = crate::picker::rows(&view.frame.contexts, &next.picker.query, unread);
        (
            crate::picker::row_keys(&view.frame.contexts, &rows, unread),
            crate::picker::file_keys(&view.frame.kubeconfig, &view.frame.contexts, unread),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let current_context = current_context_name(view);
    let chain = why::keyboard(view);
    let lines = logs_tab::nav_lines(view);
    let nav = lines.nav();
    let known_chain = detail::known_detail_chain(view).is_some();
    let table: &dyn crate::keys::NavTable = match next.screen.table() {
        TableId::Pods => view.frame.pods.as_ref(),
        TableId::ExternalSecrets => view.frame.external_secrets.as_ref(),
        TableId::Resources => &view.frame.kind_view.table,
    };
    let palette_rows = if next.palette.open {
        let mut fresh = view.clone();
        fresh.ui = next.clone();
        palette::model(&fresh).rows
    } else {
        Vec::new()
    };
    let dialog_open = modal(&next, &view.frame).is_some()
        || crate::protected::modal(&next, &view.host_data.peek().protected).is_some()
        || view.host_data.peek().port_forward.dialog.is_some();
    let kind_views = crate::lists::kind_views(next.screen, &view.frame.kind_view);
    let before = next.clone();
    let namespace_token = shows_namespace_token(&next, &view.frame);
    let mut cx = KeyContext {
        table,
        picker: &picker_rows,
        picker_files: &picker_files,
        chain_focus: &chain.focus,
        chain_objects: &chain.objects,
        chain_shown: chain.shown,
        chain_steps: &chain.steps,
        logs: nav,
        known_chain,
        exec_block: crate::protected::block_reason(&view.frame, crate::protected::ActionKind::Exec),
        edit_block: crate::protected::block_reason(&view.frame, crate::protected::ActionKind::Edit),
        dialog_open,
        current_context: current_context.as_deref(),
        palette: &palette_rows,
        kind_views: &kind_views,
        issues: view.data.shown_issues(),
        namespace_token,
        kinds: &view.frame.kinds,
    };
    // ⌘E has the gate of the bar, the row menu and the palette: the host's refusal of an
    // edit of the object it targets disables it too.
    if let Some(object) = crate::keys::action_target(&next, &cx, crate::actions::ObjectAction::Edit)
    {
        cx.edit_block =
            crate::protected::edit_block(&view.frame, &view.host_data.peek().protected, &object);
    }
    // The keys of the Overview move over what the page holds.
    let on_page = next.screen == Screen::Overview && next.focus == Region::Table;
    if on_page {
        next.overview.board = overview::board(view);
    }
    // So do those of the page of what changed.
    if next.screen == Screen::Changes && next.focus == Region::Table {
        next.changes.stops = changes::stops(view);
    }
    if next.screen == Screen::Access && next.focus == Region::Table {
        next.access.stops = access::stops(view);
    }
    if next.screen == Screen::Sizing && next.focus == Region::Table {
        next.sizing.stops = sizing::stops(view);
    }
    if next.screen == Screen::Talk && next.focus == Region::Table {
        next.talk.stops = talk::stops(view);
    }
    if next.screen == Screen::Scans && next.focus == Region::Table {
        next.scans.stops = scans::stops(view);
    }
    if next.screen == Screen::Compliance && next.focus == Region::Table {
        next.compliance.stops = compliance::stops(view);
    }
    if next.screen == Screen::Upgrade && next.focus == Region::Table {
        next.upgrade.shown = upgrade::shown(view);
    }
    if next.screen == Screen::Compare && next.focus == Region::Table {
        next.compare.shown = Some(compare::shown(view));
    }
    if next.screen == Screen::Clusters && next.focus == Region::Table {
        next.clusters.noted = clusters::noted(view, &next);
    }
    // And those of the tabs of an Application, of a Rollout and of an ApplicationSet.
    argo_tabs::note(view, &mut next);
    let mut outcome = handle_key(&mut next, input, &cx);
    next.overview.board = crate::overview::Board::default();
    next.changes.stops = Vec::new();
    next.access.stops = Vec::new();
    next.sizing.stops = Vec::new();
    next.scans.stops = Vec::new();
    next.compliance.stops = Vec::new();
    next.talk.stops = Vec::new();
    next.upgrade.shown = None;
    next.compare.shown = None;
    next.clusters.noted = crate::clusters::Noted::default();
    if let Some(detail) = next.detail.as_mut() {
        detail.argo.drawn = crate::argo_tabs::Drawn::default();
    }
    // A key that would leave a changed draft of the editor waits for "Abandonner les
    // modifications ?".
    crate::edit::hold_leave(&state.peek(), &mut next, &mut outcome.effects);
    refocus_after_overlay(&before, &next, &mut outcome.effects);
    let handled = outcome.handled;
    if let Some(stop) = next.overview.cursor.filter(|_| on_page)
        && next.overview.cursor != before.overview.cursor
    {
        reveal_stop(view.handles, stop);
    }
    if next != *state.peek() {
        state.set(next);
    }
    run_effects(outcome.effects, view);
    after_drawer(&view.app.source, &mut state, &view.frame, view.handles);
    send_pending_logs(&view.app.source, &mut state, &view.host_data, &view.frame);
    sync_files(
        &view.app.source,
        view.app.downloads.as_deref(),
        &mut state,
        &view.host_data,
    );
    sync_releases(&view.app.source, &mut state, &mut view.host_data.clone());
    if let Some(target) = protected::after_change(
        &view.app.source,
        &mut state,
        &mut view.host_data.clone(),
        &view.frame,
    ) {
        focus(view.handles, target);
    }
    subscribe_overview(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_issues(&view.app.source, &mut view.host_data.clone(), &view.frame);
    incident::follow(
        &view.app.source,
        &mut state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    show_usage_history(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_changes(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_access(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_talk(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_sizing(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_scans(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_compliance(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_upgrade(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_compare(
        &view.app.source,
        &mut state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    clusters::after_change(state);
    let moved = narrow_issues(&mut state, &mut view.host_data.clone(), view.catalog());
    let mut shown = resolve_show_pending(&mut state, &view.frame);
    shown.extend(settle_rule(&mut state, view.host_data));
    shown.extend(moved.map(Effect::RevealIssue));
    run_effects(shown, view);
    handled
}

/// The signals the wake loop writes, and the preferences it saves to.
#[derive(Clone)]
struct Pump {
    state: Signal<UiState>,
    data: Signal<HostData>,
    revision: Signal<u64>,
    handles: Handles,
    preferences: Option<kd_shell::settings::PreferencesWriter>,
    /// The catalog of the app (the search of the Issues screen reads its titles).
    catalog: Catalog,
    /// The status of the step before.
    status: std::sync::Arc<kd_shell::HostStatus>,
}

impl Pump {
    /// Whether a protected dialog or the port-forward dialog is on screen.
    fn protected_dialog_open(&self) -> bool {
        let ui = self.state.peek();
        let data = self.data.peek();
        crate::protected::modal(&ui, &data.protected).is_some()
            || (data.port_forward.dialog.is_some() && !ui.picker.open)
    }

    /// What the user looks at in the logs of the drawer.
    fn reading(&self) -> Option<Reading> {
        let ui = self.state.peek();
        let logs = &ui.detail.as_ref()?.logs;
        Some(Reading::of(logs, &self.data.peek().logs.read()))
    }

    /// New lines came: a view that does not follow the end stays on the line read. Under
    /// another tab of the drawer too: the session goes on, and the Logs tab shows again
    /// where it was.
    fn keep_reading(&mut self, reading: &Reading) {
        let mut next = self.state.peek().clone();
        let Some(detail) = next.detail.as_mut() else {
            return;
        };
        let top = reading.keep(&mut detail.logs, &self.data.peek().logs.read());
        let shown = detail.tab == kd_api::detail::DetailTab::Logs;
        if next != *self.state.peek() {
            self.state.set(next);
        }
        if let Some(top) = top.filter(|_| shown) {
            scroll_logs_down_to(self.handles, top);
        }
    }

    /// Waits for news from the engine, folds the events into the host data, forgets
    /// the handled selections, sends a pending chain request, then re-renders the
    /// window. Returns the frame the news was read with.
    async fn step(&mut self, source: &Source, notify: &tokio::sync::Notify) -> Frame {
        notify.notified().await;
        let events = source.drain_events();
        let frame = source.frame();
        let status = std::mem::replace(&mut self.status, frame.status.clone());
        // Before the events: the ones of a new engine are not what is forgotten.
        let rebuilt = self.data.with_mut(|data| {
            foot::drop_over(&mut data.notices, &status, &frame.status);
            data.note_context(frame.context_gen())
        });
        let lines_before = self.data.peek().logs.read().last_seq;
        // Read before the events: the answer of the host closes the dialog as it is
        // folded.
        let dialog_before = self.protected_dialog_open();
        let refused_before = self.data.peek().protected.unavailable.clone();
        let assistant_news = events
            .iter()
            .any(|event| assistant::is_conversation_event(&event.body));
        let new_lines = events
            .iter()
            .any(|event| matches!(event.body, Event::LogLines { .. }));
        let reading = new_lines.then(|| self.reading()).flatten();
        if !events.is_empty() {
            self.data.with_mut(|data| {
                for event in events {
                    data.apply(event, frame.context_gen());
                }
            });
        }
        if let Some(reading) = reading {
            self.keep_reading(&reading);
        }
        let ui = self.state.peek().clone();
        self.data.with_mut(|data| {
            data.prune_detail(&ui);
            data.protected.tick(frame.now);
        });
        crate::clipboard::clear_when_due();
        if rebuilt {
            ask_again(source, &mut self.state, &self.data, &frame);
        }
        // A group action that waited for the checks is asked for now.
        let asked = reconcile(&mut self.state, &frame);
        // A namespace picked that the cluster no longer lists leaves the choice.
        let dropped = drop_vanished_namespaces(&mut self.state, &frame);
        let moved = narrow_issues(&mut self.state, &mut self.data, &self.catalog);
        if let Some(key) = reconcile_issues(&mut self.state, &self.data).or(moved) {
            reveal_issue(self.handles, &key);
        }
        // The host accepted a delete: its detail, if open, goes back to its list. And
        // "Voir dans la liste" of the palette: a generic table arrives later.
        let mut effects = close_deleted_detail(&mut self.state, &mut self.data);
        // The host created the Job of a trigger: the drawer of its CronJob opens it.
        effects.extend(open_triggered_job(
            &mut self.state,
            &mut self.data,
            &frame.kinds,
        ));
        effects.extend(resolve_show_pending(&mut self.state, &frame));
        effects.extend(settle_rule(&mut self.state, self.data));
        effects.extend(dropped);
        effects.extend(asked);
        effects.extend(take_shells(source, &mut self.state));
        for effect in effects {
            match effect {
                Effect::Send { table, command } => {
                    // A stopped host shows in the sidebar foot.
                    let asked = crate::secret_values::asked(&command).cloned();
                    if source.send(frame.generation_for(table), command).is_ok() {
                        secret_values::note_sent(self.data, asked);
                    }
                }
                Effect::RevealRow { table, index } => {
                    reveal_row(&frame, self.state, self.handles, table, index);
                }
                Effect::RevealIssue(key) => reveal_issue(self.handles, &key),
                Effect::Focus(target) => focus(self.handles, target),
                Effect::SaveNamespaces(namespaces) => {
                    save_namespaces(self.preferences.as_ref(), &frame, &namespaces);
                }
                Effect::SaveDebugImage(image) => {
                    save_debug_image(self.preferences.as_ref(), &image);
                }
                _ => {}
            }
        }
        request_pending_chain(source, &mut self.state, &frame);
        after_drawer(source, &mut self.state, &frame, self.handles);
        send_pending_logs(source, &mut self.state, &self.data, &frame);
        sync_files(source, None, &mut self.state, &self.data);
        sync_releases(source, &mut self.state, &mut self.data);
        if let Some(target) =
            protected::after_change(source, &mut self.state, &mut self.data, &frame)
        {
            focus(self.handles, target);
        }
        subscribe_overview(source, &self.state, &mut self.data, &frame);
        subscribe_issues(source, &mut self.data, &frame);
        incident::follow(source, &mut self.state, &mut self.data, &frame);
        show_usage_history(source, &self.state, &mut self.data, &frame);
        subscribe_changes(source, &self.state, &mut self.data, &frame);
        subscribe_access(source, &self.state, &mut self.data, &frame);
        subscribe_sizing(source, &self.state, &mut self.data, &frame);
        subscribe_talk(source, &self.state, &mut self.data, &frame);
        subscribe_scans(source, &self.state, &mut self.data, &frame);
        subscribe_compliance(source, &self.state, &mut self.data, &frame);
        subscribe_upgrade(source, &self.state, &mut self.data, &frame);
        subscribe_compare(source, &mut self.state, &mut self.data, &frame);
        // An action refused before its popup gives the focus back as a popup that closes does.
        let refused = {
            let data = self.data.peek();
            let unavailable = &data.protected.unavailable;
            unavailable.is_some() && *unavailable != refused_before
        };
        let answered = dialog_before || (refused && !self.state.peek().palette.open);
        if answered && !self.protected_dialog_open() {
            // The host answered: the focus goes to the shell that opened, or back to its region.
            let target = crate::shell_panel::under_popup(&self.state.peek());
            focus(self.handles, target);
        }
        let lines_after = self.data.peek().logs.read().last_seq;
        if lines_after != lines_before {
            follow_new_lines(&self.state.peek(), &self.data.peek(), self.handles);
        }
        // The conversation grew: it follows its end unless the user scrolled up.
        if assistant_news {
            let ui = self.state.peek();
            if ui.assistant.open && ui.assistant.follow_end {
                scroll_assistant_to_end(self.handles);
            }
        }
        self.revision += 1;
        frame
    }
}

/// The shells the host has now, for the panel at the bottom: a new one is shown there and
/// takes the keyboard ([`crate::shell_panel::take_list`]).
fn take_shells(source: &Source, state: &mut Signal<UiState>) -> Vec<Effect> {
    let tabs = source.shells().list();
    if state.peek().shells.tabs == tabs {
        return Vec::new();
    }
    let mut next = state.peek().clone();
    let effects = crate::shell_panel::take_list(&mut next, tabs);
    state.set(next);
    effects
}

/// Keeps the image a debug container just started with, on a thread of its own.
fn save_debug_image(writer: Option<&kd_shell::settings::PreferencesWriter>, image: &str) {
    if let Some(writer) = writer {
        let _ = writer.set_debug_image(image);
    }
}

/// Drops from the namespaces picked for every list those the cluster no longer lists
/// ([`crate::lists::drop_vanished_namespaces`]); returns the effects of the new choice.
fn drop_vanished_namespaces(state: &mut Signal<UiState>, frame: &Frame) -> Vec<Effect> {
    if state.peek().namespace.is_all() {
        return Vec::new();
    }
    let mut next = state.peek().clone();
    let effects =
        crate::lists::drop_vanished_namespaces(&mut next, frame.kinds.namespaces.as_deref());
    if next != *state.peek() {
        state.set(next);
    }
    effects
}

/// The host accepted the delete of an object, alone or in a group: its drawer, if it is
/// open, closes, the focus back on its row of the list (a generic detail would otherwise
/// keep showing the last object read). The row then shows what the watch says. The popup
/// of a group that stays with its result keeps the focus.
fn close_deleted_detail(state: &mut Signal<UiState>, data: &mut Signal<HostData>) -> Vec<Effect> {
    let none = {
        let data = data.peek();
        data.protected.deleted.is_none() && data.protected.group.deleted.is_empty()
    };
    if none {
        return Vec::new();
    }
    let mut next = state.peek().clone();
    let (gone, popup) = data.with_mut(|data| {
        let protected = &mut data.protected;
        let deleted = protected.deleted.take();
        let open = next.detail.as_ref().map(|detail| &detail.key);
        let alone = deleted.is_some() && open == deleted.as_ref();
        let grouped = crate::group::takes_drawer(&next, &mut protected.group);
        (alone || grouped, protected.group.request().is_some())
    });
    if !gone {
        return Vec::new();
    }
    let mut effects = crate::keys::close_detail(&mut next);
    if popup {
        effects.retain(|effect| !matches!(effect, Effect::Focus(_)));
    }
    state.set(next);
    effects
}

/// The host created the Job of a trigger: the drawer, if it still shows the CronJob,
/// opens the Job ([`crate::protected::open_triggered_job`]).
fn open_triggered_job(
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    kinds: &kd_api::resources::KindList,
) -> Vec<Effect> {
    if data.peek().protected.triggered.is_none() {
        return Vec::new();
    }
    let mut next = state.peek().clone();
    let effects = data.with_mut(|data| {
        crate::protected::open_triggered_job(&mut next, &mut data.protected, kinds)
    });
    if next != *state.peek() {
        state.set(next);
    }
    effects
}

/// The engine was rebuilt (a new context generation): the open detail asks again for
/// what its dropped commands asked ([`HostData::reopen_detail`]), and so does the setting of
/// Prometheus. The pages ask by themselves.
fn ask_again(source: &Source, state: &mut Signal<UiState>, data: &Signal<HostData>, frame: &Frame) {
    let mut next = state.peek().clone();
    let mut commands = data.peek().reopen_detail(&mut next);
    if next.prometheus_setting.is_some() {
        commands.push(kd_api::Command::FindPrometheus);
    }
    let table = next.active_table();
    if next != *state.peek() {
        state.set(next);
    }
    for command in commands {
        // A stopped host shows in the sidebar foot.
        let _ = source.send(frame.generation_for(table), command);
    }
}

/// New log lines arrived: a view that follows the end scrolls to it.
fn follow_new_lines(ui: &UiState, data: &HostData, handles: Handles) {
    let Some(detail) = ui.detail.as_ref() else {
        return;
    };
    if detail.tab != kd_api::detail::DetailTab::Logs || !detail.logs.following() {
        return;
    }
    let bottom = if detail.logs.wrap {
        crate::logs::FOLLOW_END_SCROLL
    } else {
        let count = data.logs.read().shown_count();
        crate::logs::bottom_scroll_top(count, detail.logs.viewport_height, crate::logs::LINE_HEIGHT)
    };
    scroll_logs_down_to(handles, bottom);
}

/// Starts the task that wakes the UI when the engine has news.
fn start_wake_loop(
    app: AppContext,
    state: Signal<UiState>,
    data: Signal<HostData>,
    revision: Signal<u64>,
    handles: Handles,
) {
    let Some(notify) = app.source.notifier() else {
        return;
    };
    let mut pump = Pump {
        state,
        data,
        revision,
        handles,
        preferences: app.preferences.clone(),
        catalog: app.catalog.clone(),
        status: Default::default(),
    };
    spawn(async move {
        loop {
            let frame = pump.step(&app.source, &notify).await;
            if app.source.core_stopped() {
                // A core panic (its report is written): a new process takes over, with
                // the restart chain, on the context shown. Returns only when no guard
                // is kept (tests): nothing is relaunched.
                crate::restart::relaunch_after_core_stop(Some(&app.source), frame.context_name());
            }
        }
    });
}

/// Forgets the selections in flight that the core has handled, and the answer of the
/// approval dialog once the host has taken it ([`crate::live::forget_answered_approval`]).
/// The checks too ([`crate::checks`]): returns the request of the group action that
/// waited for them.
fn reconcile(state: &mut Signal<UiState>, frame: &Frame) -> Vec<Effect> {
    let mut next = state.peek().clone();
    crate::live::forget_answered_approval(&mut next, frame);
    next.pods
        .reconcile_selection(frame.pods.selected.as_ref(), frame.pods.view_gen);
    next.external_secrets.reconcile_selection(
        frame.external_secrets.selected.as_ref(),
        frame.external_secrets.view_gen,
    );
    next.resources.reconcile_selection(
        frame.kind_view.table.selected.as_ref(),
        frame.kind_view.table.view_gen,
    );
    let effects = [TableId::Pods, TableId::ExternalSecrets, TableId::Resources]
        .into_iter()
        .filter_map(|table| crate::group::reconcile(&mut next, row_menu::nav_table(frame, table)))
        .collect();
    next.kinds.sidebar_entries =
        kinds::sidebar_entries(&frame.kinds, &next.kinds, next.screen.entry());
    if next != *state.peek() {
        state.set(next);
    }
    effects
}

/// Sends the `RequestChain` (and the `Select` of an ExternalSecret) of a chain screen
/// shown again ([`UiState::show_screen`] re-arms it), once the list of the start's kind
/// is loaded.
pub(crate) fn request_pending_chain(source: &Source, state: &mut Signal<UiState>, frame: &Frame) {
    let pending = {
        let ui = state.peek();
        match &ui.chain.start {
            Some(start) if !ui.chain.request_sent => Some(start.clone()),
            _ => None,
        }
    };
    let Some(start) = pending else {
        return;
    };
    let loaded = frame
        .status
        .lists
        .iter()
        .find(|list| list.kind == start.kind)
        .is_some_and(|progress| progress.done);
    if !loaded {
        return;
    }
    let table = if start.kind == kd_api::Kind::Pod {
        TableId::Pods
    } else {
        TableId::ExternalSecrets
    };
    let generation = frame.generation_for(table);
    if start.kind == kd_api::Kind::ExternalSecret {
        let select = kd_api::Command::Select {
            table,
            key: Some(start.clone()),
        };
        // A stopped host shows in the sidebar foot.
        let _ = source.send(generation, select);
    }
    let _ = source.send(generation, kd_api::Command::RequestChain { start });
    state.with_mut(|ui| ui.chain.request_sent = true);
}

/// Remembers the status of the rendered rows, to wash the rows whose status changed
/// (600 ms, only up to 20 changes per second, cut by reduce motion).
#[derive(Debug, Default)]
pub struct WashTracker {
    rows: std::collections::HashMap<kd_api::ObjectKey, (String, Option<Instant>)>,
    seen: std::collections::HashSet<kd_api::ObjectKey>,
}

impl WashTracker {
    /// Starts a render: rows not observed until [`WashTracker::end_frame`] are forgotten.
    pub fn begin_frame(&mut self) {
        self.seen.clear();
    }

    /// Observes the status of a rendered row; returns whether it changed less than the
    /// wash duration ago.
    pub fn observe(&mut self, key: &kd_api::ObjectKey, status: &str, now: Instant) -> bool {
        self.seen.insert(key.clone());
        let entry = self
            .rows
            .entry(key.clone())
            .or_insert_with(|| (status.to_string(), None));
        if entry.0 != status {
            entry.0 = status.to_string();
            entry.1 = Some(now);
        }
        entry
            .1
            .is_some_and(|changed| now.duration_since(changed) < kd_tokens::motion::STATUS_WASH)
    }

    /// Ends a render.
    pub fn end_frame(&mut self) {
        let seen = &self.seen;
        self.rows.retain(|key, _| seen.contains(key));
    }
}

/// Moves the focus to the table region (used by clicks on rows).
pub fn focus_table(ui: &mut UiState) -> Vec<Effect> {
    if ui.focus == Region::Table && !ui.table(ui.active_table()).filter_focused {
        return Vec::new();
    }
    crate::keys::focus_region(ui, Region::Table)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::future::Future;
    use std::pin::{Pin, pin};
    use std::task::{Context, Poll, Waker};

    use dioxus::core::{AttributeValue, ElementId, Mutation};
    use dioxus::html::geometry::PixelsRect;
    use dioxus::html::geometry::euclid::{Point2D, Size2D};
    use dioxus::html::{MountedResult, PlatformEventData, RenderedElementBacking};
    use kd_api::{Code, Command, ObjectKey};

    use super::*;

    /// Where an area was scrolled to.
    type Scrolls = Rc<RefCell<Vec<(f64, f64)>>>;

    struct Area(Scrolls);

    impl RenderedElementBacking for Area {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn scroll(
            &self,
            to: PixelsVector2D,
            _behavior: ScrollBehavior,
        ) -> Pin<Box<dyn Future<Output = MountedResult<()>>>> {
            self.0.borrow_mut().push((to.x, to.y));
            Box::pin(async { Ok(()) })
        }
    }

    /// The pane of the logs, scrolled sideways: a line comes in, then a key moves it.
    fn moves() -> Element {
        let scrolls = use_context::<Scrolls>();
        use_hook(|| {
            let mut handles = Handles::new();
            let area = MountedData::new(Area(scrolls));
            handles.log_scroll.set(Some(Rc::new(area)));
            handles.log_left.set(120.0);
            scroll_logs_down_to(handles, 44.0);
            scroll_logs_to(handles, 66.0);
        });
        rsx! {}
    }

    /// Lets the page do what it has to, tasks and drawings.
    fn settle(dom: &mut VirtualDom) {
        for _ in 0..8 {
            let _ = pin!(dom.wait_for_work()).poll(&mut Context::from_waker(Waker::noop()));
            let _ = dom.render_immediate_to_vec();
        }
    }

    #[test]
    fn a_new_log_line_leaves_the_pane_where_it_is_sideways() {
        let scrolls = Scrolls::default();
        let mut dom = VirtualDom::new(moves).with_root_context(scrolls.clone());
        dom.rebuild_in_place();
        settle(&mut dom);
        assert_eq!(*scrolls.borrow(), [(120.0, 44.0), (0.0, 66.0)]);
    }

    /// The lines drawn so far, and those an area had when it was scrolled.
    #[derive(Clone, Default)]
    struct Drawn(Rc<Cell<usize>>, Rc<Cell<Option<usize>>>);

    impl RenderedElementBacking for Drawn {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn scroll(
            &self,
            _to: PixelsVector2D,
            _behavior: ScrollBehavior,
        ) -> Pin<Box<dyn Future<Output = MountedResult<()>>>> {
            self.1.set(Some(self.0.get()));
            Box::pin(async { Ok(()) })
        }
    }

    /// Two lines come in, and the pane goes to its end.
    fn grows() -> Element {
        let drawn = use_context::<Drawn>();
        let mut lines = use_signal(|| 3_usize);
        use_hook(|| {
            let mut handles = Handles::new();
            let area = MountedData::new(drawn.clone());
            handles.log_scroll.set(Some(Rc::new(area)));
            spawn(async move {
                lines += 2;
                scroll_logs_down_to(handles, crate::logs::FOLLOW_END_SCROLL);
            });
        });
        drawn.0.set(lines());
        rsx! { "{lines}" }
    }

    /// The end of the logs is where the new lines are: scrolled before they are drawn, the
    /// pane stays above them until the next one.
    #[test]
    fn the_logs_scroll_once_their_new_lines_are_drawn() {
        let drawn = Drawn::default();
        let mut dom = VirtualDom::new(grows).with_root_context(drawn.clone());
        dom.rebuild_in_place();
        settle(&mut dom);
        assert_eq!(drawn.1.get(), Some(5));
    }

    /// An element of the page that says it takes the focus. The page answers where it is one
    /// turn late, as the webview does.
    struct Focusable(&'static str, Rc<RefCell<Vec<&'static str>>>);

    impl RenderedElementBacking for Focusable {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn get_client_rect(&self) -> Pin<Box<dyn Future<Output = MountedResult<PixelsRect>>>> {
            let mut asked = false;
            Box::pin(std::future::poll_fn(move |cx| {
                if std::mem::replace(&mut asked, true) {
                    let size = Size2D::new(100.0, 20.0);
                    return Poll::Ready(Ok(PixelsRect::new(Point2D::zero(), size)));
                }
                cx.waker().wake_by_ref();
                Poll::Pending
            }))
        }

        fn set_focus(&self, _focus: bool) -> Pin<Box<dyn Future<Output = MountedResult<()>>>> {
            self.1.borrow_mut().push(self.0);
            Box::pin(async { Ok(()) })
        }
    }

    /// The drawer is asked for the focus, its editor comes on screen, then Escape is pressed
    /// in it when the context says so.
    fn edits() -> Element {
        let focused = use_context::<Rc<RefCell<Vec<&'static str>>>>();
        let escape = use_context::<bool>();
        use_hook(|| {
            let mut handles = Handles::new();
            let element = |name| Rc::new(MountedData::new(Focusable(name, focused.clone())));
            handles.app.set(Some(element("window")));
            handles.detail.set(Some(element("drawer")));
            focus(handles, FocusTarget::Detail);
            take_focus(handles, element("editor"));
            if escape {
                focus(handles, FocusTarget::Detail);
            }
        });
        rsx! {}
    }

    /// A menu closes and gives the focus back to the list, and the field of what it opened
    /// comes on screen.
    fn opens() -> Element {
        let focused = use_context::<Rc<RefCell<Vec<&'static str>>>>();
        use_hook(|| {
            let mut handles = Handles::new();
            let element = |name| MountedData::new(Focusable(name, focused.clone()));
            handles.app.set(Some(Rc::new(element("window"))));
            handles.table.set(Some(Rc::new(element("list"))));
            focus(handles, FocusTarget::Table);
            let field = dioxus::prelude::Event::new(Rc::new(element("field")), false);
            protected::focus_on_mount(handles, &field);
        });
        rsx! {}
    }

    /// The other cluster has no such namespace: the page comes back with the field that is
    /// there already, and the sentence that says why.
    fn asks_again() -> Element {
        let focused = use_context::<Rc<RefCell<Vec<&'static str>>>>();
        use_hook(|| {
            let mut handles = Handles::new();
            let element = |name| Some(Rc::new(MountedData::new(Focusable(name, focused.clone()))));
            handles.app.set(element("window"));
            handles.table.set(element("page"));
            handles.compare_field.set(element("field"));
            focus(handles, FocusTarget::Table);
            compare::correct(handles);
        });
        rsx! {}
    }

    /// The name to correct has the keyboard, not the page.
    #[test]
    fn a_namespace_refused_gives_the_keyboard_to_its_field() {
        let focused = Rc::new(RefCell::new(Vec::new()));
        let mut dom = VirtualDom::new(asks_again).with_root_context(focused.clone());
        dom.rebuild_in_place();
        settle(&mut dom);
        assert_eq!(focused.borrow().last(), Some(&"field"), "{focused:?}");
    }

    /// "Créer depuis un YAML…" of the palette: what is typed goes in the field, not to the
    /// list behind it.
    #[test]
    fn a_field_that_opens_has_the_focus_whenever_the_list_answers() {
        let focused = Rc::new(RefCell::new(Vec::new()));
        let mut dom = VirtualDom::new(opens).with_root_context(focused.clone());
        dom.rebuild_in_place();
        settle(&mut dom);
        assert_eq!(focused.borrow().last(), Some(&"field"), "{focused:?}");
    }

    /// A button that goes away, or that is dimmed, as it is clicked gives the focus away
    /// first: it would leave the page with it, and no key would work.
    #[test]
    fn a_button_that_goes_away_leaves_the_keyboard_to_its_page() {
        let mut ui = UiState::default();
        for effects in [
            crate::scans::read_more(),
            crate::compliance::read_more(),
            crate::sizing::read_more(),
            crate::compare::stop(),
            crate::actions::stop_forward(&mut ui, 7),
            crate::changes::show_all(&mut ui),
        ] {
            assert_eq!(
                effects.last(),
                Some(&Effect::Focus(FocusTarget::Table)),
                "{effects:?}"
            );
        }
    }

    #[test]
    fn the_last_one_asked_for_has_the_focus() {
        for (escape, last) in [(false, "editor"), (true, "drawer")] {
            let focused = Rc::new(RefCell::new(Vec::new()));
            let mut dom = VirtualDom::new(edits)
                .with_root_context(focused.clone())
                .with_root_context(escape);
            dom.rebuild_in_place();
            settle(&mut dom);
            assert_eq!(focused.borrow().last(), Some(&last), "{focused:?}");
        }
    }

    /// Each page that has a button to read it again, `reading` or read: the class of the button.
    fn pages_read_again(reading: bool) -> Vec<(&'static str, crate::source::Fixture, UiState)> {
        use crate::fixture::{access, compare, compliance, scans, sizing, talk, upgrade};
        let mut who = access::who_report();
        who.reading = reading;
        let mut talks = talk::allowed();
        talks.reading = reading;
        let talk_ui = talk::ui_of(&talks);
        let mut sides = compare::report();
        sides.reading = reading;
        let mut before = upgrade::report(upgrade::answer());
        before.reading = reading;
        let mut of_a_pod = scans::workload_scans();
        of_a_pod.reading = reading;
        let (images, rules, sizes) = if reading {
            (
                scans::reading_report(),
                compliance::reading_report(),
                sizing::reading_report(),
            )
        } else {
            (scans::report(), compliance::report(), sizing::report())
        };
        vec![
            (
                "rgt-again",
                access::access_fixture(who),
                access::access_ui(),
            ),
            ("rgt-again", talk::talk_fixture(talks), talk_ui),
            (
                "cmp-again",
                compare::compare_fixture(Some(sides)),
                compare::compare_ui(),
            ),
            (
                "rsz-again",
                sizing::sizing_fixture(sizes),
                sizing::sizing_ui(),
            ),
            ("scn-again", scans::scans_fixture(images), scans::scans_ui()),
            (
                "scn-again",
                compliance::compliance_fixture(rules),
                compliance::compliance_ui(),
            ),
            (
                "upg-again",
                upgrade::upgrade_fixture(Some(before)),
                upgrade::upgrade_ui(),
            ),
            (
                "scn-again",
                scans::tab_fixture(Some(of_a_pod)),
                scans::tab_ui(),
            ),
        ]
    }

    /// A window on fixed data, and what it sends.
    struct Window {
        dom: VirtualDom,
        app: AppContext,
        held: std::sync::Arc<crate::source::Fixture>,
        /// The controls first drawn `aria-disabled`.
        dimmed: Vec<ElementId>,
    }

    impl Window {
        fn open(fixture: crate::source::Fixture, initial: UiState) -> Window {
            let held = std::sync::Arc::new(fixture);
            let app = AppContext {
                source: Source::Fixture(std::sync::Arc::clone(&held)),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial,
                downloads: Some(std::path::PathBuf::from("/Users/kd/Downloads")),
            };
            let mut dom = VirtualDom::new(App).with_root_context(app.clone());
            let drawn = dom.rebuild_to_vec().edits.into_iter();
            let dimmed = drawn.filter_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "aria-disabled",
                    value: AttributeValue::Text(value),
                    id,
                    ..
                } if value == "true" => Some(id),
                _ => None,
            });
            Window {
                dimmed: dimmed.collect(),
                dom,
                app,
                held,
            }
        }

        /// Clicks on `element` as the webview does.
        fn click(&mut self, element: ElementId) {
            use dioxus::html::{SerializedHtmlEventConverter, SerializedMouseData};
            dioxus::html::set_event_converter(Box::new(SerializedHtmlEventConverter));
            let data = PlatformEventData::new(Box::new(SerializedMouseData::default()));
            let data: Rc<dyn std::any::Any> = Rc::new(data);
            self.dom
                .runtime()
                .handle_event("click", dioxus::core::Event::new(data, true), element);
            self.dom.process_events();
        }

        /// Acts on the window as its handlers do, with the view of this moment; returns what
        /// that sent, and the code of the reason it showed.
        fn act(&mut self, action: impl FnOnce(&View)) -> (Vec<Command>, Option<Code>) {
            let state: Signal<UiState> = self.dom.in_scope(ScopeId::APP, consume_context);
            let data: Signal<HostData> = self.dom.in_scope(ScopeId::APP, consume_context);
            let before = self.held.sent_commands().len();
            self.dom.in_scope(ScopeId::APP, || {
                let view = View {
                    frame: self.app.source.frame(),
                    ui: state.peek().clone(),
                    data: data.peek().clone(),
                    host_data: data,
                    app: self.app.clone(),
                    state,
                    handles: Handles::new(),
                    wash: Rc::new(RefCell::new(WashTracker::default())),
                };
                action(&view);
            });
            let sent = self.held.sent_commands().split_off(before);
            let said = match data.peek().protected.shown_toast() {
                Some(crate::protected::Toast::Reason { code, .. }) => Some(*code),
                _ => None,
            };
            (sent.into_iter().map(|(_, command)| command).collect(), said)
        }
    }

    /// The tag of the button of class `class` in `html`.
    fn tag_of<'a>(html: &'a str, class: &str) -> &'a str {
        let at = html
            .find(&format!("class=\"{class}\""))
            .unwrap_or_else(|| panic!("no {class}"));
        &html[at..at + html[at..].find('>').expect("its end")]
    }

    /// Offline nothing is read again: the button and `r` say so, and both are back with the
    /// network.
    #[test]
    fn offline_a_page_is_not_read_again_and_says_why() {
        for offline in [false, true] {
            for (index, (class, mut fixture, ui)) in pages_read_again(false).into_iter().enumerate()
            {
                fixture.status.connection = crate::fixture::healthy_connection();
                fixture.status.connection.unreachable = offline;
                let page = format!("{class} {index}, offline: {offline}");
                let mut window = Window::open(fixture, ui);
                let html = dioxus_ssr::render(&window.dom);
                let tag = tag_of(&html, class);
                assert_eq!(tag.contains("aria-disabled=\"true\""), offline, "{page}");
                assert_eq!(tag.contains("title=\"Hors ligne"), offline, "{page}: {tag}");
                assert!(!tag.contains(" disabled"), "{page}: {tag}");
                let (sent, said) = window.act(|view| {
                    assert!(key_down(view, &KeyInput::char("r")), "{page}");
                });
                let read = sent.iter().any(Command::reads_again);
                assert_eq!(read, !offline, "{page}: {sent:?}");
                let reason = offline.then_some(Code::ProtectedOffline);
                assert_eq!(said, reason, "{page}");
            }
        }
    }

    /// The Pod of a Files tab: there, out of reach, or gone from the cluster.
    const REACHES: [Option<(Code, &str)>; 3] = [
        None,
        Some((Code::ProtectedOffline, "Hors ligne")),
        Some((Code::ProtectedObjectGone, "Cet objet n&#39;existe plus")),
    ];

    /// A Pod with its detail open that nothing reaches for `why`.
    fn out_of_reach(why: Option<Code>) -> crate::source::Fixture {
        let detail = crate::fixture::pod_detail();
        let pod = detail.key.clone();
        let mut fixture = crate::protected::fixture::live_fixture(detail);
        fixture.status.connection.unreachable = why == Some(Code::ProtectedOffline);
        fixture.data.protected.gone = (why == Some(Code::ProtectedObjectGone)).then_some(pod);
        fixture
    }

    /// Offline, or once the Pod is gone, the folder on screen stays: its button and `r` say why
    /// it is not read again.
    #[test]
    fn offline_a_folder_is_not_read_again_and_says_why() {
        for why in REACHES {
            let away = why.is_some();
            let fixture = out_of_reach(why.map(|(code, _)| code));
            let ui = crate::pod_files::tests::reading("/srv");
            let shown = ui
                .detail
                .as_ref()
                .and_then(|detail| detail.files.shown.clone());
            let files = fixture.files.clone();
            files.draw_folder(shown.clone().expect("a folder"));
            let mut window = Window::open(fixture, ui);
            let html = dioxus_ssr::render(&window.dom);
            let at = html
                .find("aria-label=\"Relire le dossier\"")
                .expect("its button");
            let start = html[..at].rfind("<button").expect("its tag");
            let tag = &html[start..start + html[start..].find('>').expect("its end")];
            dimmed_for(tag, why.map(|(_, reason)| reason));
            let (_, said) = window.act(|view| {
                assert!(key_down(view, &KeyInput::char("r")));
            });
            assert_eq!(files.folder() == shown, away, "what was read stays");
            assert_eq!(said, why.map(|(code, _)| code));
        }
    }

    /// The tag of the last button of `html` that says `label`.
    fn button_of<'a>(html: &'a str, label: &str) -> &'a str {
        let at = html
            .rfind(&format!("{label}<"))
            .or_else(|| html.rfind(&format!("aria-label=\"{label}\"")))
            .unwrap_or_else(|| panic!("no {label}"));
        let start = html[..at].rfind("<button").expect("its tag");
        &html[start..start + html[start..].find('>').expect("its end")]
    }

    /// Asserts that `tag` is dimmed offline, with the reason, and that it keeps the focus.
    fn dimmed_offline(tag: &str, offline: bool) {
        dimmed_for(tag, offline.then_some("Hors ligne"));
    }

    /// Asserts that `tag` is dimmed with `reason`, or not dimmed, and that it keeps the focus.
    fn dimmed_for(tag: &str, reason: Option<&str>) {
        let dimmed = tag.contains("aria-disabled=\"true\"");
        assert_eq!(dimmed, reason.is_some(), "{tag}");
        for (_, known) in REACHES.into_iter().flatten() {
            let says = tag.contains(&format!("title=\"{known}"));
            assert_eq!(says, reason == Some(known), "{tag}");
        }
        assert!(!tag.contains(" disabled"), "{tag}");
    }

    /// The form of an exception, complete, over its rule.
    fn exception_form() -> (crate::source::Fixture, UiState) {
        use crate::compliance::order::{ExceptDialog, PolicyDialog};
        use crate::fixture::compliance::{REQUESTS, report, rule_fixture, rule_ui};
        let old = kd_api::compliance::PolicyFamily::KyvernoOld;
        let report = report();
        let of = |rule: &&kd_api::compliance::PolicyRule| rule.key.name == REQUESTS;
        let mut form = ExceptDialog::new(report.rules.iter().find(of).expect("the rule"), None);
        form.namespace = "checkout".to_string();
        form.reason = "Until March".to_string();
        let mut ui = rule_ui(old, REQUESTS);
        ui.protected.policy = Some(Box::new(PolicyDialog::Except(Box::new(form))));
        (rule_fixture(report, old, REQUESTS), ui)
    }

    /// The dialog of a port-forward, its ports filled.
    fn forward_dialog() -> (crate::source::Fixture, UiState) {
        use kd_api::port_forward::{ForwardKind, ForwardRequest};
        let request = ForwardRequest {
            request: 1,
            context: "prod".to_string(),
            identity: "sam".to_string(),
            object: ObjectKey::namespaced(kd_api::Kind::Pod, "payments", "api-0"),
            kind: ForwardKind::Pod,
            ports: Vec::new(),
            remote_port: Some(80),
            local_port: None,
            free_local: 8080,
        };
        let mut ui = UiState::default();
        ui.port_forward.fields = Some(crate::port_forward::fields_for(&request));
        let mut fixture = crate::fixture::screen_two();
        fixture.data.port_forward.dialog = Some(Box::new(request));
        (fixture, ui)
    }

    /// Offline no step of an action is sent: the button of its form says why, Enter does
    /// nothing, and what was typed is there when the network is back.
    #[test]
    fn offline_the_next_step_of_an_action_waits_and_keeps_what_was_typed() {
        type Step = (
            &'static str,
            fn() -> (crate::source::Fixture, UiState),
            fn(&View),
            fn(&UiState) -> bool,
        );
        let steps: [Step; 4] = [
            (
                "Continuer…",
                || {
                    let (fixture, mut ui) = crate::fixture::group::deployments();
                    ui.protected.scale = Some(crate::protected::ScaleDialog {
                        object: ObjectKey::namespaced(kd_api::Kind::Pod, "payments", "api"),
                        value: "5".to_string(),
                        current: Some(3),
                        typed: true,
                    });
                    (fixture, ui)
                },
                protected::submit_scale,
                |ui| ui.protected.scale.is_some(),
            ),
            (
                "Continuer…",
                || {
                    let (fixture, mut ui) = crate::fixture::group::deployments();
                    ui.protected.group.scale = Some(crate::group::GroupScale {
                        table: TableId::Resources,
                        value: "5".to_string(),
                    });
                    (fixture, ui)
                },
                protected::submit_scale,
                |ui| ui.protected.group.scale.is_some(),
            ),
            (
                "Continuer…",
                exception_form,
                compliance_orders::submit,
                |ui| ui.protected.policy.is_some(),
            ),
            ("Démarrer", forward_dialog, port_forward::start, |ui| {
                let fields = ui.port_forward.fields.as_ref();
                !fields.expect("the ports").sent
            }),
        ];
        for offline in [false, true] {
            for (label, page, submit, waits) in steps {
                let (mut fixture, ui) = page();
                fixture.status.connection = crate::fixture::healthy_connection();
                fixture.status.connection.unreachable = offline;
                let mut window = Window::open(fixture, ui);
                let html = dioxus_ssr::render(&window.dom);
                dimmed_offline(button_of(&html, label), offline);
                let mut kept = false;
                let (sent, _) = window.act(|view| {
                    submit(view);
                    kept = waits(&view.state.peek());
                });
                assert_eq!(sent.is_empty(), offline, "{label}: {sent:?}");
                assert_eq!(kept, offline, "{label}");
            }
        }
    }

    /// The first step of an action says why too, wherever its button is.
    #[test]
    fn offline_the_first_step_of_an_action_says_why() {
        use kd_api::port_forward::{ForwardKind, ForwardState, PortForward};
        type Step = (&'static str, fn() -> (crate::source::Fixture, UiState));
        let steps: [Step; 4] = [
            ("Relancer…", || {
                let mut fixture = crate::fixture::screen_two();
                fixture.status.forwards = vec![PortForward {
                    id: 1,
                    object: ObjectKey::namespaced(kd_api::Kind::Pod, "payments", "api-0"),
                    kind: ForwardKind::Pod,
                    local_port: 9090,
                    remote_port: 9090,
                    state: ForwardState::Failed {
                        code: Code::PortForwardLostConnection,
                        params: kd_api::Params::new(),
                        stderr: Vec::new(),
                        retried_for: None,
                    },
                }];
                let mut ui = UiState::default();
                ui.show_screen(Screen::PortForwards);
                ui.port_forward.open = Some(1);
                (fixture, ui)
            }),
            ("Bloquer…", || {
                let (fixture, mut ui) = exception_form();
                ui.protected.policy = None;
                ui.detail.as_mut().expect("the rule").mode_menu = true;
                (fixture, ui)
            }),
            ("Exception…", || {
                let (fixture, mut ui) = exception_form();
                ui.protected.policy = None;
                (fixture, ui)
            }),
            ("Retirer…", || {
                let (fixture, mut ui) = exception_form();
                ui.protected.policy = None;
                (fixture, ui)
            }),
        ];
        for offline in [false, true] {
            for (label, page) in steps {
                let (mut fixture, ui) = page();
                fixture.status.connection = crate::fixture::healthy_connection();
                fixture.status.connection.unreachable = offline;
                let window = Window::open(fixture, ui);
                let html = dioxus_ssr::render(&window.dom);
                dimmed_offline(button_of(&html, label), offline);
            }
        }
    }

    /// "Réessayer" of a YAML, of a log and of the Events asks once, leaves the keyboard to the
    /// detail, as it goes away with what it read again, and says why not offline.
    #[test]
    fn what_failed_is_read_again_by_its_button() {
        use crate::fixture::{detail_fixture, detail_pod, detail_ui, pod_detail, with_logs};
        use kd_api::detail::{DetailTab, EventsRead, LogState};
        type Page = (
            DetailTab,
            fn(&mut UiState) -> Vec<Effect>,
            fn(&Command) -> bool,
        );
        let pages: [Page; 3] = [
            (
                DetailTab::Yaml,
                crate::keys::retry_yaml,
                |sent| matches!(sent, Command::RequestYaml { key } if *key == detail_pod()),
            ),
            (DetailTab::Logs, crate::keys::resume_logs, |sent| {
                *sent == Command::ResumeLogs
            }),
            (
                DetailTab::Events,
                crate::keys::retry_events,
                |sent| matches!(sent, Command::OpenDetail { key } if *key == detail_pod()),
            ),
        ];
        for offline in [false, true] {
            for (tab, again, asks) in pages {
                let (code, params) = (Code::ReadFailed, kd_api::Params::new());
                let mut detail = pod_detail();
                detail.events_read = EventsRead::Failed { code };
                let mut fixture = detail_fixture(detail);
                fixture.status.connection = crate::fixture::healthy_connection();
                fixture.status.connection.unreachable = offline;
                with_logs(
                    &fixture,
                    LogState::Failed {
                        code,
                        params: params.clone(),
                    },
                    Vec::new(),
                );
                let key = detail_pod();
                let failed = crate::source::YamlAnswer::Failed { key, code, params };
                fixture.data.yaml = Some(std::sync::Arc::new(failed));
                let mut window = Window::open(fixture, detail_ui(detail_pod(), tab));
                let html = dioxus_ssr::render(&window.dom);
                dimmed_offline(button_of(&html, "Réessayer"), offline);
                let mut effects = Vec::new();
                let (sent, _) = window.act(|view| {
                    view.update(|ui| {
                        effects = again(ui);
                        effects.clone()
                    });
                });
                let asked = sent.iter().filter(|command| asks(command)).count();
                assert_eq!(asked, 1, "{sent:?}");
                assert!(
                    matches!(effects.last(), Some(Effect::Focus(_))),
                    "{effects:?}"
                );
            }
        }
    }

    /// The pages with a button that starts an action, and its label.
    fn pages_with_an_action() -> Vec<(&'static str, crate::source::Fixture, UiState)> {
        use crate::edit::EditUi;
        use crate::fixture::{argo, argo_rollout, deletion, detail_pod, detail_ui, helm_change};
        use crate::fixture::{pod_chain_ui, pod_detail, resource_detail, s1_pod_chain};
        use crate::fixture::{screen_two, screen_two_with_chain, sizing};
        use crate::protected::fixture::{application, deployment, live_fixture};
        use kd_api::detail::{DetailSummary, DetailTab, PortView};
        use kd_api::edit::EditDraft;
        use kd_api::port_forward::{ForwardKind, SavedForward, SavedTarget};
        use std::sync::Arc;

        let pod = |tab| (live_fixture(pod_detail()), detail_ui(detail_pod(), tab));
        let mut pages = Vec::new();
        for label in ["Shell", "Éditer", "Supprimer…"] {
            let (fixture, ui) = pod(DetailTab::Overview);
            pages.push((label, fixture, ui));
        }

        // What the line of the actions has no room for.
        let (fixture, mut ui) = pod(DetailTab::Overview);
        ui.window.width = 900.0;
        ui.detail.as_mut().expect("the Pod").menu = true;
        pages.push(("Redirection de port…", fixture, ui));

        let text = "kind: Pod\n";
        for (label, edits) in [("Éditer", false), ("Vérifier…", true)] {
            let (mut fixture, mut ui) = pod(DetailTab::Yaml);
            fixture.data.yaml = Some(Arc::new(crate::source::YamlAnswer::Ready {
                key: detail_pod(),
                text: kd_api::YamlText::new(text.to_string()),
                metadata_only: false,
            }));
            let detail = ui.detail.as_mut().expect("the Pod");
            detail.yaml_requested = true;
            detail.edit = edits.then(|| EditUi {
                base: Some(Arc::new(kd_api::YamlText::new(text.to_string()))),
                draft: Arc::new(EditDraft::new(format!("{text}spec: {{}}\n"))),
                ..EditUi::default()
            });
            pages.push((label, fixture, ui));
        }

        let mut ui = UiState::default();
        ui.protected.create = Some(crate::create::CreateUi {
            draft: EditDraft::new(text.to_string()).into(),
            ..crate::create::CreateUi::default()
        });
        pages.push(("Vérifier…", live_fixture(pod_detail()), ui));

        let mut fixture = screen_two();
        fixture.kinds = Arc::new(kd_api::resources::KindList {
            discovered_at: Some(fixture.now),
            ..(*fixture.kinds).clone()
        });
        fixture.status.saved_forwards = vec![SavedForward {
            target: SavedTarget {
                object: ObjectKey::namespaced(kd_api::Kind::Pod, "payments", "api-0"),
                remote_port: 80,
            },
            kind: ForwardKind::Pod,
            local_port: 8080,
            pinned: false,
            gone: false,
        }];
        let mut ui = UiState::default();
        ui.show_screen(Screen::PortForwards);
        pages.push(("Démarrer…", fixture, ui));

        let key = ObjectKey::namespaced(
            kd_api::Kind::Resource(kd_api::resources::ResourceId::of("", "services")),
            "payments",
            "api",
        );
        let mut detail = resource_detail(key.clone(), Vec::new(), None);
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            summary.ports = vec![PortView {
                name: None,
                port: 80,
                target_port: None,
                protocol: "TCP".to_string(),
                node_port: None,
                container: None,
            }];
        }
        let ui = detail_ui(key, DetailTab::Overview);
        pages.push(("Rediriger…", live_fixture(detail), ui));

        let mut ui = UiState::default();
        let fixture = screen_two();
        let row = fixture.pods.rows.first().expect("a Pod").key.clone();
        ui.row_menu = Some(crate::row_menu::RowMenu::new(
            row,
            kd_api::view::TableId::Pods,
        ));
        pages.push(("Supprimer…", fixture, ui));

        let chain = s1_pod_chain();
        let mut ui = pod_chain_ui(&chain.start);
        ui.detail.as_mut().expect("the Pod").why_menu = true;
        pages.push(("Ouvrir un shell", screen_two_with_chain(chain), ui));

        let kept = deletion::application_held();
        let mut detail = resource_detail(kept.object.clone(), Vec::new(), None);
        detail.metadata.deleting_at = Some(kept.due_at);
        let mut fixture = live_fixture(detail);
        deletion::serve(&mut fixture);
        let mut ui = detail_ui(kept.object.clone(), DetailTab::Why);
        ui.detail.as_mut().expect("the Application").leaving = true;
        ui.why.toggle_leads(&kept.object);
        fixture.data.deletion = Some(deletion::data(kept));
        pages.push(("Retirer ce finalizer…", fixture, ui));

        let mut ui = detail_ui(application(), DetailTab::History);
        ui.detail.as_mut().expect("the Application").argo.version = Some(12);
        let fixture = argo::fixture(argo::depth());
        pages.push(("Revenir à cette version…", fixture, ui));

        let ui = detail_ui(argo_rollout::rollout(), DetailTab::Overview);
        let fixture = argo_rollout::fixture(argo_rollout::aborted(), None);
        pages.push(("Réessayer…", fixture, ui));

        let old = kd_api::rollout::RolloutRevision {
            revision: 2,
            changes: vec![kd_api::edit::EditChange {
                path: "spec.replicas".to_string(),
                kind: kd_api::edit::EditChangeKind::Changed,
                before: Some("3".to_string()),
                after: Some("2".to_string()),
                masked: false,
            }],
            ..kd_api::rollout::RolloutRevision::default()
        };
        let mut placed = old.clone();
        (placed.revision, placed.current) = (3, true);
        let mut fixture = live_fixture(resource_detail(deployment(), Vec::new(), None));
        crate::rollout::apply(
            &mut fixture.data.rollout,
            kd_api::Event::RolloutUpdated {
                deployment: deployment(),
                state: kd_api::rollout::RolloutState::Read {
                    history: kd_api::rollout::RolloutHistory {
                        revisions: vec![placed, old],
                        ..kd_api::rollout::RolloutHistory::default()
                    },
                },
            },
        );
        let ui = detail_ui(deployment(), DetailTab::Overview);
        pages.push(("Revenir à cette version…", fixture, ui));

        let step =
            kd_api::helm_change::ChangeStep::Reviewed(Arc::new(helm_change::upgrade_review()));
        let (fixture, ui) = helm_change::page(helm_change::upgrade(step), |_| {});
        let program = kd_api::helm_change::HelmProgram::Found;
        fixture.releases.draw_program(program);
        pages.push(("Mettre à jour…", fixture, ui));

        let ui = sizing::opened_ui("checkout-api");
        let fixture = sizing::sizing_fixture(sizing::opened("checkout-api"));
        pages.push(("Éditer…", fixture, ui));
        pages
    }

    /// The button of an action that cannot run is dimmed and keeps the focus, wherever it is, and
    /// a click on what is dimmed does nothing.
    #[test]
    fn the_button_of_an_action_that_cannot_run_keeps_the_focus_and_does_nothing() {
        for blocked in [false, true] {
            for (label, mut fixture, ui) in pages_with_an_action() {
                let connection = &mut fixture.status.connection;
                *connection = crate::fixture::healthy_connection();
                if blocked {
                    connection.unreachable = true;
                    connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
                }
                let mut window = Window::open(fixture, ui);
                let html = dioxus_ssr::render(&window.dom);
                let tag = button_of(&html, label);
                let dimmed = tag.contains("aria-disabled=\"true\"");
                assert_eq!(dimmed, blocked, "{label}: {tag}");
                assert!(!tag.contains(" disabled"), "{label}: {tag}");
                let state: Signal<UiState> = window.dom.in_scope(ScopeId::APP, consume_context);
                let before = state.peek().clone();
                let sent = window.held.sent_commands().len();
                for element in std::mem::take(&mut window.dimmed) {
                    window.click(element);
                }
                assert_eq!(window.held.sent_commands().len(), sent, "{label}");
                assert!(
                    *state.peek() == before,
                    "{label}: a click changed the window"
                );
            }
        }
    }

    /// Offline, or from a Pod that is gone, nothing is copied: the buttons of the Files tab say
    /// why, and so does ⌘S.
    #[test]
    fn offline_no_file_is_copied_and_the_buttons_say_why() {
        for why in REACHES {
            let fixture = out_of_reach(why.map(|(code, _)| code));
            let ui = crate::pod_files::tests::reading("/srv");
            let shown = ui
                .detail
                .as_ref()
                .and_then(|detail| detail.files.shown.clone());
            let files = fixture.files.clone();
            files.draw_folder(shown.expect("a folder"));
            let mut window = Window::open(fixture, ui);
            let html = dioxus_ssr::render(&window.dom);
            for label in [
                "Télécharger le dossier",
                "Envoyer un fichier…",
                "Télécharger app.log",
            ] {
                dimmed_for(button_of(&html, label), why.map(|(_, reason)| reason));
            }
            let (_, said) = window.act(|view| {
                view.update(|ui| {
                    ui.detail.as_mut().expect("a detail").files.cursor = 2;
                    Vec::new()
                });
                let save = KeyInput {
                    command: true,
                    ..KeyInput::char("s")
                };
                assert!(key_down(view, &save));
            });
            assert_eq!(files.copy().is_some(), why.is_none());
            assert_eq!(said, why.map(|(code, _)| code));
        }
    }

    /// The action of an open popup is not sent while the network is away.
    #[test]
    fn a_popup_sends_nothing_while_the_network_is_away() {
        use crate::protected::fixture::{live_fixture, popup_open, restart_confirmation};
        for lost in [false, true] {
            let mut fixture = live_fixture(crate::fixture::pod_detail());
            fixture.status.connection.unreachable = lost;
            fixture.data.protected.confirmation = Some(Box::new(restart_confirmation(8)));
            let mut window = Window::open(fixture, popup_open(UiState::default(), 8));
            let mut sent = false;
            let (commands, _) = window.act(|view| {
                protected::press(view);
                sent = view.state.peek().protected.popup.sent;
            });
            let expected = Command::ConfirmProtectedAction { request: 8 };
            assert_eq!(commands.contains(&expected), !lost);
            assert_eq!(sent, !lost, "it can be pressed once the network is back");
        }
    }

    /// The button that reads a page again is dimmed while it reads, and keeps the focus: a
    /// button that is disabled gives it to the page, where no key works.
    #[test]
    fn the_button_that_reads_a_page_again_is_never_disabled() {
        for (class, fixture, initial) in pages_read_again(true) {
            let mut dom = VirtualDom::new(App).with_root_context(AppContext {
                source: Source::fixture(fixture),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial,
                downloads: None,
            });
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            let tag = tag_of(&html, class);
            assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
            assert!(!tag.contains(" disabled"), "{tag}");
        }
    }
}
