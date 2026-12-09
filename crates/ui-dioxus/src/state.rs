//! The state of the UI: which screen is shown, which region has the keyboard focus, the
//! context picker, and the per-table state (filter draft, scroll, selection in flight).
//!
//! Data (rows, order, filter results, freeze) belongs to the core and arrives in each
//! [`crate::source::Frame`]; this state only holds what the UI owns. It is plain data,
//! so the keyboard reducer ([`crate::keys`]) is tested without a webview.

use kd_api::ObjectKey;
use kd_api::detail::DetailTab;
use kd_api::resources::{KindCategory, ResourceId};
use kd_api::view::{ListView, TableId};
use kd_catalog::Locale;
use kd_tokens::layout;

use crate::chain::ChainFocus;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// How many view generations after a `Select` the UI waits for the core to echo it,
/// before it trusts the published selection again.
pub const SELECTION_CONFIRM_GENERATIONS: u64 = 3;

/// How long a click guard lasts. The second click of a double click lands on what the
/// first click put under the pointer: the detail it opened, or the chain drawer it
/// opened over the table. For this long, those clicks do not act there.
pub const CLICK_GUARD: Duration = Duration::from_millis(500);

/// The clock of the click guards: the system clock, or a time set by the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clock {
    /// The system clock.
    #[default]
    System,
    /// This time (a test moves it on by setting another one).
    Fixed(Instant),
}

impl Clock {
    /// The time now.
    pub fn now(self) -> Instant {
        match self {
            Clock::System => Instant::now(),
            Clock::Fixed(at) => at,
        }
    }
}

/// A click on a table row that opened the chain drawer over the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowClick {
    /// The table of the row.
    pub table: TableId,
    /// The row.
    pub key: ObjectKey,
    /// When the click came.
    pub at: Instant,
}

/// The screens of the app.
///
/// The app opens on [`Screen::Issues`] (`main.rs`); the default state stays on the
/// Pods table, the screen of the reducer tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    /// The Issues screen (Triage frame A1), the start screen and the first entry of the
    /// sidebar ([`crate::issues`]).
    Issues,
    /// The "Vue d'ensemble" dashboard, second entry of the sidebar.
    Overview,
    /// Screen 2: the Pods table.
    #[default]
    Pods,
    /// Screens 3 and 4: the ESO view.
    ExternalSecrets,
    /// The Argo CD view: the table of Applications with KPIs, state and the
    /// "Pourquoi ?" panel ([`crate::argo`]), when the cluster serves them.
    Argo,
    /// The cert-manager view: the table of Certificates with KPIs, state and the
    /// "Pourquoi ?" panel ([`crate::cert_manager`]), when the cluster serves them.
    CertManager,
    /// The generic table of one kind.
    Kind(ResourceId),
}

impl Screen {
    /// The fixed screens in sidebar order (Triage): Issues, the dashboard, Pods (the
    /// first pinned entry), then the External Secrets view (the first add-on).
    pub const ALL: [Screen; 4] = [
        Screen::Issues,
        Screen::Overview,
        Screen::Pods,
        Screen::ExternalSecrets,
    ];

    /// The table of this screen. The Issues screen and the dashboard have none: their
    /// commands (the subscriptions) carry the generation of the Pods view.
    pub fn table(self) -> TableId {
        match self {
            Screen::Issues | Screen::Overview | Screen::Pods => TableId::Pods,
            Screen::ExternalSecrets => TableId::ExternalSecrets,
            Screen::Argo | Screen::CertManager | Screen::Kind(_) => TableId::Resources,
        }
    }

    /// The kind whose generic table this screen shows: the kind of a generic table,
    /// Applications for the Argo CD view, Certificates for the cert-manager view.
    pub fn kind(self) -> Option<ResourceId> {
        match self {
            Screen::Kind(kind) => Some(kind),
            Screen::Argo => Some(kd_api::resources::argo::applications()),
            Screen::CertManager => Some(kd_api::resources::cert_manager::certificates()),
            Screen::Issues | Screen::Overview | Screen::Pods | Screen::ExternalSecrets => None,
        }
    }

    /// Whether this screen has a chain panel of its own (the Pods table and the ESO
    /// view); the dashboard and the generic tables have none.
    pub fn has_chain(self) -> bool {
        matches!(self, Screen::Pods | Screen::ExternalSecrets)
    }

    /// Whether this screen has a "Pourquoi ?" panel in the place of the chain (the
    /// Argo CD and cert-manager views, [`crate::why`]).
    pub fn has_why(self) -> bool {
        matches!(self, Screen::Argo | Screen::CertManager)
    }
}

/// A stop of the keyboard cursor of the sidebar: an entry (its screen), the title of a
/// section of "Resources" or of "Custom resources", which Enter (or → and ←) opens and
/// folds, so that every kind stays in reach of the keyboard while the sections start
/// folded, or a row of the port-forwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarStop {
    /// The entry of a screen.
    Screen(Screen),
    /// The title of a section.
    Section(KindCategory),
    /// A row of the port-forwards (its id), after the entries: Enter opens its popover.
    Forward(u64),
}

impl Default for SidebarStop {
    fn default() -> Self {
        SidebarStop::Screen(Screen::default())
    }
}

impl From<Screen> for SidebarStop {
    fn from(screen: Screen) -> Self {
        SidebarStop::Screen(screen)
    }
}

impl PartialEq<Screen> for SidebarStop {
    fn eq(&self, screen: &Screen) -> bool {
        *self == SidebarStop::Screen(*screen)
    }
}

/// The keyboard regions: Tab and Cmd+1 to Cmd+4 move between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Region {
    /// The sidebar (Cmd+1).
    Sidebar,
    /// The table of the screen (Cmd+2).
    #[default]
    Table,
    /// The chain panel (Cmd+3), when it is open.
    Chain,
    /// The detail view (Cmd+4), when it is open.
    Detail,
}

impl Region {
    /// The regions in Tab order, which is also the Cmd+digit order.
    pub const ORDER: [Region; 4] = [
        Region::Sidebar,
        Region::Table,
        Region::Chain,
        Region::Detail,
    ];

    /// The region of Cmd+`digit` (1 to 4).
    pub fn from_digit(digit: u8) -> Option<Region> {
        let index = usize::from(digit).checked_sub(1)?;
        Region::ORDER.get(index).copied()
    }
}

/// The context picker (screen 1, Triage frame A7): it fills the main panel
/// ([`crate::picker`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PickerState {
    /// It is shown.
    pub open: bool,
    /// No context is open (live mode before the first pick): the picker is the main
    /// panel and cannot close; the pick that starts a host ends it.
    pub pinned: bool,
    /// The filter text.
    pub query: String,
    /// The highlighted row, by context name; `None`, or a name no longer listed: the
    /// first row.
    pub highlighted: Option<String>,
    /// The highlighted line of the files box (a kubeconfig file opened in the app), by
    /// path: `Some` puts the highlight there and no row is highlighted; a path no
    /// longer listed is none ([`crate::picker`]).
    pub highlighted_file: Option<std::path::PathBuf>,
    /// The region that gets the focus back when the picker closes.
    pub return_focus: Region,
    /// The "Set environment" menu of a row, while it is open.
    pub env_menu: Option<EnvMenu>,
    /// Why the last "Open a kubeconfig file…" was refused: its code and parameters
    /// (the path, never the text of the file).
    pub file_error: Option<(kd_api::Code, kd_api::Params)>,
}

/// The "Set environment" menu of a row of the picker (⌘E, a right-click or `⋯`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvMenu {
    /// The context it sets.
    pub context: String,
    /// The keyboard row, an index into [`crate::picker::ENV_CHOICES`].
    pub cursor: usize,
}

/// A `Select` the core has not echoed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSelection {
    /// The selected row, `None` for a cleared selection.
    pub key: Option<ObjectKey>,
    /// The `view_gen` of the view shown when the command was sent.
    pub sent_at_view_gen: u64,
}

/// What the UI owns about one table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableUi {
    /// The text of the filter field (sent to the core at each change).
    pub filter_draft: String,
    /// The saved view picked (sent to the core at each change, `SetView`): its tab is
    /// drawn active at once.
    pub view: ListView,
    /// The filter field has the keyboard focus (j/k then type into it).
    pub filter_focused: bool,
    /// Scroll offset of the rows, in pixels.
    pub scroll_top: f64,
    /// Height of the scrolled area, in pixels.
    pub viewport_height: f64,
    /// Width of the table, in pixels.
    pub viewport_width: f64,
    /// The rows area reported its size at least once (its resize observer ran). Until
    /// then the viewport is the default of a 1440 x 900 window.
    pub resized: bool,
    /// A selection sent to the core and not echoed yet.
    pub pending_selection: Option<PendingSelection>,
    /// The last `ScrollStateChanged` sent.
    pub scrolled_sent: bool,
}

impl Default for TableUi {
    fn default() -> Self {
        TableUi {
            filter_draft: String::new(),
            view: ListView::All,
            filter_focused: false,
            scroll_top: 0.0,
            viewport_height: default_viewport_height(),
            viewport_width: default_viewport_width(),
            resized: false,
            pending_selection: None,
            scrolled_sent: false,
        }
    }
}

impl TableUi {
    /// The selection to show: the one in flight, else the one the core published.
    pub fn displayed_selection(&self, published: Option<&ObjectKey>) -> Option<ObjectKey> {
        match &self.pending_selection {
            Some(pending) => pending.key.clone(),
            None => published.cloned(),
        }
    }

    /// Forgets the selection in flight once the core echoed it, or once enough newer
    /// views were published for the core to have handled it.
    pub fn reconcile_selection(&mut self, published: Option<&ObjectKey>, view_gen: u64) {
        let Some(pending) = &self.pending_selection else {
            return;
        };
        let echoed = pending.key.as_ref() == published;
        let handled = view_gen >= pending.sent_at_view_gen + SELECTION_CONFIRM_GENERATIONS;
        if echoed || handled {
            self.pending_selection = None;
        }
    }
}

/// The height of the rows area of a 1440 x 900 window before the first resize event:
/// the pages of the main panel minus the filter row (and its line) and the header row
/// (and its line).
fn default_viewport_height() -> f64 {
    let chrome = layout::FILTER_BAR_HEIGHT
        + layout::BORDER_WIDTH
        + layout::TABLE_HEADER_HEIGHT
        + layout::BORDER_WIDTH;
    f64::from(layout::main_body_height(layout::DEFAULT_WINDOW_HEIGHT) - chrome)
}

/// The width of the table of a 1440 px window before the first resize event: the whole
/// main panel (the table runs edge to edge; the peek takes its own column).
fn default_viewport_width() -> f64 {
    f64::from(layout::main_panel_width(layout::DEFAULT_WINDOW_WIDTH))
}

/// The size of the window content, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowSize {
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Default for WindowSize {
    fn default() -> Self {
        WindowSize {
            width: f64::from(layout::DEFAULT_WINDOW_WIDTH),
            height: f64::from(layout::DEFAULT_WINDOW_HEIGHT),
        }
    }
}

/// What the UI owns about the peek pane (Triage): the pane on the right of a list that
/// a selected row opens (a click, j/k), in the slot the chain panel had
/// ([`Region::Chain`]). It shows the selected object; `w` swaps its content for the
/// chain ([`ChainUi::open`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PeekUi {
    /// The pane is open: a row selection opened it; Escape closes it (the row stays
    /// selected).
    pub open: bool,
    /// The object the pane was opened on (the selection shown wins when there is one).
    pub key: Option<ObjectKey>,
    /// The object whose detail the pane asked the core for (`OpenDetail` of a Pod or an
    /// ExternalSecret: built from the core's state, no request to the cluster), so that
    /// it is asked once per object.
    pub detail_sent: Option<ObjectKey>,
    /// The "⋯" menu of the pane is open.
    pub menu: bool,
}

/// What the UI owns about the "Why?" chain, shown in the chain view of the peek pane
/// and in the Why tab of the detail. The chain itself comes from the core
/// ([`crate::source::HostData::chain`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChainUi {
    /// The peek shows the chain view (`w`) instead of its content: the chain of the Pod
    /// or the ExternalSecret, or the "Pourquoi ?" of an Application or a Certificate.
    pub open: bool,
    /// The object whose chain is asked for.
    pub start: Option<ObjectKey>,
    /// `RequestChain` was sent for `start` (the wake loop sends it otherwise, once the
    /// list of its kind is loaded).
    pub request_sent: bool,
    /// The node, sibling group header, "Autres pistes" header or other-track row with
    /// the keyboard focus; `None` means the starting point.
    pub cursor: Option<ChainFocus>,
    /// The sibling groups the user expanded.
    pub expanded_groups: BTreeSet<u32>,
    /// "Autres pistes (n)" is expanded.
    pub other_leads_open: bool,
    /// "Copier la chaîne" copied this chain in this form: "Copié dans le
    /// presse-papiers" shows next to its buttons until the next navigation (another
    /// object, the panel closed, the detail opened, another screen).
    pub copied: Option<crate::chain::CopyFormat>,
    /// The row whose click opened the drawer (under 1 360 px), and when. The second
    /// click of a double click on that row lands in the drawer
    /// ([`UiState::drawer_click_origin`]).
    pub row_click: Option<RowClick>,
}

/// The search of the logs: `/` in the logs tab searches the logs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogSearch {
    /// The search text.
    pub draft: String,
    /// The search field has the keyboard focus.
    pub focused: bool,
    /// The match the view is on, an index into the matching lines.
    pub current: usize,
}

/// The height of the log lines area of a 1440 x 900 window before its first resize
/// event.
pub const DEFAULT_LOG_VIEWPORT_HEIGHT: f64 = 560.0;

/// What the UI owns about the logs tab of a Pod. The lines come from the
/// host ([`crate::source::HostData::logs`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LogsUi {
    /// The container read, once the session is asked for.
    pub container: Option<String>,
    /// "Précédent" (`--previous`) is on.
    pub previous: bool,
    /// A `StartLogs` waits for the detail of the Pod (its default container), or for a
    /// new container or "Précédent" choice.
    pub start_pending: bool,
    /// `None` while the view follows the end; once the user scrolled up, the number of
    /// the last line received at that moment ("Reprendre ↓ (n)" counts from it).
    pub scrolled_up_at: Option<u64>,
    /// Scroll offset of the lines, in pixels (used while not following).
    pub scroll_top: f64,
    /// Height of the lines area, in pixels.
    pub viewport_height: f64,
    /// The time of each line is shown.
    pub timestamps: bool,
    /// The search.
    pub search: LogSearch,
    /// The container selector has the keyboard focus: the keys go to it (its
    /// type-ahead), except Escape.
    pub container_focused: bool,
    /// The level control: every line, or the lines of one level (`⇧E`: errors only).
    pub level: crate::logs::LevelFilter,
    /// "Wrap": long lines wrap; off, one line per entry and the pane scrolls sideways.
    pub wrap: bool,
    /// What the webview measured of a wrapped row ([`crate::logs::WrapGeometry`]):
    /// the width of its text column, in pixels; 0 until measured.
    pub text_width: f64,
    /// The advance of a character of the mono font, in pixels; 0 until measured.
    pub advance: f64,
    /// The advance of a CJK character, in pixels; 0 until measured.
    pub wide_advance: f64,
    /// The advance of an emoji, in pixels; 0 until measured.
    pub emoji_advance: f64,
}

impl Default for LogsUi {
    fn default() -> Self {
        LogsUi {
            container: None,
            previous: false,
            start_pending: false,
            scrolled_up_at: None,
            scroll_top: 0.0,
            viewport_height: DEFAULT_LOG_VIEWPORT_HEIGHT,
            timestamps: true,
            search: LogSearch::default(),
            container_focused: false,
            level: crate::logs::LevelFilter::All,
            wrap: false,
            text_width: 0.0,
            advance: 0.0,
            wide_advance: 0.0,
            emoji_advance: 0.0,
        }
    }
}

impl LogsUi {
    /// The view follows the end of the lines.
    pub fn following(&self) -> bool {
        self.scrolled_up_at.is_none()
    }

    /// The geometry the lines wrap in: with "Wrap" on, once the webview measured it;
    /// else `None` (one row per line).
    pub fn wrap_geometry(&self) -> Option<crate::logs::WrapGeometry> {
        if self.wrap {
            crate::logs::WrapGeometry::new(self.text_width, self.advance)
                .map(|geometry| geometry.with_wide(self.wide_advance, self.emoji_advance))
        } else {
            None
        }
    }
}

/// What the UI owns about the detail view of one object. The detail itself
/// comes from the core ([`crate::source::HostData::detail`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DetailUi {
    /// The object shown.
    pub key: ObjectKey,
    /// The tab shown.
    pub tab: DetailTab,
    /// The region that gets the focus back on Escape (the table row, or the chain).
    pub return_focus: Region,
    /// `RequestYaml` was sent while the YAML tab is open (its text is kept only then).
    pub yaml_requested: bool,
    /// The logs tab.
    pub logs: LogsUi,
    /// The chain panel as it was before the Why tab asked for the chain of this
    /// object: put back, and asked for again, when the detail closes.
    pub saved_chain: Option<ChainUi>,
    /// When [`crate::keys::open_detail`] opened it. Its protected buttons ignore clicks
    /// for [`CLICK_GUARD`] after that ([`UiState::detail_click_guarded`]). `None`
    /// means no guard (a detail built by a fixture).
    pub opened_at: Option<Instant>,
    /// "Révéler une clé…" of the palette opened it: the first "Révéler…" of its key
    /// list takes the focus once it is drawn (nothing is revealed).
    pub focus_reveal: bool,
    /// The "⋯" menu of the main bar is open.
    pub menu: bool,
    /// The "⋯" menu of the actions of the Why tab is open.
    pub why_menu: bool,
    /// "Copier la chaîne" (the banner, the menu, `y`) or "Copier le nom" copied:
    /// "Copié dans le presse-papiers" shows until another tab or object.
    pub copied: bool,
}

impl DetailUi {
    /// The detail of `key` on `tab`.
    pub fn new(key: ObjectKey, tab: DetailTab, return_focus: Region) -> DetailUi {
        DetailUi {
            key,
            tab,
            return_focus,
            yaml_requested: false,
            logs: LogsUi::default(),
            saved_chain: None,
            opened_at: None,
            focus_reveal: false,
            menu: false,
            why_menu: false,
            copied: false,
        }
    }

    /// The tabs of the object, in order.
    pub fn tabs(&self) -> Vec<DetailTab> {
        DetailTab::for_kind(self.key.kind)
    }
}

/// How long G waits for its second key (G then P, E or O).
pub const GO_WINDOW: Duration = Duration::from_secs(1);

/// How many places the navigation history keeps (⌘[ goes back one).
pub const HISTORY_LIMIT: usize = 20;

/// A place reached by navigation: a screen, and the detail open over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The screen.
    pub screen: Screen,
    /// The object whose detail is open, if any.
    pub detail: Option<ObjectKey>,
}

/// "Voir dans la liste" of the palette (⌘↵), waiting for the row of its object in the
/// list it switched to: the row is selected once the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowPending {
    /// The object.
    pub key: ObjectKey,
    /// The list screen it was shown in.
    pub screen: Screen,
    /// When it was asked (it is dropped after [`SHOW_PENDING_TIMEOUT`]).
    pub since: Instant,
    /// The filter text and the namespace of the list were cleared to show the row.
    pub cleared: bool,
}

/// How long "Voir dans la liste" waits for the row of its object.
pub const SHOW_PENDING_TIMEOUT: Duration = Duration::from_secs(5);

/// What the UI owns about the live connection: the dialogs it shows and
/// what it already answered. The connection itself comes from the host
/// ([`kd_shell::HostStatus::connection`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveUi {
    /// The fingerprint of the plugin approval the user answered: its dialog stays
    /// closed while the host has not taken the answer into account yet. Forgotten as
    /// soon as a frame no longer carries that request
    /// ([`crate::live::forget_answered_approval`]), so that the next ask (after
    /// "Réessayer", even with the same fingerprint) shows the dialog again.
    pub answered_approval: Option<String>,
    /// The context the user picked while a dialog or a chain was open: the
    /// confirmation dialog asks before switching.
    pub confirm_switch: Option<String>,
    /// A command was copied from the banner or the access line ("Copié dans le
    /// presse-papiers" next to its button), by the id of its element.
    pub copied: Option<String>,
}

/// The whole UI state.
#[derive(Debug, Clone, PartialEq)]
pub struct UiState {
    /// The screen shown.
    pub screen: Screen,
    /// The region with the keyboard focus.
    pub focus: Region,
    /// The highlighted sidebar entry (or section title) while the sidebar has the
    /// focus.
    pub sidebar_cursor: SidebarStop,
    /// The context picker.
    pub picker: PickerState,
    /// The Pods table.
    pub pods: TableUi,
    /// The ExternalSecrets table.
    pub external_secrets: TableUi,
    /// The peek pane of the list shown.
    pub peek: PeekUi,
    /// The chain of the screen shown (the chain view of the peek).
    pub chain: ChainUi,
    /// The chain panel of the other screen, kept while that screen is hidden: each
    /// screen has its own chain, so the ESO view never shows the chain of a Pod, and
    /// the Pods screen never shows the chain of an ExternalSecret.
    pub hidden_chain: ChainUi,
    /// The detail view, when open: it takes the place of the table.
    pub detail: Option<DetailUi>,
    /// The window content size (root resize events).
    pub window: WindowSize,
    /// The live connection dialogs.
    pub live: LiveUi,
    /// The protected actions: the exec waiting for its detail, the container chooser,
    /// the confirmation field.
    pub protected: crate::protected::ProtectedUi,
    /// The port-forwards: the fields of the dialog, the popover of a row of the list.
    pub port_forward: crate::port_forward::PortForwardUi,
    /// The generic table of the open kind.
    pub resources: TableUi,
    /// What the UI owns about the generic browser (sidebar sections, columns).
    pub kinds: KindsUi,
    /// The object of the "Pourquoi ?" panel of the Argo CD and cert-manager views.
    pub why: WhyUi,
    /// What the UI owns about the dashboard (range, keyboard cursor).
    pub overview: crate::overview::OverviewUi,
    /// The screen whose chain is in `chain` while a screen without chain (the
    /// dashboard, a generic table) is shown: the Pods table or the ESO view.
    pub chain_owner: Screen,
    /// The clock of the click guards (the system clock; the tests set the time).
    pub clock: Clock,
    /// The preview of the diagnostic report, while it is open.
    pub diagnostic: Option<DiagnosticUi>,
    /// The language of the UI: each render builds its catalog in it. [`crate::ui::App`]
    /// starts it from the locale of the catalog it is launched with.
    pub language: Locale,
    /// The language menu of the sidebar foot.
    pub language_menu: crate::language::LanguageMenu,
    /// The "⋯" menu of the sidebar foot ("Diagnostic report…") is open.
    pub more_menu: bool,
    /// The command palette (⌘K).
    pub palette: crate::palette::PaletteUi,
    /// The Issues screen: its tab, the highlighted issue, the folded groups, its pane.
    pub issues: crate::issues::IssuesUi,
    /// The shortcuts sheet (`?`) is open.
    pub shortcuts_open: bool,
    /// When G was pressed: the next key within [`GO_WINDOW`] picks a screen.
    pub go_pending: Option<Instant>,
    /// The places left by navigation, oldest first, at most [`HISTORY_LIMIT`] (⌘[).
    pub history: Vec<Place>,
    /// "Voir dans la liste" waiting for its row.
    pub show_pending: Option<ShowPending>,
    /// "Copier la chaîne en Markdown" of the palette: the chain of this object is
    /// copied once it is on screen.
    pub chain_copy_pending: Option<ObjectKey>,
    /// The toast of the last download of the logs (where the file went, or why it
    /// could not be written).
    pub download: Option<DownloadNotice>,
    /// The cluster assistant panel (⌘J): open or not, the draft, the turn counter, the
    /// settings dialog. Kept across context switches (the conversation itself is in
    /// the host data).
    pub assistant: crate::assistant::AssistantUi,
}

/// What the last download of the logs did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadNotice {
    /// The file written, or why none was.
    pub result: Result<std::path::PathBuf, String>,
    /// When (it goes after [`DOWNLOAD_TOAST_MS`]).
    pub at: kd_api::UnixMillis,
}

/// How long the toast of a download stays, in milliseconds.
pub const DOWNLOAD_TOAST_MS: i64 = 12_000;

/// The diagnostic report preview: the text built when it opened,
/// which is exactly what "Copier le rapport" copies.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiagnosticUi {
    /// The report.
    pub text: String,
    /// "Copié dans le presse-papiers" shows under the buttons.
    pub copied: bool,
}

/// What the UI owns about the "Pourquoi ?" panel of the Argo CD and cert-manager views.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WhyUi {
    /// The object whose panel is shown (a click on its row or `w`): an Application, a
    /// Certificate.
    pub key: Option<ObjectKey>,
    /// The object the keyboard cursor and the unfolded group below belong to (the
    /// "Why?" of an Application or a Certificate, in the peek or in the detail): they
    /// start over on another object.
    pub of: Option<ObjectKey>,
    /// The node or group header with the keyboard focus; `None` means the start.
    pub cursor: Option<ChainFocus>,
    /// The folded resources (Argo CD) or Challenges (cert-manager) are unfolded.
    pub expanded: bool,
}

impl WhyUi {
    /// The keyboard cursor on the "Why?" of `key`.
    pub fn cursor_for(&self, key: &ObjectKey) -> Option<ChainFocus> {
        self.cursor.filter(|_| self.of.as_ref() == Some(key))
    }

    /// Whether the folded group of the "Why?" of `key` is unfolded.
    pub fn expanded_for(&self, key: &ObjectKey) -> bool {
        self.expanded && self.of.as_ref() == Some(key)
    }

    /// Puts the keyboard cursor of the "Why?" of `key` on `focus`.
    pub fn set_cursor(&mut self, key: &ObjectKey, focus: ChainFocus) {
        self.adopt(key);
        self.cursor = Some(focus);
    }

    /// Unfolds or folds the group of the "Why?" of `key`.
    pub fn toggle_group(&mut self, key: &ObjectKey) {
        self.adopt(key);
        self.expanded = !self.expanded;
    }

    /// Makes `key` the object of the cursor and of the group (both start over).
    fn adopt(&mut self, key: &ObjectKey) {
        if self.of.as_ref() != Some(key) {
            self.of = Some(key.clone());
            self.cursor = None;
            self.expanded = false;
        }
    }
}

/// What the UI owns about the generic browser: the folded sidebar sections, the
/// sidebar order, the column toggle and the namespace menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindsUi {
    /// The folded sidebar sections: every section of "Resources" and "Custom
    /// resources" starts folded (Triage); a click on its title opens it, or Enter
    /// with the keyboard cursor on it.
    pub folded: BTreeSet<KindCategory>,
    /// The custom resource groups opened by the user (`external-secrets.io`): every
    /// group starts folded.
    pub open_groups: BTreeSet<String>,
    /// Every stop of the sidebar cursor, in order (the keyboard walks through it):
    /// the entries and the section titles; computed from the kinds of each frame.
    pub sidebar_entries: Vec<SidebarStop>,
    /// "Toutes les colonnes": the columns of priority above 0 are shown too.
    pub all_columns: bool,
}

impl Default for KindsUi {
    fn default() -> Self {
        KindsUi {
            folded: KindCategory::ALL.into_iter().collect(),
            open_groups: BTreeSet::new(),
            sidebar_entries: Screen::ALL.map(SidebarStop::Screen).to_vec(),
            all_columns: false,
        }
    }
}

impl KindsUi {
    /// The sidebar stop after (`forward`) or before `current`, staying at both ends.
    pub fn step(&self, current: SidebarStop, forward: bool) -> SidebarStop {
        let Some(position) = self
            .sidebar_entries
            .iter()
            .position(|entry| *entry == current)
        else {
            return self.sidebar_entries.first().copied().unwrap_or(current);
        };
        let next = if forward {
            (position + 1).min(self.sidebar_entries.len().saturating_sub(1))
        } else {
            position.saturating_sub(1)
        };
        self.sidebar_entries.get(next).copied().unwrap_or(current)
    }
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            screen: Screen::default(),
            focus: Region::default(),
            sidebar_cursor: SidebarStop::default(),
            picker: PickerState::default(),
            pods: TableUi::default(),
            external_secrets: TableUi::default(),
            peek: PeekUi::default(),
            chain: ChainUi::default(),
            hidden_chain: ChainUi::default(),
            detail: None,
            window: WindowSize::default(),
            live: LiveUi::default(),
            protected: crate::protected::ProtectedUi::default(),
            port_forward: crate::port_forward::PortForwardUi::default(),
            resources: TableUi::default(),
            kinds: KindsUi::default(),
            why: WhyUi::default(),
            overview: crate::overview::OverviewUi::default(),
            chain_owner: Screen::Pods,
            clock: Clock::default(),
            diagnostic: None,
            language: Locale::default(),
            language_menu: crate::language::LanguageMenu::default(),
            more_menu: false,
            palette: crate::palette::PaletteUi::default(),
            issues: crate::issues::IssuesUi::default(),
            shortcuts_open: false,
            go_pending: None,
            history: Vec::new(),
            show_pending: None,
            chain_copy_pending: None,
            download: None,
            assistant: crate::assistant::AssistantUi::default(),
        }
    }
}

impl UiState {
    /// The state of a table.
    pub fn table(&self, table: TableId) -> &TableUi {
        match table {
            TableId::Pods => &self.pods,
            TableId::ExternalSecrets => &self.external_secrets,
            TableId::Resources => &self.resources,
        }
    }

    /// The state of a table, to change it.
    pub fn table_mut(&mut self, table: TableId) -> &mut TableUi {
        match table {
            TableId::Pods => &mut self.pods,
            TableId::ExternalSecrets => &mut self.external_secrets,
            TableId::Resources => &mut self.resources,
        }
    }

    /// Shows `screen` with its own chain, closed, and the peek closed: a row selection
    /// (a click, j/k) opens it again.
    ///
    /// The host keeps one chain at a time (the last one asked for), so a chain that comes
    /// back is asked for again: the wake loop sends its `RequestChain` once the list of
    /// its kind is loaded. Until then the panel shows "Calcul de la chaîne…".
    ///
    /// Only the Pods table and the ESO view own a chain: on the dashboard and the
    /// generic tables, `chain` keeps the chain of the last of these two (closed), so
    /// that coming back through them never shows the chain of the other screen.
    pub fn show_screen(&mut self, screen: Screen) {
        if self.screen == screen {
            return;
        }
        let owner = if self.screen.has_chain() {
            self.screen
        } else {
            self.chain_owner
        };
        self.screen = screen;
        self.chain_owner = owner;
        if screen.has_chain() && owner != screen {
            std::mem::swap(&mut self.chain, &mut self.hidden_chain);
            self.hidden_chain.copied = None;
            self.chain_owner = screen;
        }
        self.chain.open = false;
        self.peek.open = false;
        self.peek.menu = false;
        // The host keeps one chain: a chain screen asks for its own again (none is
        // asked for while the dashboard or a generic table is shown).
        if screen.has_chain() && self.chain.start.is_some() {
            self.chain.request_sent = false;
        }
        if self.focus == Region::Chain && !self.peek_visible() {
            self.focus = Region::Table;
        }
    }

    /// The table of the screen shown.
    pub fn active_table(&self) -> TableId {
        self.screen.table()
    }

    /// The peek pane (and its chain view) is docked at this window width (from
    /// 1 280 px); below, it is a drawer over the table.
    pub fn chain_docked(&self) -> bool {
        layout::peek_docked(self.window.width as f32)
    }

    /// The width of the rows of `table`: as its resize event measured it, else (before
    /// the first one, a still page) the main panel less the docked peek.
    pub fn table_width(&self, table: TableId) -> f64 {
        let state = self.table(table);
        if state.resized {
            return state.viewport_width;
        }
        let panel = f64::from(layout::main_panel_width(self.window.width as f32));
        if self.peek_visible() && self.chain_docked() {
            panel - f64::from(layout::PEEK_WIDTH)
        } else {
            panel
        }
    }

    /// The peek pane is on screen: opened on a list (the dashboard has none), and no
    /// detail view takes its place. On the Issues screen it is the issue pane: always
    /// there while an issue is highlighted from 1 280 px (docked), a drawer opened by a
    /// selection below.
    pub fn peek_visible(&self) -> bool {
        if self.detail.is_some() || self.screen == Screen::Overview {
            return false;
        }
        if self.screen == Screen::Issues {
            return self.issues.selected.is_some() && (self.peek.open || self.chain_docked());
        }
        self.peek.open
    }

    /// The chain view of the peek is on screen: the chain of a Pod or an
    /// ExternalSecret (`w`); the Why tab of the detail shows it too.
    pub fn chain_visible(&self) -> bool {
        self.peek_visible() && self.chain.open && self.screen.has_chain()
    }

    /// The chain view of the peek of an Application or a Certificate (its "Pourquoi ?")
    /// is on screen.
    pub fn why_visible(&self) -> bool {
        self.peek_visible() && self.chain.open && self.screen.has_why()
    }

    /// When the click guard of the detail ends, while it runs: the detail opened less
    /// than [`CLICK_GUARD`] ago. Until then its protected buttons ("Révéler…", "Shell",
    /// "Terminal") ignore clicks and take no pointer event, because the second click of
    /// the double click that opened the detail lands on them.
    pub fn detail_click_guard_end(&self) -> Option<Instant> {
        let end = self.detail.as_ref()?.opened_at?.checked_add(CLICK_GUARD)?;
        (self.clock.now() < end).then_some(end)
    }

    /// The protected buttons of the detail ignore clicks
    /// ([`Self::detail_click_guard_end`]).
    pub fn detail_click_guarded(&self) -> bool {
        self.detail_click_guard_end().is_some()
    }

    /// The row whose click opened the peek drawer less than [`CLICK_GUARD`] ago. Until
    /// then the clicks in the drawer are ignored, and its double click opens the detail
    /// of that row ([`crate::keys::drawer_double_click`]). `None` once the guard has
    /// passed, and for a docked pane.
    pub fn drawer_click_origin(&self) -> Option<&RowClick> {
        let click = self.chain.row_click.as_ref()?;
        let end = click.at.checked_add(CLICK_GUARD)?;
        let drawer = self.peek_visible() && !self.chain_docked();
        (drawer && self.clock.now() < end).then_some(click)
    }

    /// A chain is on screen (switching context then asks for a confirmation).
    pub fn chain_shown(&self) -> bool {
        self.chain_visible() && self.chain.start.is_some()
    }

    /// Forgets everything that belongs to the context shown, after a context switch:
    /// selections, scroll, chains and dialogs. The window size, the measured viewports,
    /// the filter texts and the saved views of the Pods and External Secrets lists stay
    /// (the UI sends them again to the new host, [`UiState::commands_for_new_context`]);
    /// the generic table starts on "All", as its kind opens again on the new host.
    pub fn reset_for_new_context(&mut self) {
        for table in [TableId::Pods, TableId::ExternalSecrets, TableId::Resources] {
            let current = self.table_mut(table);
            let view = if table == TableId::Resources {
                ListView::All
            } else {
                current.view
            };
            *current = TableUi {
                filter_draft: std::mem::take(&mut current.filter_draft),
                view,
                viewport_height: current.viewport_height,
                viewport_width: current.viewport_width,
                resized: current.resized,
                ..TableUi::default()
            };
        }
        self.chain = ChainUi::default();
        self.hidden_chain = ChainUi::default();
        self.peek = PeekUi::default();
        self.detail = None;
        // The tab and the folded groups stay; the issues belonged to the context.
        self.issues = crate::issues::IssuesUi {
            tab: self.issues.tab,
            folded: std::mem::take(&mut self.issues.folded),
            ..crate::issues::IssuesUi::default()
        };
        self.live = LiveUi::default();
        self.protected = crate::protected::ProtectedUi::default();
        self.port_forward = crate::port_forward::PortForwardUi::default();
        // The places and the pending palette actions belonged to the previous context.
        self.history.clear();
        self.show_pending = None;
        self.chain_copy_pending = None;
        // The panel, its draft and the turn counter stay; a test of the settings dialog
        // asked the previous host, and a copied code block was of its conversation.
        if let Some(settings) = self.assistant.settings.as_mut() {
            settings.testing = false;
        }
        self.assistant.copied = None;
        if self.focus == Region::Chain || self.focus == Region::Detail {
            self.focus = Region::Table;
        }
        // The pick is done: the picker closes, and the first pick of a start with no
        // context ends that state.
        self.picker = PickerState::default();
    }

    /// What the new host of a context switch must hear again so that the lists show
    /// what their filter rows say: the filter text and the saved view of the Pods and
    /// External Secrets lists (a new host starts on no filter and "All").
    pub fn commands_for_new_context(&self) -> Vec<(TableId, kd_api::Command)> {
        let mut commands = Vec::new();
        for table in [TableId::Pods, TableId::ExternalSecrets] {
            let state = self.table(table);
            if !state.filter_draft.is_empty() {
                commands.push((
                    table,
                    kd_api::Command::SetFilter {
                        table,
                        text: state.filter_draft.clone(),
                    },
                ));
            }
            if state.view != ListView::All {
                commands.push((
                    table,
                    kd_api::Command::SetView {
                        table,
                        view: state.view,
                    },
                ));
            }
        }
        commands
    }

    /// The place shown now: the screen and the detail open over it.
    pub fn place(&self) -> Place {
        Place {
            screen: self.screen,
            detail: self.detail.as_ref().map(|detail| detail.key.clone()),
        }
    }

    /// Records that a navigation left `before`: it goes to the history when the place
    /// shown is another one (the oldest place goes beyond [`HISTORY_LIMIT`]).
    pub fn note_navigation(&mut self, before: Place) {
        if self.place() == before {
            return;
        }
        self.history.push(before);
        if self.history.len() > HISTORY_LIMIT {
            let extra = self.history.len() - HISTORY_LIMIT;
            self.history.drain(..extra);
        }
    }

    /// The regions that exist right now, in Tab order.
    pub fn available_regions(&self) -> Vec<Region> {
        Region::ORDER
            .into_iter()
            .filter(|region| match region {
                Region::Sidebar => true,
                // The detail view takes the place of the table.
                Region::Table => self.detail.is_none(),
                Region::Chain => self.peek_visible(),
                Region::Detail => self.detail.is_some(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;

    fn key(name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::Pod, "default", name)
    }

    #[test]
    fn digits_map_to_regions() {
        assert_eq!(Region::from_digit(1), Some(Region::Sidebar));
        assert_eq!(Region::from_digit(2), Some(Region::Table));
        assert_eq!(Region::from_digit(4), Some(Region::Detail));
        assert_eq!(Region::from_digit(0), None);
        assert_eq!(Region::from_digit(5), None);
    }

    #[test]
    fn only_open_regions_are_available() {
        let mut ui = UiState::default();
        assert_eq!(ui.available_regions(), vec![Region::Sidebar, Region::Table]);
        ui.chain.open = true;
        assert_eq!(
            ui.available_regions(),
            vec![Region::Sidebar, Region::Table],
            "the chain view lives in the peek"
        );
        ui.peek.open = true;
        assert_eq!(
            ui.available_regions(),
            vec![Region::Sidebar, Region::Table, Region::Chain]
        );
        assert!(ui.chain_visible());
        ui.show_screen(Screen::Overview);
        assert!(!ui.peek_visible(), "showing a screen closes the peek");
    }

    #[test]
    fn the_detail_takes_the_place_of_the_table_and_the_chain() {
        let mut ui = UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        };
        ui.peek.open = true;
        ui.chain.open = true;
        assert!(ui.chain_visible());
        ui.detail = Some(DetailUi::new(key("a"), DetailTab::Overview, Region::Table));
        assert!(ui.detail.is_some());
        assert!(!ui.chain_visible());
        assert!(!ui.peek_visible());
        assert!(ui.peek.open, "the peek comes back when the detail closes");
        assert_eq!(
            ui.available_regions(),
            vec![Region::Sidebar, Region::Detail]
        );
        ui.reset_for_new_context();
        assert!(ui.detail.is_none());
        assert!(
            ui.detail
                .as_ref()
                .is_none_or(|detail| detail.tabs().is_empty())
        );
    }

    #[test]
    fn a_pending_selection_wins_until_the_core_echoes_it() {
        let mut table = TableUi {
            pending_selection: Some(PendingSelection {
                key: Some(key("b")),
                sent_at_view_gen: 10,
            }),
            ..TableUi::default()
        };
        assert_eq!(table.displayed_selection(Some(&key("a"))), Some(key("b")));
        table.reconcile_selection(Some(&key("a")), 11);
        assert!(table.pending_selection.is_some());
        table.reconcile_selection(Some(&key("b")), 11);
        assert!(table.pending_selection.is_none());
        assert_eq!(table.displayed_selection(Some(&key("b"))), Some(key("b")));
    }

    #[test]
    fn a_pending_selection_expires_after_a_few_views() {
        let mut table = TableUi {
            pending_selection: Some(PendingSelection {
                key: Some(key("b")),
                sent_at_view_gen: 10,
            }),
            ..TableUi::default()
        };
        table.reconcile_selection(Some(&key("c")), 13);
        assert!(table.pending_selection.is_none());
    }

    #[test]
    fn the_peek_docks_on_wide_windows_only() {
        let mut ui = UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        };
        assert!(ui.chain_docked());
        assert!(!ui.peek_visible(), "no peek before a row is selected");
        ui.window.width = 1_200.0;
        assert!(!ui.chain_docked());
        ui.peek.open = true;
        assert!(ui.peek_visible(), "a drawer under 1 280 px");
        ui.window.width = 1_280.0;
        assert!(ui.chain_docked());
    }

    #[test]
    fn a_new_context_keeps_the_filters_and_the_viewports_only() {
        let mut ui = UiState::default();
        ui.pods.filter_draft = "api".to_string();
        ui.pods.scroll_top = 640.0;
        ui.pods.viewport_height = 500.0;
        ui.pods.resized = true;
        ui.pods.pending_selection = Some(PendingSelection {
            key: Some(key("a")),
            sent_at_view_gen: 3,
        });
        ui.chain.open = true;
        ui.chain.start = Some(key("a"));
        ui.peek.open = true;
        ui.pods.view = ListView::Failing;
        ui.focus = Region::Chain;
        ui.live.confirm_switch = Some("dev".to_string());
        ui.resources.view = ListView::Degraded;
        ui.reset_for_new_context();
        assert_eq!(ui.pods.view, ListView::Failing, "the view is sent again");
        assert_eq!(
            ui.commands_for_new_context(),
            vec![
                (
                    TableId::Pods,
                    kd_api::Command::SetFilter {
                        table: TableId::Pods,
                        text: "api".to_string()
                    }
                ),
                (
                    TableId::Pods,
                    kd_api::Command::SetView {
                        table: TableId::Pods,
                        view: ListView::Failing
                    }
                ),
            ],
            "the new host hears the filter and the view of the Pods list"
        );
        assert_eq!(
            ui.resources.view,
            ListView::All,
            "the generic table opens its kind again on All"
        );
        assert_eq!(ui.peek, PeekUi::default());
        assert_eq!(ui.pods.filter_draft, "api");
        assert_eq!(ui.pods.viewport_height, 500.0);
        assert!(ui.pods.resized);
        assert_eq!(ui.pods.scroll_top, 0.0);
        assert_eq!(ui.pods.pending_selection, None);
        assert_eq!(ui.chain, ChainUi::default());
        assert_eq!(ui.focus, Region::Table);
        assert_eq!(ui.live, LiveUi::default());
        assert!(!ui.chain_shown());
    }

    #[test]
    fn the_default_viewport_fits_the_default_window() {
        let table = TableUi::default();
        // 835 px of page, minus the 44 px filter row and the 32 px header and their
        // lines: 22 rows of 34 px.
        assert_eq!(table.viewport_height, 757.0);
        assert_eq!(crate::table::page_rows(table.viewport_height), 22);
        // The main panel (1440 - 236 sidebar - 8 inset - 2 ring), edge to edge.
        assert_eq!(table.viewport_width, 1194.0);
    }
}
