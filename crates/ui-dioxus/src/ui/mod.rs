//! The Dioxus components.
//!
//! [`App`] is the only component with hooks. It holds the UI state in a signal, takes one
//! [`Frame`] from the [`Source`] per render, and calls plain render functions, one module
//! per part of the window (sidebar and its foot, main bar, the Issues screen [`issues`]
//! and its pane, Pods screen, ESO view, the shared "Why?" [`why`], context picker), plus the banner slot, the dialogs of live mode, the command
//! palette ([`palette`], ⌘K), the shortcuts sheet ([`shortcuts`], `?`), and the
//! assistant panel ([`assistant`], ⌘J) with its settings dialog
//! ([`assistant_settings`]).
//!
//! # The window (Triage)
//!
//! The sidebar on the window background, full height (the traffic lights in its top
//! 44 px); the main panel inset by 8 px at the top, right and bottom, its main bar
//! ([`mainbar`], with the saved views of a list, [`lists`]) on top, then the one banner
//! slot (rule L6), then the screen with the peek pane of its selected row docked on its
//! right from 1 280 px (or a drawer over it, [`peek`]).
//!
//! # Focus
//!
//! The keys of the window are read by one `onkeydown` on `.app`: they work only while
//! the DOM focus is inside it. Every focus move ([`Effect::Focus`]) checks that its
//! element is still in the page; when it is gone (or never mounted), the focus goes to
//! `.app` itself, never to `<body>`. An overlay that goes away (the palette, the sheet,
//! a menu, the peek, a dialog) gives the focus back to its region the same way.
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

pub mod argo;
pub mod assistant;
pub mod assistant_settings;
pub mod banner;
pub mod cause;
pub mod cert_manager;
pub mod charts;
pub mod detail;
pub mod diagnostic;
pub mod dialogs;
pub mod eso;
pub mod eso_history;
pub mod foot;
pub mod icons;
pub mod issues;
pub mod kinds;
pub mod lists;
pub mod logs_tab;
pub mod mainbar;
pub mod overview;
pub mod palette;
pub mod peek;
pub mod picker;
pub mod port_forward;
pub mod protected;
pub mod secret_values;
pub mod shortcuts;
pub mod sidebar;
pub mod tables;
pub mod why;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;
use kd_api::Params;
use kd_api::view::TableId;
use kd_catalog::Catalog;

use crate::chain::{ChainFocus, nearest_scroll_top, why_clear_area};
use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, close_picker, handle_key};
use crate::live::{
    ContextChoice, ModalKey, approval_to_show, choose_context, context_named, modal, modal_key,
};
use crate::source::{Frame, HostData, Source};
use crate::state::{Region, Screen, SidebarStop, UiState, WindowSize};
use crate::table::reveal_scroll_top;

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
    /// peek is open): the last value sent.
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
    /// The peek pane (its focus target, also in its chain view).
    pub chain: Signal<Option<Rc<MountedData>>>,
    /// The scrolled area of the chain view of the peek.
    pub chain_scroll: Signal<Option<Rc<MountedData>>>,
    /// The mounted lines of the chain panel the keyboard can focus, to scroll them into
    /// view (rule R3). A line mounted again replaces its entry.
    pub chain_items: CopyValue<HashMap<ChainFocus, Rc<MountedData>>>,
    /// The detail view (its focus target).
    pub detail: Signal<Option<Rc<MountedData>>>,
    /// The scrolled area of the log lines.
    pub log_scroll: Signal<Option<Rc<MountedData>>>,
    /// The search field of the logs.
    pub log_search: Signal<Option<Rc<MountedData>>>,
    /// The mounted rows and group headers of the Issues screen by their key, to scroll
    /// the keyboard cursor into view. A row mounted again replaces its entry.
    pub issue_rows: CopyValue<HashMap<String, Rc<MountedData>>>,
    /// The scroll offset of the Issues screen, kept while it is not mounted (a detail,
    /// another screen): it scrolls back there when it is drawn again (not reactive).
    pub issues_scroll: CopyValue<f64>,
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
    /// The shortcuts sheet.
    pub sheet: Signal<Option<Rc<MountedData>>>,
    /// The buttons of the open popover of a port-forward by position (0: "Copier
    /// l'URL"), for Tab to move between them. A button mounted again replaces its
    /// entry; the entries past the last button are never looked up.
    pub forward_popover: CopyValue<HashMap<usize, Rc<MountedData>>>,
    /// The two buttons of the confirmation popup of a protected action, for Tab to move
    /// between them. A button mounted again replaces its entry.
    pub popup_buttons: CopyValue<HashMap<crate::protected::ConfirmButton, Rc<MountedData>>>,
    /// The wanted widths of the columns of the lists, kept across renders so that they
    /// only grow while a list scrolls (written while a list renders: not reactive).
    pub columns: CopyValue<crate::table::ColumnMemory>,
    /// The composer of the assistant panel ("Configurer…" while the assistant is not
    /// set up: the panel's first control).
    pub composer: Signal<Option<Rc<MountedData>>>,
    /// The scrolled conversation of the assistant panel.
    pub assistant_list: Signal<Option<Rc<MountedData>>>,
    /// The items of the open "⋯" menu of the sidebar foot by position, for the arrows
    /// to move between them. An item mounted again replaces its entry.
    pub more_items: CopyValue<HashMap<usize, Rc<MountedData>>>,
    /// The position of the item of the "⋯" menu that has the focus.
    pub more_index: CopyValue<usize>,
}

/// Remembers a mounted line of the chain panel that the keyboard can focus.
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
            log_search: Signal::new(None),
            issue_rows: CopyValue::new(HashMap::new()),
            issues_scroll: CopyValue::new(0.0),
            language_button: Signal::new(None),
            more_button: Signal::new(None),
            palette_input: Signal::new(None),
            palette_list: Signal::new(None),
            palette_rows: CopyValue::new(HashMap::new()),
            sheet: Signal::new(None),
            forward_popover: CopyValue::new(HashMap::new()),
            popup_buttons: CopyValue::new(HashMap::new()),
            columns: CopyValue::new(crate::table::ColumnMemory::default()),
            composer: Signal::new(None),
            assistant_list: Signal::new(None),
            more_items: CopyValue::new(HashMap::new()),
            more_index: CopyValue::new(0),
        }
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
            FocusTarget::LanguageButton => self.language_button,
            FocusTarget::MoreButton => self.more_button,
            FocusTarget::PaletteInput => self.palette_input,
            FocusTarget::Sheet => self.sheet,
            FocusTarget::Composer => self.composer,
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

    /// Changes the UI state with `change`, then runs the effects it returns.
    pub fn update(&self, change: impl FnOnce(&mut UiState) -> Vec<Effect>) {
        let mut state = self.state;
        let mut next = state.peek().clone();
        let mut effects = change(&mut next);
        refocus_after_overlay(&state.peek(), &next, &mut effects);
        if next != *state.peek() {
            state.set(next);
        }
        run_effects(effects, self);
        after_peek(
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
        protected::after_change(
            &self.app.source,
            &mut self.state.clone(),
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_overview(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        subscribe_issues(
            &self.app.source,
            &self.state,
            &mut self.host_data.clone(),
            &self.frame,
        );
        let shown = resolve_show_pending(&mut self.state.clone(), &self.frame);
        run_effects(shown, self);
    }
}

/// The overlays that hold the focus while they are open: the palette, the sheet, the
/// menus of the sidebar foot, of the peek and of the detail, the diagnostic preview,
/// the context picker, the dialogs of live mode and of the protected actions, the
/// popover of a port-forward, the peek itself, the assistant panel and its settings
/// dialog.
fn overlays(ui: &UiState) -> [bool; 14] {
    [
        ui.palette.open,
        ui.shortcuts_open,
        ui.language_menu.open,
        ui.more_menu,
        ui.diagnostic.is_some(),
        ui.picker.open,
        ui.live.confirm_switch.is_some(),
        ui.protected.chooser.is_some(),
        ui.port_forward.popover.is_some(),
        ui.peek_visible(),
        ui.peek.menu,
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.menu || detail.why_menu),
        ui.assistant.open,
        ui.assistant.settings.is_some(),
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
    // The settings dialog of the assistant gives the focus to its first empty field.
    let moves = effects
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

/// After a change: the peek asks the core for the detail of its object when it needs
/// it ([`crate::peek::detail_due`]: a row of the Pods or External Secrets list, built
/// from the core's state, never a request to the cluster), and the host keeps the index of the palette
/// up to date while the palette or the peek is open (the names the peek links).
pub fn after_peek(source: &Source, state: &mut Signal<UiState>, frame: &Frame, handles: Handles) {
    let mut next = state.peek().clone();
    let table = next.active_table();
    let published = match table {
        TableId::Pods => frame.pods.selected.as_ref(),
        TableId::ExternalSecrets => frame.external_secrets.selected.as_ref(),
        TableId::Resources => frame.kind_view.table.selected.as_ref(),
    };
    let object = crate::peek::object(&next, table, published);
    let command = crate::peek::detail_due(&mut next, table, object.as_ref());
    // The detail keeps it wanted too: its related column, its meta line and the links of
    // its messages read the states of what the host holds (memory only).
    // The issue pane links nothing: it never keeps the index.
    let peek = next.peek_visible() && next.screen != Screen::Issues;
    let wanted = next.palette.open || peek || next.detail.is_some();
    if next != *state.peek() {
        state.set(next);
    }
    if let Some(command) = command {
        // A stopped host shows in the sidebar foot.
        let _ = source.send(frame.generation_for(table), command);
    }
    let mut index_wanted = handles.index_wanted;
    if *index_wanted.peek() != wanted {
        index_wanted.set(wanted);
        source.want_palette(wanted);
    }
}

/// Selects the row of a pending "Voir dans la liste" of the palette once the list
/// shown holds it ([`crate::palette::resolve_show_pending`]); returns its effects.
pub fn resolve_show_pending(state: &mut Signal<UiState>, frame: &Frame) -> Vec<Effect> {
    if state.peek().show_pending.is_none() {
        return Vec::new();
    }
    let mut next = state.peek().clone();
    let effects = match next.screen.table() {
        TableId::Pods => {
            let view = frame.pods.as_ref();
            let filtered = !view.filter.is_empty()
                || view.namespace.is_some()
                || view.view != kd_api::view::ListView::All;
            crate::palette::resolve_show_pending(&mut next, view, filtered)
        }
        TableId::ExternalSecrets => {
            let view = frame.external_secrets.as_ref();
            let filtered = !view.filter.is_empty()
                || view.namespace.is_some()
                || view.view != kd_api::view::ListView::All;
            crate::palette::resolve_show_pending(&mut next, view, filtered)
        }
        TableId::Resources => {
            let kind_view = frame.kind_view.as_ref();
            let same_kind = kind_view.kind.is_some() && kind_view.kind == next.screen.kind();
            let view = &kind_view.table;
            let filtered = same_kind
                && (!view.filter.is_empty()
                    || view.namespace.is_some()
                    || view.view != kd_api::view::ListView::All);
            crate::palette::resolve_show_pending(&mut next, view, filtered)
        }
    };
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

/// Subscribes to the issue list while the Issues screen is shown, once per context
/// generation, and unsubscribes once it is left ([`crate::issues::subscription`]).
pub fn subscribe_issues(
    source: &Source,
    state: &Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    // Before the first pick nothing is sent: no host runs.
    if frame.no_context() {
        return;
    }
    let screen = state.peek().screen;
    let sent = data.peek().issues_sent;
    let Some((command, next)) = crate::issues::subscription(sent, frame.context_gen(), screen)
    else {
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

/// Keeps the highlight of the Issues screen on an issue of its tab when a new list
/// arrives ([`crate::issues::reconcile`]); returns the DOM key of the row it moved to.
pub(crate) fn reconcile_issues(
    state: &mut Signal<UiState>,
    data: &Signal<HostData>,
) -> Option<String> {
    let data = data.peek();
    let mut next = state.peek().clone();
    let moved = crate::issues::reconcile(&mut next, data.issues.as_deref());
    if next != *state.peek() {
        state.set(next);
    }
    moved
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

/// Runs effects: sends commands with the generation of the view this render shows,
/// moves the DOM focus, scrolls a row into view.
pub fn run_effects(effects: Vec<Effect>, view: &View) {
    for effect in effects {
        match effect {
            Effect::Send { table, command } => {
                // Before the first pick nothing is sent (no host runs); a stopped host
                // shows in the sidebar foot. A question or a test of the assistant that
                // no host can answer (the offline window, a stopped engine) ends at once.
                if !view.frame.no_context() {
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
                reveal_row(view.state, view.handles, table, index)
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
                let top = if wrapped_end {
                    crate::logs::FOLLOW_END_SCROLL
                } else {
                    top
                };
                scroll_logs_to(view.handles, top)
            }
            Effect::CopyYaml => detail::copy_yaml(),
            Effect::CopyChain(format) => why::copy_chain(view, format),
            Effect::ProtectedReason { code, params } => protected::show_reason(view, code, params),
            Effect::SaveLanguage(language) => {
                if let Some(writer) = &view.app.preferences {
                    // Written on a thread of its own; a failure is logged there.
                    // Only the language changes: the other preferences stay.
                    let _ = writer.set_language(language);
                }
            }
            Effect::PaletteIndex(wanted) => {
                // The peek and the detail keep the index wanted too (the names they link,
                // the states of their related objects).
                let wanted = wanted
                    || view.state.peek().peek_visible()
                    || view.state.peek().detail.is_some();
                let mut index_wanted = view.handles.index_wanted;
                index_wanted.set(wanted);
                view.app.source.want_palette(wanted);
            }
            Effect::OpenDiagnostic => diagnostic::open(view),
            Effect::RevealPaletteRow(index) => reveal_palette_row(view, index),
            Effect::CopyDetailChain => detail::copy_known_chain(view),
            Effect::ShowLogMatch => logs_tab::show_current_match(view),
            Effect::RevealIssue(key) => reveal_issue(view.handles, &key),
            Effect::PickContext(name) => pick_context(view, &name),
            Effect::OpenKubeconfigFile => picker::open_file_dialog(view),
            Effect::RevealPickerRow(name) => reveal_picker_row(view.handles, &name),
            Effect::ForgetKubeconfigFile(path) => picker::forget_file(view, &path),
            Effect::RevealPickerFile(path) => reveal_picker_file(view, &path),
            Effect::OpenAssistantSettings => assistant_settings::open(view),
            Effect::FollowAssistant => scroll_assistant_to_end(view.handles),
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

/// Scrolls the list of the Issues screen so that its row (or group header) `key` is
/// visible, at the nearest edge, without animation (best effort).
fn reveal_issue(handles: Handles, key: &str) {
    let item = handles.issue_rows.read().get(key).cloned();
    let scroller = handles.table.peek().clone();
    let (Some(item), Some(scroller)) = (item, scroller) else {
        return;
    };
    spawn(async move {
        let _ = scroll_into_view(&item, &scroller).await;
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

/// Brings `item` into the scrolled `scroller` at the nearest edge, without animation
/// ([`nearest_scroll_top`]).
async fn scroll_into_view(
    item: &Rc<MountedData>,
    scroller: &Rc<MountedData>,
) -> Result<(), dioxus::html::MountedError> {
    let line = item.get_client_rect().await?;
    let area = scroller.get_client_rect().await?;
    let offset = scroller.get_scroll_offset().await?;
    if let Some(top) = nearest_scroll_top(
        (line.min_y(), line.max_y()),
        (area.min_y(), area.max_y()),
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
/// focus. The keys of the window keep working either way: `.app` holds them.
pub fn focus(handles: Handles, target: FocusTarget) {
    let element = handles.get(target);
    let app = handles.app.peek().clone();
    spawn(async move {
        if let Some(element) = element
            && in_page(&element).await
        {
            // Dioxus 0.7.10 reports an error for every `set_focus`: best effort.
            let _ = element.set_focus(true).await;
            return;
        }
        if let Some(element) = handles.get(target)
            && in_page(&element).await
        {
            let _ = element.set_focus(true).await;
            return;
        }
        if let Some(app) = app {
            let _ = app.set_focus(true).await;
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

/// Scrolls the rows so that `index` is visible.
fn reveal_row(mut state: Signal<UiState>, handles: Handles, table: TableId, index: usize) {
    let current = state.peek().table(table).clone();
    let Some(top) = reveal_scroll_top(index, current.scroll_top, current.viewport_height) else {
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
    if let Some(scroller) = handles.log_scroll.peek().clone() {
        spawn(async move {
            // The element may be gone by now; the scroll is best effort.
            let _ = scroller
                .scroll(PixelsVector2D::new(0.0, top), ScrollBehavior::Instant)
                .await;
        });
    }
}

/// Scrolls the chain panel so that `focus` is visible, to the nearest edge and without
/// animation (rule R3). The line may be gone by the time the queries run: the scroll
/// is best effort.
fn reveal_chain_item(handles: Handles, focus: ChainFocus) {
    spawn(async move {
        let _ = scroll_chain_item_into_view(handles, focus).await;
    });
}

/// Brings the mounted line of `focus` into the scrolled area of the chain panel, at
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
    let state = use_signal(|| UiState {
        language: app.catalog.locale(),
        ..app.initial.clone()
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
    use_hook(protected::watch_window);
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
    protected::wake_after_click_guard(&view, guard_wake);
    copy_chain_when_shown(&view, copy_scheduled);
    let key_view = view.clone();
    let resize_view = view.clone();
    // The peek of the selected row of a list: docked from 1 280 px, a drawer under.
    let peek = view.ui.peek_visible();
    let docked = peek && view.ui.chain_docked();
    let drawer = peek && !view.ui.chain_docked();
    let issues = view.ui.screen == Screen::Issues;
    let columns = match (docked, issues) {
        (true, true) => "cols with-pane",
        (true, false) => "cols with-peek",
        (false, _) => "cols",
    };
    let mut app_handle = view.handles.app;
    // While a dialog is open, everything under its scrim is inert: Tab cannot reach it
    // and it takes no click (rule L4). The context switcher and the language button stay
    // usable.
    let inert = behind_inert(&view);
    rsx! {
        div {
            class: "app",
            lang: "{language}",
            tabindex: "-1",
            // The focus falls back here when its element is gone ([`focus`]).
            onmounted: move |event| app_handle.set(Some(event.data())),
            onkeydown: move |event: KeyboardEvent| on_key(&key_view, &event),
            onresize: move |event| {
                if let Ok(size) = event.get_content_box_size() {
                    on_window_resize(&resize_view, size.width, size.height);
                }
            },
            {sidebar::render(&view)}
            // The context picker fills the main panel (frame A7): no main bar.
            if view.ui.picker.open {
                div { class: "main", "inert": inert, {picker::render(&view)} }
            } else {
                div { class: "main", "inert": inert,
                    {mainbar::render(&view)}
                    {banner::render(&view)}
                    div { class: columns,
                        if view.ui.detail.is_some() {
                            {detail::render(&view)}
                        } else {
                            {screen(&view)}
                        }
                        // One slot for the docked pane and the drawer: crossing the
                        // breakpoint changes the class of the same element, so the focus
                        // it holds stays.
                        if peek && issues {
                            {issues::pane(&view, drawer)}
                        } else if peek {
                            {peek::render(&view, drawer)}
                        }
                        // The assistant panel, over the peek (absent while closed).
                        if view.ui.assistant.open {
                            {assistant::panel(&view)}
                        }
                    }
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
            {assistant_settings::dialog(&view)}
            {protected::toast(&view)}
            {logs_tab::download_toast(&view)}
        }
    }
}

/// "Copier la chaîne en Markdown" of the palette, or "Copy chain" of a detail whose
/// chain the app did not hold yet: once the chain of its object is on screen (the chain
/// view of the peek, the Why tab), it is copied as `y` copies it ([`why::copy_chain`]: the "Copié"
/// note shows next to the panel buttons). Scheduled once per object.
fn copy_chain_when_shown(view: &View, mut scheduled: CopyValue<Option<kd_api::ObjectKey>>) {
    let Some(key) = view.ui.chain_copy_pending.clone() else {
        if scheduled.peek().is_some() {
            scheduled.set(None);
        }
        return;
    };
    // The chain view of the peek, or the Why tab of the detail of the object (`y` or
    // "Copy chain" of a detail whose chain the app did not hold yet).
    let in_why_tab =
        view.ui.detail.as_ref().is_some_and(|detail| {
            detail.key == key && detail.tab == kd_api::detail::DetailTab::Why
        });
    let shown = (view.ui.chain_visible() || in_why_tab)
        && view.ui.chain.start.as_ref() == Some(&key)
        && view
            .data
            .chain
            .as_deref()
            .is_some_and(|chain| chain.start == key);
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
/// protected action, the diagnostic preview, the settings of the assistant, the command
/// palette or the shortcuts sheet): the main panel, the entries of the sidebar and the
/// parts of its foot but the language button (rule L4). The focus stays in the dialog.
pub fn behind_inert(view: &View) -> Option<&'static str> {
    (modal(&view.ui, &view.frame).is_some()
        || protected::dialog_open(view)
        || diagnostic_shown(view)
        || assistant_settings::shown(view)
        || view.ui.palette.open
        || view.ui.shortcuts_open)
        .then_some("true")
}

/// Whether the preview of the diagnostic report shows: it is open, and neither the
/// context picker nor a dialog of live mode or of a protected action is (they come
/// first, and keep the keys).
fn diagnostic_shown(view: &View) -> bool {
    view.ui.diagnostic.is_some()
        && !view.ui.picker.open
        && modal(&view.ui, &view.frame).is_none()
        && !protected::dialog_open(view)
}

/// Picks the context `name` (Enter or a click in the picker, a context of the palette):
/// it opens that context ([`open_context`]: the host of a launch with `--context`; on
/// fixed data the switch is only recorded), or asks first when a dialog or a chain is
/// open (rule L2); the picker closes, or stays while a pick that cannot start leaves no
/// context open. The open context, or one whose auth is not supported, only closes the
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
    let dialog_open = approval_to_show(&view.state.peek(), &view.frame).is_some();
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
/// views are sent again to the new host. On an error the previous context stays, and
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
            // (rule L2): its lists start on no filter and "All".
            let frame = view.app.source.frame();
            let mut commands = Vec::new();
            view.update(|ui| {
                ui.reset_for_new_context();
                crate::assistant::context_switched(ui, conversation, name);
                commands = ui.commands_for_new_context();
                Vec::new()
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
        let docked = ui.chain_docked();
        ui.window = WindowSize { width, height };
        // A drawer that just became docked (or the reverse) keeps the focus only
        // while it is on screen; when it is, the focus goes to it again (the same
        // element, whatever its place: never `<body>`).
        if ui.focus == Region::Chain && !ui.peek_visible() {
            ui.focus = Region::Table;
            return vec![Effect::Focus(FocusTarget::Table)];
        }
        if ui.focus == Region::Chain && ui.chain_docked() != docked {
            return vec![Effect::Focus(FocusTarget::Chain)];
        }
        Vec::new()
    });
}

/// The center of the window for the screen shown.
fn screen(view: &View) -> Element {
    match view.ui.screen {
        Screen::Issues => issues::issues_screen(view),
        Screen::Overview => overview::overview_screen(view),
        Screen::Pods => tables::pods_screen(view),
        Screen::ExternalSecrets => eso::eso_screen(view),
        Screen::Argo => argo::argo_screen(view),
        Screen::CertManager => cert_manager::cert_manager_screen(view),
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
    // So does the "⋯" menu of the sidebar foot while it is open, and the popover of a
    // port-forward (Escape goes on to the reducer, which closes it).
    if foot::more_menu_key(view, event, &input) {
        return;
    }
    if port_forward::popover_key(view, event, &input) {
        return;
    }
    // So does the preview of the diagnostic report, and the settings of the assistant.
    if diagnostic::on_modal_key(view, event, &input) {
        return;
    }
    if assistant_settings::on_modal_key(view, event, &input) {
        return;
    }
    // The composer of the assistant types its keys; Enter sends, Escape closes.
    if assistant::on_composer_key(view, event, &input) {
        return;
    }
    if key_down(view, &input) {
        event.prevent_default();
        event.stop_propagation();
    }
}

/// A key of the window once no dialog or menu holds it: the reducer
/// ([`handle_key`]), its effects, then what follows any change (the peek, the logs,
/// the protected actions, the subscriptions). Returns whether the key was used (its
/// default action is then prevented).
pub(crate) fn key_down(view: &View, input: &KeyInput) -> bool {
    let mut state = view.state;
    let mut next = state.peek().clone();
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
    let (chain_focus, chain_objects, chain_shown) = why::keyboard(view);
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
    let mut outcome = handle_key(
        &mut next,
        input,
        &KeyContext {
            table,
            picker: &picker_rows,
            picker_files: &picker_files,
            chain_focus: &chain_focus,
            chain_objects: &chain_objects,
            chain_shown,
            logs: nav,
            known_chain,
            exec_block: crate::protected::block_reason(
                &view.frame,
                crate::protected::ActionKind::Exec,
            ),
            dialog_open,
            current_context: current_context.as_deref(),
            palette: &palette_rows,
            kind_views: &kind_views,
            issues: view.data.issues.as_deref(),
        },
    );
    refocus_after_overlay(&before, &next, &mut outcome.effects);
    let handled = outcome.handled;
    if next != *state.peek() {
        state.set(next);
    }
    run_effects(outcome.effects, view);
    after_peek(&view.app.source, &mut state, &view.frame, view.handles);
    send_pending_logs(&view.app.source, &mut state, &view.host_data, &view.frame);
    protected::after_change(
        &view.app.source,
        &mut state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_overview(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    subscribe_issues(
        &view.app.source,
        &state,
        &mut view.host_data.clone(),
        &view.frame,
    );
    let shown = resolve_show_pending(&mut state, &view.frame);
    run_effects(shown, view);
    handled
}

/// The signals the wake loop writes.
#[derive(Clone, Copy)]
struct Pump {
    state: Signal<UiState>,
    data: Signal<HostData>,
    revision: Signal<u64>,
    handles: Handles,
}

impl Pump {
    /// Whether a protected dialog or the port-forward dialog is on screen.
    fn protected_dialog_open(&self) -> bool {
        let ui = self.state.peek();
        let data = self.data.peek();
        crate::protected::modal(&ui, &data.protected).is_some()
            || data.port_forward.dialog.is_some()
    }

    /// Waits for news from the engine, folds the events into the host data, forgets
    /// the handled selections, sends a pending chain request, then re-renders the
    /// window. Returns the frame the news was read with.
    async fn step(&mut self, source: &Source, notify: &tokio::sync::Notify) -> Frame {
        notify.notified().await;
        let events = source.drain_events();
        let frame = source.frame();
        let lines_before = self.data.peek().logs.read().last_seq;
        // Read before the events: the answer of the host closes the dialog as it is
        // folded.
        let dialog_before = self.protected_dialog_open();
        let assistant_news = events
            .iter()
            .any(|event| assistant::is_conversation_event(&event.body));
        if !events.is_empty() {
            self.data.with_mut(|data| {
                for event in events {
                    data.apply(event, frame.context_gen());
                }
            });
        }
        let ui = self.state.peek().clone();
        self.data.with_mut(|data| {
            data.prune_detail(&ui);
            data.protected.tick(frame.now);
        });
        crate::clipboard::clear_when_due();
        reopen_detail_after_rebuild(source, &mut self.state, &mut self.data, &frame);
        reconcile(&mut self.state, &frame);
        if let Some(key) = reconcile_issues(&mut self.state, &self.data) {
            reveal_issue(self.handles, &key);
        }
        // The host accepted a delete: its detail, if open, goes back to its list. And
        // "Voir dans la liste" of the palette: a generic table arrives later.
        let mut effects = close_deleted_detail(&mut self.state, &mut self.data);
        effects.extend(resolve_show_pending(&mut self.state, &frame));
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
                    reveal_row(self.state, self.handles, table, index);
                }
                Effect::Focus(target) => focus(self.handles, target),
                _ => {}
            }
        }
        request_pending_chain(source, &mut self.state, &frame);
        after_peek(source, &mut self.state, &frame, self.handles);
        send_pending_logs(source, &mut self.state, &self.data, &frame);
        protected::after_change(source, &mut self.state, &mut self.data, &frame);
        subscribe_overview(source, &self.state, &mut self.data, &frame);
        subscribe_issues(source, &self.state, &mut self.data, &frame);
        if dialog_before && !self.protected_dialog_open() {
            // The host answered the confirmation: the focus goes back to its region.
            let region = self.state.peek().focus;
            focus(self.handles, FocusTarget::of_region(region));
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

/// The host accepted the delete of an object: its detail, if it is open, closes onto
/// its list with the focus on its row, as `←` does (a generic detail would otherwise keep
/// showing the last object read). The row then shows what the watch says.
fn close_deleted_detail(state: &mut Signal<UiState>, data: &mut Signal<HostData>) -> Vec<Effect> {
    if data.peek().protected.deleted.is_none() {
        return Vec::new();
    }
    let Some(deleted) = data.with_mut(|data| data.protected.deleted.take()) else {
        return Vec::new();
    };
    let mut next = state.peek().clone();
    if next.detail.as_ref().map(|detail| &detail.key) != Some(&deleted) {
        return Vec::new();
    }
    let effects = crate::keys::close_detail(&mut next);
    state.set(next);
    effects
}

/// The engine was rebuilt (a new context generation): the open detail asks again for
/// what its dropped commands asked ([`HostData::reopen_detail`]).
fn reopen_detail_after_rebuild(
    source: &Source,
    state: &mut Signal<UiState>,
    data: &mut Signal<HostData>,
    frame: &Frame,
) {
    if !data.with_mut(|data| data.note_context(frame.context_gen())) {
        return;
    }
    let mut next = state.peek().clone();
    let commands = data.peek().reopen_detail(&mut next);
    // A new engine forgot the detail the peek asked for: it asks again.
    next.peek.detail_sent = None;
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
    scroll_logs_to(handles, bottom);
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
fn reconcile(state: &mut Signal<UiState>, frame: &Frame) {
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
    next.kinds.sidebar_entries = kinds::sidebar_entries(&frame.kinds, &next.kinds, next.screen);
    // The rows of the port-forwards come last; a cursor on a row that is gone goes back
    // to the entry of the screen.
    next.kinds.sidebar_entries.extend(
        frame
            .status
            .forwards
            .iter()
            .map(|forward| SidebarStop::Forward(forward.id)),
    );
    if matches!(next.sidebar_cursor, SidebarStop::Forward(_))
        && !next.kinds.sidebar_entries.contains(&next.sidebar_cursor)
    {
        next.sidebar_cursor = next.screen.into();
    }
    if next != *state.peek() {
        state.set(next);
    }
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
