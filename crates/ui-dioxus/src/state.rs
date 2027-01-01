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
/// first click put under the pointer: the detail it opened, the chain drawer it opened
/// over the table, or the action button of a confirmation popup just opened. For this
/// long, those clicks do not act there.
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

/// A click on a row that covered it: the detail took the place of its list, or the issue
/// pane lies over the issues, under [`kd_tokens::layout::PANE_DOCKED_MIN_WIDTH`].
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
/// The app opens on [`Screen::Overview`] (`main.rs`), and shows it again after each
/// context pick ([`UiState::reset_for_new_context`]); the default state stays on the
/// Pods table, the screen of the reducer tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    /// The Issues screen (Triage frame A1), an entry of the "Cluster" section of the
    /// sidebar ([`crate::issues`]).
    Issues,
    /// The page of what changed ("Ce qui a changé"), the entry after Issues
    /// ([`crate::changes`]).
    Changes,
    /// The page of the access rights ("Droits d'accès"), the first entry of "Access control"
    /// ([`crate::access`]).
    Access,
    /// The page of what the workloads ask for and use ("Dimensionnement"), the first entry of
    /// "Workloads" ([`crate::sizing`]).
    Sizing,
    /// The page of what Trivy Operator and the policy engines found ("Scan results"), after it
    /// when the cluster has one of them ([`crate::scans`]); the palette opens it anyway.
    Scans,
    /// The page of the rules of Kyverno and of Gatekeeper ("Compliance"), after the one of the
    /// scans when the cluster has one of them ([`crate::compliance`]).
    Compliance,
    /// The page of what the NetworkPolicies let through ("Qui peut parler à qui"), the first
    /// entry of "Network" ([`crate::talk`]).
    Talk,
    /// The page "Before an upgrade" ([`crate::upgrade`]). It has no entry of its own: the list
    /// of the Nodes and the palette open it ([`Screen::entry`]).
    Upgrade,
    /// The page "Compare" ([`crate::compare`]). It has no entry of its own either: the list of
    /// the Namespaces and the palette open it.
    Compare,
    /// The page "All my clusters" ([`crate::clusters`]). It has no entry: it is about no cluster
    /// in particular. The list of the contexts and the palette open it.
    Clusters,
    /// The "Vue d'ensemble" dashboard, the first entry of the sidebar: the landing
    /// view.
    Overview,
    /// Screen 2: the Pods table (the Pods entry of "Workloads").
    #[default]
    Pods,
    /// Screens 3 and 4: the ESO view, which the ExternalSecrets entry of the custom
    /// resources opens.
    ExternalSecrets,
    /// The page of the port-forwards of the host (the "Port-forwards" entry of
    /// "Network", [`crate::port_forward`]).
    PortForwards,
    /// The generic table of one kind (Applications and Certificates included: their
    /// tables carry their state, and their "Why?" is in their detail).
    Kind(ResourceId),
}

impl Screen {
    /// The screens whose sidebar entry is there before the discovery, in sidebar order:
    /// the dashboard and Issues ("Cluster"), right-sizing and Pods ("Workloads"), who can talk to
    /// whom and the port-forwards ("Network"), the access rights ("Access control"). The External Secrets view has the entry of its kind, a custom
    /// resource, once the cluster serves it.
    pub const ALL: [Screen; 8] = [
        Screen::Overview,
        Screen::Issues,
        Screen::Changes,
        Screen::Sizing,
        Screen::Pods,
        Screen::Talk,
        Screen::PortForwards,
        Screen::Access,
    ];

    /// The screen whose entry of the sidebar is lit while this one shows: itself, but for the
    /// page "Before an upgrade", which belongs to the Nodes, and for "Compare", which belongs to
    /// the Namespaces.
    pub fn entry(self) -> Screen {
        match self {
            Screen::Upgrade => Screen::Kind(crate::overview::kinds::nodes()),
            Screen::Compare => Screen::Kind(crate::overview::kinds::namespaces()),
            screen => screen,
        }
    }

    /// The table of this screen. The Issues screen, the dashboard and the port-forwards
    /// have none: their commands (the subscriptions, the forwards) carry the generation
    /// of the Pods view.
    pub fn table(self) -> TableId {
        match self {
            Screen::Issues
            | Screen::Changes
            | Screen::Access
            | Screen::Sizing
            | Screen::Scans
            | Screen::Compliance
            | Screen::Talk
            | Screen::Upgrade
            | Screen::Compare
            | Screen::Clusters
            | Screen::Overview
            | Screen::Pods
            | Screen::PortForwards => TableId::Pods,
            Screen::ExternalSecrets => TableId::ExternalSecrets,
            Screen::Kind(_) => TableId::Resources,
        }
    }

    /// The kind whose generic table this screen shows.
    pub fn kind(self) -> Option<ResourceId> {
        match self {
            Screen::Kind(kind) => Some(kind),
            Screen::Issues
            | Screen::Changes
            | Screen::Access
            | Screen::Sizing
            | Screen::Scans
            | Screen::Compliance
            | Screen::Talk
            | Screen::Upgrade
            | Screen::Compare
            | Screen::Clusters
            | Screen::Overview
            | Screen::Pods
            | Screen::ExternalSecrets
            | Screen::PortForwards => None,
        }
    }

    /// Whether this screen has a chain of its own (the Pods table and the ESO view:
    /// `w` opens the Why tab of the drawer of a row); the dashboard and the generic
    /// tables have none.
    pub fn has_chain(self) -> bool {
        matches!(self, Screen::Pods | Screen::ExternalSecrets)
    }

    /// Whether `w` on a row of this screen opens the Why tab of its detail: a screen with a
    /// chain, the lists of the Services, of the Ingresses and of the HTTPRoutes, whose "Why?" is
    /// the way of a request, and those of the autoscalers and of KEDA, whose "Why?" is the road
    /// of a scale-up.
    pub fn has_why(self) -> bool {
        let read_from_its_detail = |kind: kd_api::Kind| {
            kd_api::reach::has_reach(kind) || kd_api::scaling::has_scaling(kind)
        };
        self.has_chain()
            || matches!(self, Screen::Kind(id) if read_from_its_detail(kd_api::Kind::Resource(id)))
    }

    /// Whether this screen shows rows of a table (the keys of a list move through
    /// them): not the dashboard, the Issues screen (its own list) or the page of the
    /// port-forwards.
    pub fn has_table(self) -> bool {
        !matches!(
            self,
            Screen::Issues
                | Screen::Changes
                | Screen::Access
                | Screen::Sizing
                | Screen::Scans
                | Screen::Compliance
                | Screen::Talk
                | Screen::Upgrade
                | Screen::Compare
                | Screen::Clusters
                | Screen::Overview
                | Screen::PortForwards
        )
    }
}

/// A stop of the keyboard cursor of the sidebar: an entry (its screen), the title of a
/// section or the caption of a custom resource group, which Enter (or → and ←) opens
/// and folds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SidebarStop {
    /// The entry of a screen.
    Screen(Screen),
    /// The title of a section.
    Section(KindCategory),
    /// The caption of a custom resource group of "Custom resources" (its API group,
    /// `external-secrets.io`).
    Group(String),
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
    /// The issue pane of the Issues screen (Cmd+3), when it is on screen.
    Chain,
    /// The detail drawer (Cmd+4), when it is open.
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
    /// The highlight is on "All my clusters", over the rows.
    pub on_wall: bool,
    /// The region that gets the focus back when the picker closes.
    pub return_focus: Region,
    /// Why the last "Open a kubeconfig file…" was refused: its code and parameters
    /// (the path, never the text of the file).
    pub file_error: Option<(kd_api::Code, kd_api::Params)>,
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
    /// The filter field has the keyboard focus (j/k then type into it). On the Issues
    /// screen, whose table is the Pods one, the flag of the Pods table is the focus of
    /// the search field of Issues.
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
    /// The changes of the checked rows sent to the core and not applied yet
    /// ([`crate::checks`]).
    pub pending_checks: Vec<crate::checks::PendingCheck>,
    /// The last row checked or unchecked: ⇧click starts from it.
    pub check_anchor: Option<ObjectKey>,
    /// The run of ⇧↑ ⇧↓ under way.
    pub check_run: Option<crate::checks::CheckRun>,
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
            pending_checks: Vec::new(),
            check_anchor: None,
            check_run: None,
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
/// the pages of the main panel minus the filter row and the header row (and its line).
fn default_viewport_height() -> f64 {
    let chrome = layout::FILTER_BAR_HEIGHT + layout::TABLE_HEADER_HEIGHT + layout::BORDER_WIDTH;
    f64::from(layout::main_body_height(layout::DEFAULT_WINDOW_HEIGHT) - chrome)
}

/// The width of the table of a 1440 px window before the first resize event: the whole
/// main panel (the table runs edge to edge; the docked issue pane takes its own column).
fn default_viewport_width() -> f64 {
    f64::from(layout::main_panel_width(
        layout::DEFAULT_WINDOW_WIDTH,
        layout::SIDEBAR_WIDTH,
    ))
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

/// What the UI owns about the issue pane of the Issues screen ([`Region::Chain`],
/// [`crate::issues`]): docked from 1 280 px, a drawer over the list below.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneUi {
    /// The pane is open as a drawer: a selection opened it; Escape closes it (the issue
    /// stays highlighted). A docked pane shows while an issue is highlighted.
    pub open: bool,
    /// The "⋯" menu of the pane is open.
    pub menu: bool,
}

/// What the UI owns about the "Why?" chain of the core, shown in the Why tab of the
/// detail drawer (its cause banner reads it too). The chain itself comes from the core
/// ([`crate::source::HostData::chain`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChainUi {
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
    /// object, the tab left, another screen).
    pub copied: Option<crate::chain::CopyFormat>,
}

/// How long the detail drawer waits on a generic kind before it asks the cluster for
/// the object the selection moved to: j/k held or pressed fast send one `OpenDetail`,
/// for the row where the selection stops.
pub const FOLLOW_DEBOUNCE: Duration = Duration::from_millis(250);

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

/// What the UI owns about the logs tab of a Pod or of a workload. The lines come from the
/// host ([`crate::source::HostData::logs`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LogsUi {
    /// The Pod chosen among those of a workload; `None`: all of them (or the detail is
    /// that of a Pod).
    pub pod: Option<String>,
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
    /// The container selector, or the Pod selector of a workload, has the keyboard
    /// focus: the keys go to it (its type-ahead), except Escape.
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
            pod: None,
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

/// What the UI owns about the detail drawer of one object, on the right of the list
/// shown. The detail itself comes from the core ([`crate::source::HostData::detail`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DetailUi {
    /// The object shown.
    pub key: ObjectKey,
    /// The tab shown.
    pub tab: DetailTab,
    /// The region that gets the focus back on Escape (the list, or the issue pane).
    pub return_focus: Region,
    /// `RequestYaml` was sent while the YAML tab is open (its text is kept only then).
    pub yaml_requested: bool,
    /// The logs tab.
    pub logs: LogsUi,
    /// The files tab of a Pod.
    pub files: crate::pod_files::FilesUi,
    /// The two tabs of an Argo CD Application.
    pub argo: crate::argo_tabs::ArgoTabs,
    /// The chain of the list as it was before the Why tab asked for the chain of this
    /// object: put back, and asked for again, when the detail closes.
    pub saved_chain: Option<ChainUi>,
    /// When [`crate::keys::open_detail`] opened it. Its protected buttons ignore clicks
    /// for [`CLICK_GUARD`] after that ([`UiState::detail_click_guarded`]). `None`
    /// means no guard (a detail built by a fixture).
    pub opened_at: Option<Instant>,
    /// The "⋯" menu of the header of the drawer is open.
    pub menu: bool,
    /// The "⋯" menu of the actions of the Why tab is open.
    pub why_menu: bool,
    /// The menu "Change the mode" of a rule is open ([`crate::compliance::order`]).
    pub mode_menu: bool,
    /// "Copier la chaîne" (the banner, the menu, `y`) or "Copier le nom" copied:
    /// "Copié dans le presse-papiers" shows until another tab or object.
    pub copied: bool,
    /// The object fails (its status, a cause in the chain the app holds for it, the
    /// "Why?" of an Application or a Certificate): its Why tab shows. Noted from the
    /// render before each key and click ([`crate::ui::detail::note_failing`]); a detail
    /// opened on its Why tab starts with it.
    pub failing: bool,
    /// The `OpenDetail` of this object waits until then, for the table of the list
    /// ([`FOLLOW_DEBOUNCE`]): the selection of a generic list moved the drawer, and its
    /// detail is a request to the cluster. `None`: asked for already.
    pub due: Option<(Instant, TableId)>,
    /// The object is being deleted: its Why tab says what keeps it, whatever its kind (noted
    /// with [`DetailUi::failing`]).
    pub leaving: bool,
    /// The host followed the road of its scale-up: its Why tab says where it stops, for a
    /// workload that has none otherwise (noted with [`DetailUi::failing`]).
    pub scales: bool,
    /// The Pod waits for room on a Node, and the chain of the core has no other cause: its Why
    /// tab says why no Node takes it (noted with [`DetailUi::failing`]).
    pub waits: bool,
    /// The object left the cluster while its detail stayed open: the keys of its actions say
    /// so (noted with [`DetailUi::failing`]).
    pub gone: bool,
    /// The YAML tab edits the object ("Éditer", ⌘E): its draft and its check
    /// ([`crate::edit`]). `None`: the tab is read only.
    pub edit: Option<crate::edit::EditUi>,
    /// The changes of a Helm release: the one being prepared, in the place of its Overview.
    pub release: crate::release_changes::ReleasePage,
    /// The two charts of its CPU and memory.
    pub usage: UsageUi,
    /// The cluster has reports of a scanner: a workload has its tab "Scans" (noted with
    /// [`DetailUi::failing`]).
    pub scanned: bool,
    /// The lines unfolded in that tab ([`crate::scans::tab`]).
    pub scans: BTreeSet<String>,
}

/// What is chosen on the charts of the CPU and memory of a detail (M4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsageUi {
    /// The reading the arrows marked, on both charts.
    pub mark: Option<kd_api::UnixMillis>,
    /// The readings are shown as a table (`t`).
    pub table: bool,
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
            files: crate::pod_files::FilesUi::default(),
            argo: crate::argo_tabs::ArgoTabs::default(),
            saved_chain: None,
            opened_at: None,
            menu: false,
            why_menu: false,
            mode_menu: false,
            copied: false,
            failing: false,
            leaving: false,
            scales: false,
            waits: false,
            gone: false,
            due: None,
            edit: None,
            release: crate::release_changes::ReleasePage::default(),
            usage: UsageUi::default(),
            scanned: false,
            scans: BTreeSet::new(),
        }
    }

    /// Whether a text field of the drawer has the focus and types the keys: the search
    /// or the container selector of the Logs tab, the editor of the YAML tab, the path or
    /// the container selector of the Files tab, the filter of what an Application deploys.
    pub fn typing(&self) -> bool {
        match self.tab {
            DetailTab::Logs => self.logs.search.focused || self.logs.container_focused,
            DetailTab::Yaml => self.edit.as_ref().is_some_and(|edit| edit.focused),
            DetailTab::Files => self.files.typing(),
            DetailTab::Resources => self.argo.filter_focused,
            DetailTab::Overview => crate::release_changes::typing(self),
            _ => false,
        }
    }

    /// Whether its "Why?" comes with its detail, with no chain asked for: an object of the
    /// generic browser, any object that is being deleted, and a Pod that waits for room.
    pub fn why_comes_with_it(&self) -> bool {
        self.leaving || self.waits || matches!(self.key.kind, kd_api::Kind::Resource(_))
    }

    /// The tabs of the object, in order, as [`DetailUi::failing`] last noted it.
    pub fn tabs(&self) -> Vec<DetailTab> {
        self.tabs_when(self.failing, self.leaving || self.scales || self.waits)
    }

    /// The tabs of the object, in order, when it fails or not: Why only for a kind with
    /// a cause analysis, while it fails, or while it is the tab shown (the tab never
    /// goes away under the user when the object recovers). An object that is being deleted, a
    /// workload whose scale-up is followed and a Pod that waits for room (`explained`) have it.
    /// What runs images has "Scans" before its Events, where a scanner writes reports, or
    /// while it is the tab shown.
    pub fn tabs_when(&self, failing: bool, explained: bool) -> Vec<DetailTab> {
        let mut tabs = if explained {
            DetailTab::for_deleted(self.key.kind)
        } else {
            DetailTab::for_object(self.key.kind, failing || self.tab == DetailTab::Why)
        };
        if DetailTab::has_scans(self.key.kind) && (self.scanned || self.tab == DetailTab::Scans) {
            let events = tabs.iter().position(|tab| *tab == DetailTab::Events);
            tabs.insert(events.unwrap_or(tabs.len()), DetailTab::Scans);
        }
        tabs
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
    /// What the page of the access rights asked, when it is that screen: the rights of an
    /// account are one place, the answer they were opened from another one.
    pub access: Option<crate::access::Left>,
    /// What the page "Who can talk to whom" asked, when it is that screen: as above.
    pub talk: Option<crate::talk::Left>,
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
    /// What hid the row was cleared, or the user has limited the list since: nothing more is.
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
    /// The last text copied from the page, for "Copié dans le presse-papiers" next to its
    /// button.
    pub copied: Option<CopiedText>,
}

/// A text copied from the page. The note next to its button is about this text: another one
/// that takes its place is not in the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiedText {
    /// The id of the element that showed it.
    pub id: String,
    /// The text. For a page copied in Markdown, too long to write again at each render, the
    /// reading it shows; what changes the page itself clears the note.
    pub text: String,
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
    /// The issue pane of the Issues screen.
    pub pane: PaneUi,
    /// The chain of the screen shown (the Why tab of the drawer, the cause banner).
    pub chain: ChainUi,
    /// The chain of the other screen, kept while that screen is hidden: each
    /// screen has its own chain, so the ESO view never shows the chain of a Pod, and
    /// the Pods screen never shows the chain of an ExternalSecret.
    pub hidden_chain: ChainUi,
    /// The detail, when open: a page in the place of the screen it was opened from.
    pub detail: Option<DetailUi>,
    /// The row whose click covered its list (a detail, the issue pane over the issues),
    /// and when. The second click of a double click on that row lands there
    /// ([`UiState::drawer_click_origin`]).
    pub row_click: Option<RowClick>,
    /// The window content size (root resize events).
    pub window: WindowSize,
    /// The live connection dialogs.
    pub live: LiveUi,
    /// The protected actions: the exec waiting for its detail, the container chooser,
    /// the confirmation field.
    pub protected: crate::protected::ProtectedUi,
    /// The values of a Secret: the "Copié" note of a copied value.
    pub secret_values: crate::secret_values::SecretValuesUi,
    /// The content of a Helm release: the part shown, the "Copié" note.
    pub release: crate::helm::ReleaseUi,
    /// The changes of releases that ended and were told ([`crate::release_changes::tell`]).
    pub changes_told: Vec<kd_api::helm_change::ChangeId>,
    /// The versions of a Deployment: the one whose changes are unfolded.
    pub rollout: crate::rollout::RolloutUi,
    /// The port-forwards: the fields of the dialog, the cursor and the unfolded row of
    /// their page.
    pub port_forward: crate::port_forward::PortForwardUi,
    /// The generic table of the open kind.
    pub resources: TableUi,
    /// The serial of the last change of the checked rows sent, one counter for every
    /// list. Never reset: the core ignores a serial it already saw.
    pub check_serial: u64,
    /// The namespaces picked for every namespaced list (empty: every namespace): the
    /// Pods, the External Secrets, the generic tables of the namespaced kinds (Events
    /// included) and the Issues screen. One choice, the value of every namespace token
    /// ([`crate::lists::set_namespace`]); it stays on a kind change. It belongs to the
    /// context: saved for it at each pick, picked again when it opens
    /// ([`crate::lists::saved_namespaces`], sent to the new host by
    /// [`UiState::commands_for_new_context`]).
    pub namespace: kd_api::view::NamespaceFilter,
    /// The popover of the namespace token, while it is open
    /// ([`crate::lists::open_namespace_menu`]).
    pub namespace_menu: Option<crate::lists::NamespaceMenu>,
    /// The Prometheus of the context, once the user picked its Service: the charts of the
    /// CPU and memory then go back in time ([`crate::usage_history`]).
    pub prometheus: Option<kd_api::usage_history::PrometheusTarget>,
    /// "Prometheus history…", while it is open ([`crate::prometheus_setting`]).
    pub prometheus_setting: Option<crate::prometheus_setting::PrometheusDraft>,
    /// The period of these charts, the same for every object.
    pub usage_range: kd_api::OverviewRange,
    /// The menu of a row ("⋮", a right-click, ⇧F10), while it is open
    /// ([`crate::row_menu`]): one at a time in the app.
    pub row_menu: Option<crate::row_menu::RowMenu>,
    /// What the UI owns about the generic browser (sidebar sections).
    pub kinds: KindsUi,
    /// The columns shown in each list and the column chooser, while it is open
    /// ([`crate::columns`]). Kept for the session, across a context switch.
    pub columns: crate::columns::ColumnsUi,
    /// The keyboard cursor and the unfolded group of the "Why?" of an Application or a
    /// Certificate.
    pub why: WhyUi,
    /// What the UI owns about the dashboard (range, keyboard cursor).
    pub overview: crate::overview::OverviewUi,
    /// The screen whose chain is in `chain` while a screen without chain (the
    /// dashboard, a generic table) is shown: the Pods table or the ESO view.
    pub chain_owner: Screen,
    /// The clock of the click guards (the system clock; the tests set the time).
    pub clock: Clock,
    /// The keyboard the keycaps are written for.
    pub keyboard: crate::keycaps::Keyboard,
    /// The preview of the diagnostic report, while it is open.
    pub diagnostic: Option<DiagnosticUi>,
    /// The incident report, while its dialog is open ([`crate::incident`]).
    pub incident: Option<Box<crate::incident::IncidentUi>>,
    /// The language of the UI: each render builds its catalog in it. [`crate::ui::App`]
    /// starts it from the locale of the catalog it is launched with.
    pub language: Locale,
    /// The language menu of the sidebar foot.
    pub language_menu: crate::language::LanguageMenu,
    /// The "⋯" menu of the sidebar foot ("Diagnostic report…") is open.
    pub more_menu: bool,
    /// The notifications of the new problems: on or off; `None` where the system has none,
    /// and the "⋯" menu no switch ([`crate::notify`]).
    pub notifications: Option<bool>,
    /// The newer versions of the app: their switch in the "⋯" menu, and the one the sidebar
    /// foot shows ([`crate::new_version`]).
    pub new_version: crate::new_version::NewVersionUi,
    /// The command palette (⌘K).
    pub palette: crate::palette::PaletteUi,
    /// The Issues screen: its tab, the highlighted issue, the folded groups, its pane.
    pub issues: crate::issues::IssuesUi,
    /// The page of what changed ([`crate::changes`]).
    pub changes: crate::changes::ChangesUi,
    /// The page of the access rights ([`crate::access`]).
    pub access: crate::access::AccessUi,
    /// The page of what the workloads ask for and use ([`crate::sizing`]).
    pub sizing: crate::sizing::SizingUi,
    /// The page of what the NetworkPolicies let through ([`crate::talk`]).
    pub talk: crate::talk::TalkUi,
    /// The page "Before an upgrade" ([`crate::upgrade`]).
    pub upgrade: crate::upgrade::UpgradeUi,
    /// The page "Scan results" ([`crate::scans`]).
    pub scans: crate::scans::ScansUi,
    /// The page "Compliance" ([`crate::compliance`]).
    pub compliance: crate::compliance::ComplianceUi,
    /// The page "Compare" ([`crate::compare`]).
    pub compare: crate::compare::CompareUi,
    /// The page "All my clusters" ([`crate::clusters`]).
    pub clusters: crate::clusters::ClustersUi,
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
    /// The mode, light or dark: the one of the system, or the one the user chose.
    pub light: crate::light::LightUi,
    /// The sidebar: open, or folded to a rail (`b`).
    pub fold: crate::frame::SidebarFold,
    /// The charts of the Overview: what is pointed at, what is pinned, which one is a table.
    pub marks: crate::overview::marks::MarksUi,
    /// The cluster assistant panel (⌘J): open or not, the draft, the turn counter, the
    /// settings dialog. Kept across context switches (the conversation itself is in
    /// the host data).
    pub assistant: crate::assistant::AssistantUi,
    /// The panel of the shells: its tabs, the one shown, who has the keyboard. Never what a
    /// terminal shows.
    pub shells: crate::shell_panel::ShellPanelUi,
    /// The image the last debug container started with, whatever the context; `None`: the
    /// default one ([`crate::debug_shell::image`]).
    pub debug_image: Option<String>,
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

/// What the UI owns about the "Why?" of an Application, a Certificate, a Service, an
/// Ingress or an HTTPRoute (the Why tab of its detail, the pane of the Issues screen).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WhyUi {
    /// The object the keyboard cursor and the unfolded group below belong to: they
    /// start over on another object.
    pub of: Option<ObjectKey>,
    /// The node or group header with the keyboard focus; `None` means the start.
    pub cursor: Option<ChainFocus>,
    /// The folded resources (Argo CD), Challenges (cert-manager), or Pods of a Service are
    /// unfolded.
    pub expanded: bool,
    /// "Autres pistes" of a Service, an Ingress or an HTTPRoute is unfolded.
    pub leads: bool,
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

    /// Whether "Autres pistes" of the "Why?" of `key` is unfolded.
    pub fn leads_for(&self, key: &ObjectKey) -> bool {
        self.leads && self.of.as_ref() == Some(key)
    }

    /// Unfolds or folds "Autres pistes" of the "Why?" of `key`.
    pub fn toggle_leads(&mut self, key: &ObjectKey) {
        self.adopt(key);
        self.leads = !self.leads;
    }

    /// Makes `key` the object of the cursor and of the group (both start over).
    fn adopt(&mut self, key: &ObjectKey) {
        if self.of.as_ref() != Some(key) {
            self.of = Some(key.clone());
            self.cursor = None;
            self.expanded = false;
            self.leads = false;
        }
    }
}

/// What the UI owns about the generic browser: the folded sidebar sections, the
/// sidebar order, the column toggle and the namespace menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KindsUi {
    /// The folded sidebar sections: every section starts open (as in Lens); a click on
    /// its title folds it, or Enter with the keyboard cursor on it. The folds stay for
    /// the session, across context switches.
    pub folded: BTreeSet<KindCategory>,
    /// The custom resource groups opened by the user (`external-secrets.io`): every
    /// group starts folded; a click on its caption opens or folds it, or Enter with the
    /// keyboard cursor on it.
    pub open_groups: BTreeSet<String>,
    /// Every stop of the sidebar cursor, in order (the keyboard walks through it):
    /// the entries, the section titles and the group captions; computed from the kinds
    /// of each frame.
    pub sidebar_entries: Vec<SidebarStop>,
}

impl Default for KindsUi {
    fn default() -> Self {
        KindsUi {
            folded: BTreeSet::new(),
            open_groups: BTreeSet::new(),
            // The stops before the discovery: each section title before its entries.
            sidebar_entries: vec![
                SidebarStop::Section(KindCategory::Cluster),
                SidebarStop::Screen(Screen::Overview),
                SidebarStop::Screen(Screen::Issues),
                SidebarStop::Screen(Screen::Changes),
                SidebarStop::Section(KindCategory::Workloads),
                SidebarStop::Screen(Screen::Sizing),
                SidebarStop::Screen(Screen::Pods),
                SidebarStop::Section(KindCategory::Network),
                SidebarStop::Screen(Screen::Talk),
                SidebarStop::Screen(Screen::PortForwards),
                SidebarStop::Section(KindCategory::Access),
                SidebarStop::Screen(Screen::Access),
            ],
        }
    }
}

impl KindsUi {
    /// The sidebar stop after (`forward`) or before `current`, staying at both ends.
    pub fn step(&self, current: &SidebarStop, forward: bool) -> SidebarStop {
        let Some(position) = self
            .sidebar_entries
            .iter()
            .position(|entry| entry == current)
        else {
            return self
                .sidebar_entries
                .first()
                .cloned()
                .unwrap_or_else(|| current.clone());
        };
        let next = if forward {
            (position + 1).min(self.sidebar_entries.len().saturating_sub(1))
        } else {
            position.saturating_sub(1)
        };
        self.sidebar_entries
            .get(next)
            .cloned()
            .unwrap_or_else(|| current.clone())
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
            pane: PaneUi::default(),
            chain: ChainUi::default(),
            hidden_chain: ChainUi::default(),
            detail: None,
            row_click: None,
            window: WindowSize::default(),
            live: LiveUi::default(),
            protected: crate::protected::ProtectedUi::default(),
            debug_image: None,
            secret_values: crate::secret_values::SecretValuesUi::default(),
            release: crate::helm::ReleaseUi::default(),
            changes_told: Vec::new(),
            rollout: crate::rollout::RolloutUi::default(),
            port_forward: crate::port_forward::PortForwardUi::default(),
            resources: TableUi::default(),
            check_serial: 0,
            namespace: kd_api::view::NamespaceFilter::all(),
            namespace_menu: None,
            prometheus: None,
            prometheus_setting: None,
            usage_range: kd_api::OverviewRange::Hour,
            row_menu: None,
            kinds: KindsUi::default(),
            columns: crate::columns::ColumnsUi::default(),
            why: WhyUi::default(),
            overview: crate::overview::OverviewUi::default(),
            chain_owner: Screen::Pods,
            clock: Clock::default(),
            keyboard: crate::keycaps::Keyboard::default(),
            diagnostic: None,
            incident: None,
            language: Locale::default(),
            language_menu: crate::language::LanguageMenu::default(),
            more_menu: false,
            notifications: None,
            new_version: crate::new_version::NewVersionUi::default(),
            palette: crate::palette::PaletteUi::default(),
            issues: crate::issues::IssuesUi::default(),
            changes: crate::changes::ChangesUi::default(),
            access: crate::access::AccessUi::default(),
            sizing: crate::sizing::SizingUi::default(),
            talk: crate::talk::TalkUi::default(),
            upgrade: crate::upgrade::UpgradeUi::default(),
            scans: crate::scans::ScansUi::default(),
            compliance: crate::compliance::ComplianceUi::default(),
            compare: crate::compare::CompareUi::default(),
            clusters: crate::clusters::ClustersUi::default(),
            shortcuts_open: false,
            go_pending: None,
            history: Vec::new(),
            show_pending: None,
            chain_copy_pending: None,
            download: None,
            light: crate::light::LightUi::default(),
            fold: crate::frame::SidebarFold::default(),
            marks: crate::overview::marks::MarksUi::default(),
            assistant: crate::assistant::AssistantUi::default(),
            shells: crate::shell_panel::ShellPanelUi::default(),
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

    /// The user has just limited a list (a text, a view, namespaces): the row that waits for it
    /// ([`ShowPending`]) no longer clears anything.
    pub fn keep_limits(&mut self) {
        if let Some(pending) = self.show_pending.as_mut() {
            pending.cleared = true;
        }
    }

    /// Takes from `current` what comes from the host, the system or a watch, whatever the user
    /// does: a state kept aside would bring back what it was. A new field they write goes here.
    pub fn keep_host_facts(&mut self, current: &UiState) {
        self.changes_told.clone_from(&current.changes_told);
        self.new_version = current.new_version;
        self.window = current.window;
        self.light.system = current.light.system;
        self.debug_image.clone_from(&current.debug_image);
        // A panel folded to show another screen stays folded.
        let tall = self.shells.tall;
        self.shells.clone_from(&current.shells);
        self.shells.tall &= tall;
    }

    /// Shows `screen` with its own chain, and the issue pane closed.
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
        // The search field of Issues (the flag of its table, the Pods one) goes with
        // its screen: the Pods list does not start in a text field.
        if self.screen == Screen::Issues {
            self.pods.filter_focused = false;
            self.issues.reveal = false;
        }
        let owner = if self.screen.has_chain() {
            self.screen
        } else {
            self.chain_owner
        };
        self.screen = screen;
        self.chain_owner = owner;
        // An enlarged panel of shells would hide it.
        self.shells.tall = false;
        // "Copied" was about the page that is left.
        self.live.copied = None;
        // The popovers of the namespace token and of the columns, and the menu of a row,
        // belong to the screen they opened on.
        self.namespace_menu = None;
        self.access.menu = None;
        self.talk.menu = None;
        self.compare.menu = None;
        self.columns.menu = None;
        self.row_menu = None;
        // A group action not asked for yet was about the list that is left.
        self.protected.group.wanted = None;
        // What the pointer was on goes away without a word when the keyboard changes the
        // screen: the Overview would come back at a moment nobody points at. A pin stays.
        self.marks.clear();
        if screen.has_chain() && owner != screen {
            std::mem::swap(&mut self.chain, &mut self.hidden_chain);
            self.hidden_chain.copied = None;
            self.chain_owner = screen;
        }
        self.pane.open = false;
        self.pane.menu = false;
        self.row_click = None;
        // The host keeps one chain: a chain screen asks for its own again (none is
        // asked for while the dashboard or a generic table is shown).
        if screen.has_chain() && self.chain.start.is_some() {
            self.chain.request_sent = false;
        }
        if self.focus == Region::Chain && !self.pane_visible() {
            self.focus = Region::Table;
        }
    }

    /// The table of the screen shown.
    pub fn active_table(&self) -> TableId {
        self.screen.table()
    }

    /// The issue pane is docked beside the issues at this window width (from 1 280 px);
    /// below, it lies over them.
    pub fn pane_docked(&self) -> bool {
        layout::pane_docked(self.window.width as f32)
    }

    /// The list (or the screen shown) is not drawn: a detail is in its place.
    pub fn list_covered(&self) -> bool {
        self.detail.is_some()
    }

    /// The width of the rows of `table`: as its resize event measured it, else (before
    /// the first one, a still page) the one of the page.
    pub fn table_width(&self, table: TableId) -> f64 {
        let state = self.table(table);
        if state.resized {
            state.viewport_width
        } else {
            self.page_width()
        }
    }

    /// The width of the main panel, less the issue pane docked beside it.
    pub fn page_width(&self) -> f64 {
        let panel = f64::from(layout::main_panel_width(
            self.window.width as f32,
            crate::frame::sidebar_width(self),
        ));
        if self.pane_docked() && self.pane_visible() {
            panel - f64::from(layout::ISSUE_PANE_WIDTH)
        } else {
            panel
        }
    }

    /// The issue pane of the Issues screen is on screen: always there while an issue
    /// is highlighted from 1 280 px (docked), a drawer opened by a selection below. Not
    /// under a detail, which covers the screen.
    pub fn pane_visible(&self) -> bool {
        self.detail.is_none()
            && self.screen == Screen::Issues
            && self.issues.selected.is_some()
            && (self.pane.open || self.pane_docked())
    }

    /// When the click guard of the detail ends, while it runs: the detail opened less
    /// than [`CLICK_GUARD`] ago. Until then its buttons that act at once ("Afficher les
    /// valeurs", "Shell", "Terminal") ignore clicks and take no pointer event, because
    /// the second click of the double click that opened the detail lands on them.
    pub fn detail_click_guard_end(&self) -> Option<Instant> {
        let end = self.detail.as_ref()?.opened_at?.checked_add(CLICK_GUARD)?;
        (self.clock.now() < end).then_some(end)
    }

    /// The protected buttons of the detail ignore clicks
    /// ([`Self::detail_click_guard_end`]).
    pub fn detail_click_guarded(&self) -> bool {
        self.detail_click_guard_end().is_some()
    }

    /// The row whose click covered it (a detail in the place of its list, the issue pane
    /// over the issues) less than [`CLICK_GUARD`] ago. Until then the clicks there are
    /// ignored, and a double click is the row's own ([`crate::keys::drawer_double_click`]).
    /// `None` once the guard has passed, and for a docked pane.
    pub fn drawer_click_origin(&self) -> Option<&RowClick> {
        let click = self.row_click.as_ref()?;
        let end = click.at.checked_add(CLICK_GUARD)?;
        let covered = self.list_covered() || (self.pane_visible() && !self.pane_docked());
        (covered && self.clock.now() < end).then_some(click)
    }

    /// A chain is on screen: the Why tab of the drawer shows the chain of its object
    /// (switching context then asks for a confirmation).
    pub fn chain_shown(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            detail.tab == DetailTab::Why && self.chain.start.as_ref() == Some(&detail.key)
        })
    }

    /// Forgets everything that belongs to the context shown, after a context switch:
    /// selections, scroll, chains, dialogs and the namespaces picked (the caller picks
    /// those saved for the new context). The window size, the measured viewports, the
    /// filter texts and the saved views of the Pods and External Secrets lists stay (the
    /// UI sends them again to the new host, [`UiState::commands_for_new_context`]); the
    /// generic table starts on "All". The
    /// new context opens on its Overview, the landing view (a kind shown before may not
    /// exist there).
    pub fn reset_for_new_context(&mut self) {
        self.show_screen(Screen::Overview);
        self.sidebar_cursor = Screen::Overview.into();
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
        self.pane = PaneUi::default();
        // The seats of the Nodes are those of the context that was left.
        self.marks = crate::overview::marks::MarksUi::default();
        self.detail = None;
        self.row_click = None;
        // The namespaces belong to the context: the caller picks those saved for the
        // new one.
        self.namespace = kd_api::view::NamespaceFilter::all();
        self.namespace_menu = None;
        // So does the Prometheus.
        self.prometheus = None;
        self.prometheus_setting = None;
        // The columns chosen stay (they belong to the lists, not to the context).
        self.columns.menu = None;
        self.row_menu = None;
        // The tab, the folded groups and the search stay; the issues belonged to the
        // context.
        self.issues = crate::issues::IssuesUi {
            tab: self.issues.tab,
            folded: std::mem::take(&mut self.issues.folded),
            search: std::mem::take(&mut self.issues.search),
            ..crate::issues::IssuesUi::default()
        };
        self.changes = self.changes.for_new_context();
        self.access = self.access.for_new_context();
        self.sizing = crate::sizing::SizingUi::default();
        self.talk = crate::talk::TalkUi::default();
        self.upgrade = crate::upgrade::UpgradeUi::default();
        self.scans = crate::scans::ScansUi::default();
        self.compliance = crate::compliance::ComplianceUi::default();
        self.compare = self.compare.for_new_context();
        self.clusters = self.clusters.for_new_context();
        self.live = LiveUi::default();
        self.protected = crate::protected::ProtectedUi::default();
        self.port_forward = crate::port_forward::PortForwardUi::default();
        self.shells = self.shells.for_new_context();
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
    /// what their filter rows say: the namespaces picked (those saved for the new
    /// context), for every namespaced list ([`crate::lists::namespace_commands`]), then
    /// the filter text and the saved view of the Pods and External Secrets lists (a new
    /// host starts on every namespace, no filter and "All").
    pub fn commands_for_new_context(&self) -> Vec<(TableId, kd_api::Command)> {
        let mut commands = Vec::new();
        if !self.namespace.is_all() {
            commands.extend(crate::lists::namespace_commands(&self.namespace));
        }
        for table in [TableId::Pods, TableId::ExternalSecrets] {
            let state = self.table(table);
            if !state.filter_draft.is_empty() {
                commands.push((
                    table,
                    crate::lists::filter_command(table, state.filter_draft.clone(), self.language),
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
            access: (self.screen == Screen::Access).then(|| crate::access::Left::of(&self.access)),
            talk: (self.screen == Screen::Talk).then(|| crate::talk::Left::of(&self.talk)),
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
                Region::Table => !self.list_covered(),
                Region::Chain => self.pane_visible(),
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

    /// An object that is being deleted has its "Why?" whatever its kind, after its Overview,
    /// and nothing is asked for it.
    #[test]
    fn an_object_being_deleted_has_its_why() {
        for kind in [Kind::ConfigMap, Kind::Secret, Kind::Pod] {
            let object = ObjectKey::namespaced(kind, "default", "api");
            let mut detail = DetailUi::new(object, DetailTab::Overview, Region::Table);
            assert!(!detail.tabs().contains(&DetailTab::Why));
            detail.leaving = true;
            assert_eq!(detail.tabs()[..2], [DetailTab::Overview, DetailTab::Why]);
            assert!(detail.why_comes_with_it());
        }
    }

    #[test]
    fn only_open_regions_are_available() {
        let mut ui = UiState::default();
        assert_eq!(ui.available_regions(), vec![Region::Sidebar, Region::Table]);
        ui.pane.open = true;
        assert_eq!(
            ui.available_regions(),
            vec![Region::Sidebar, Region::Table],
            "the issue pane lives on the Issues screen"
        );
        ui.screen = Screen::Issues;
        ui.issues.selected = Some(kd_api::issues::IssueId("issue".to_string()));
        assert_eq!(
            ui.available_regions(),
            vec![Region::Sidebar, Region::Table, Region::Chain]
        );
        ui.show_screen(Screen::Overview);
        assert!(!ui.pane_visible(), "showing a screen closes the pane");
    }

    #[test]
    fn the_drawer_stays_beside_the_list_and_a_wide_one_covers_it() {
        let mut ui = UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        };
        assert_eq!(ui.available_regions(), vec![Region::Sidebar, Region::Table]);
        // A detail stands in the place of the list.
        ui.detail = Some(DetailUi::new(key("a"), DetailTab::Overview, Region::Table));
        assert!(ui.list_covered());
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

    /// The Why tab of a Pod shows only while it fails; once picked it stays under the
    /// user until another tab is picked. A Deployment never has one.
    /// Without a scanner the tab does not exist; with one, what runs images has it, the object
    /// that is being deleted too.
    #[test]
    fn a_workload_has_its_scans_where_a_scanner_writes_reports() {
        let deployment = ObjectKey::namespaced(
            Kind::Resource(kd_api::resources::ResourceId::of("apps", "deployments")),
            "payments",
            "api",
        );
        let mut detail = DetailUi::new(deployment, DetailTab::Overview, Region::Table);
        assert!(!detail.tabs().contains(&DetailTab::Scans));
        detail.scanned = true;
        assert_eq!(
            detail.tabs(),
            [
                DetailTab::Overview,
                DetailTab::Scans,
                DetailTab::Events,
                DetailTab::Logs,
                DetailTab::Yaml
            ]
        );
        assert!(detail.tabs_when(false, true).contains(&DetailTab::Scans));
        detail.scanned = false;
        detail.tab = DetailTab::Scans;
        assert!(
            detail.tabs().contains(&DetailTab::Scans),
            "it stays while shown"
        );
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "token");
        let mut detail = DetailUi::new(secret, DetailTab::Overview, Region::Table);
        detail.scanned = true;
        assert!(!detail.tabs().contains(&DetailTab::Scans));
    }

    #[test]
    fn the_why_tab_shows_while_the_object_fails() {
        let mut detail = DetailUi::new(key("a"), DetailTab::Overview, Region::Table);
        assert!(!detail.tabs().contains(&DetailTab::Why));
        assert_eq!(
            detail.tabs(),
            vec![
                DetailTab::Overview,
                DetailTab::Events,
                DetailTab::Logs,
                DetailTab::Files,
                DetailTab::Yaml
            ]
        );
        detail.failing = true;
        assert_eq!(detail.tabs(), DetailTab::for_kind(Kind::Pod));
        detail.tab = DetailTab::Why;
        detail.failing = false;
        assert!(
            detail.tabs().contains(&DetailTab::Why),
            "it stays while shown"
        );
        let deployment = ObjectKey::namespaced(
            Kind::Resource(kd_api::resources::ResourceId::of("apps", "deployments")),
            "payments",
            "api",
        );
        let mut detail = DetailUi::new(deployment, DetailTab::Overview, Region::Table);
        detail.failing = true;
        assert!(!detail.tabs().contains(&DetailTab::Why));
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
    fn what_was_pointed_at_does_not_wait_on_the_overview_and_a_pin_does() {
        let marked = |moment| crate::overview::marks::Mark {
            moment: Some(moment),
            ..Default::default()
        };
        let mut ui = UiState {
            screen: Screen::Overview,
            ..UiState::default()
        };
        ui.marks.pin(marked(1));
        ui.marks.point(marked(2));
        ui.show_screen(Screen::Pods);
        ui.show_screen(Screen::Overview);
        assert_eq!(ui.marks.shown(), marked(1));
    }

    #[test]
    fn the_rows_take_the_whole_panel_whether_a_detail_is_open_or_not() {
        let mut ui = UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        };
        assert_eq!(ui.table_width(TableId::ExternalSecrets), 1224.0);
        ui.detail = Some(DetailUi::new(key("a"), DetailTab::Overview, Region::Table));
        assert_eq!(ui.table_width(TableId::ExternalSecrets), 1224.0);
        // The rail gives its room to the list.
        ui.fold = crate::frame::SidebarFold::Folded;
        assert_eq!(ui.table_width(TableId::ExternalSecrets), 1384.0);
        // The issue pane docks from 1 280 px.
        assert!(ui.pane_docked());
        ui.window.width = 1_279.0;
        assert!(!ui.pane_docked(), "over the issues under 1 280 px");
    }

    #[test]
    fn the_issues_have_the_room_beside_their_pane_whatever_a_table_was_measured() {
        let mut ui = UiState {
            screen: Screen::Issues,
            ..UiState::default()
        };
        assert_eq!(ui.page_width(), 1224.0);
        ui.pods.resized = true;
        ui.pods.viewport_width = 1223.0;
        ui.issues.selected = Some(kd_api::IssueId("Deployment:shop/api#cannot_start".into()));
        assert_eq!(ui.page_width(), 772.0);
        assert_eq!(ui.table_width(TableId::Pods), 1223.0);
    }

    /// A context switch keeps the filters and the viewports only, and opens the new
    /// context on its Overview (the landing view); the namespaces are those saved for
    /// the new context, sent to its host first.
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
        ui.chain.start = Some(key("a"));
        ui.pane.open = true;
        ui.pods.view = ListView::Failing;
        ui.focus = Region::Chain;
        ui.live.confirm_switch = Some("dev".to_string());
        ui.resources.view = ListView::Degraded;
        ui.namespace = kd_api::view::NamespaceFilter::one("web");
        ui.namespace_menu = Some(crate::lists::NamespaceMenu::default());
        ui.reset_for_new_context();
        assert_eq!(ui.pods.view, ListView::Failing, "the view is sent again");
        assert!(
            ui.namespace.is_all(),
            "the namespaces belong to the context"
        );
        assert_eq!(ui.namespace_menu, None);
        // The namespaces saved for the new context ([`crate::lists::saved_namespaces`]).
        let web = kd_api::view::NamespaceFilter::from_names(["web", "api"]);
        ui.namespace = web.clone();
        assert_eq!(
            ui.commands_for_new_context(),
            vec![
                (
                    TableId::Pods,
                    kd_api::Command::SetNamespace {
                        table: TableId::Pods,
                        namespace: web.clone()
                    }
                ),
                (
                    TableId::ExternalSecrets,
                    kd_api::Command::SetNamespace {
                        table: TableId::ExternalSecrets,
                        namespace: web.clone()
                    }
                ),
                (
                    TableId::Resources,
                    kd_api::Command::SetKindNamespace {
                        namespace: web.clone()
                    }
                ),
                (
                    TableId::Pods,
                    kd_api::Command::SetFilter {
                        table: TableId::Pods,
                        text: "api".to_string(),
                        words: Default::default()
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
            "the new host hears the namespaces of every list, the filter and the view of \
             the Pods list"
        );
        assert_eq!(
            ui.resources.view,
            ListView::All,
            "the generic table opens its kind again on All"
        );
        assert_eq!(ui.pane, PaneUi::default());
        assert_eq!(ui.pods.filter_draft, "api");
        assert_eq!(ui.pods.viewport_height, 500.0);
        assert!(ui.pods.resized);
        assert_eq!(ui.pods.scroll_top, 0.0);
        assert_eq!(ui.pods.pending_selection, None);
        assert_eq!(ui.chain, ChainUi::default());
        assert_eq!(ui.focus, Region::Table);
        assert_eq!(ui.live, LiveUi::default());
        assert!(!ui.chain_shown());
        // The new context opens on its Overview, the landing view, whatever was shown.
        assert_eq!(ui.screen, Screen::Overview);
        assert_eq!(ui.sidebar_cursor, SidebarStop::Screen(Screen::Overview));
        ui.screen = Screen::Issues;
        ui.detail = Some(DetailUi::new(key("a"), DetailTab::Why, Region::Table));
        ui.reset_for_new_context();
        assert_eq!(ui.screen, Screen::Overview);
        assert!(ui.detail.is_none());
    }

    #[test]
    fn the_default_viewport_fits_the_default_window() {
        let table = TableUi::default();
        // 852 px of page, minus the 44 px filter row, the 27 px header and its line: 22
        // rows of 34 px.
        assert_eq!(table.viewport_height, 780.0);
        assert_eq!(crate::table::page_rows(table.viewport_height), 22);
        // The main panel (1440 - 216 sidebar), edge to edge.
        assert_eq!(table.viewport_width, 1224.0);
    }
}
