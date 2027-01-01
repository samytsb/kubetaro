//! The page "Compare" (S1 to S10 of `docs/behaviour.md`), without drawing: its two sides, the
//! menu that chooses them, the groups the user hides, its rows with their words, its Markdown
//! copy, its current row and its keys. It is drawn by [`crate::ui::compare`].
//!
//! The left side is a namespace of the open cluster, the right side one of the same cluster or
//! of another one. The host reads both and gives facts ([`kd_api::compare`]); the page puts
//! them in words ([`page`]) and never says that a side is right. Another cluster is not
//! contacted before the user asks for it here ([`read`]).
//!
//! # Keys, while the page has the focus
//!
//! `1` and `2` choose the left and the right side, `r` reads both again, `y` copies the page in
//! Markdown, `j` `k` and the arrows the rows, Enter unfolds a row and → ← too, Enter opens the
//! object of a side.

use std::collections::BTreeSet;

use kd_api::compare::{
    CompareGap, CompareGroup, CompareReport, CompareRequest, ComparedField, ComparedKind,
    ComparedLine, ComparedObject, ComparedPlace, ComparedRead, ComparedValue, Comparison, GapWhy,
    LoneObject, OtherAccess, OtherCluster, Side,
};
use kd_api::connection::{ConnectionState, PluginApprovalRequest};
use kd_api::detail::DetailTab;
use kd_api::view::{TableId, is_namespace_name};
use kd_api::{Command, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::compare::keys;
use kd_catalog::upgrade::{markdown_code, markdown_text};
use kd_shell::ContextEntry;

use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome};
use crate::live::Banner;
use crate::state::{Region, Screen, UiState};
use crate::text::display_safe;
use crate::upgrade::{Enter, Part, Stop, Tone, joined};

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// Most names said of the objects of one kind that are the same.
const MAX_NAMES: usize = 40;

/// How many characters of a digest a row shows.
const DIGEST: usize = 12;

// ---------------------------------------------------------------- what the UI owns

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompareUi {
    /// The left side. `None`: the user did not choose it ([`left`]).
    pub left: Option<String>,
    /// The right side. `None`: the page asks for it.
    pub right: Option<ComparedPlace>,
    /// What was on the right before another cluster was chosen: "Cancel" comes back to it.
    pub before: Option<ComparedPlace>,
    /// The namespace being typed for the other cluster.
    pub typed: Option<String>,
    /// The other cluster was chosen again: the question stands in place of what was read of it
    /// ([`comes_back`]).
    pub asking: bool,
    /// The open menu of a side.
    pub menu: Option<SideMenu>,
    /// The groups the user hides (kept in the preferences).
    pub hidden: BTreeSet<CompareGroup>,
    /// The DOM key of the row the keyboard is on; the first one when it is gone.
    pub selected: Option<String>,
    /// The rows that are unfolded.
    pub unfolded: BTreeSet<String>,
    /// The exec plugin of the other cluster that waits for an answer ([`follow`]).
    pub approval: Option<PluginApprovalRequest>,
    /// The fingerprint the user just answered, until the host took it.
    pub answered: Option<String>,
    /// What the page shows, for the keyboard: only while a key is handled.
    pub shown: Option<Shown>,
}

impl CompareUi {
    /// The page of another context: only the hidden groups stay.
    pub fn for_new_context(&self) -> CompareUi {
        CompareUi {
            hidden: self.hidden.clone(),
            ..CompareUi::default()
        }
    }
}

/// The open menu of a side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideMenu {
    /// The side it chooses.
    pub side: Side,
    /// The text of its search field.
    pub query: String,
    /// The row of the keyboard.
    pub cursor: usize,
}

/// What the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    /// The rows.
    pub stops: Vec<Stop>,
    /// The page asks before it reads the other cluster: Enter reads it, Escape does not.
    pub asks: bool,
    /// The other cluster could not be reached: `r` tries again.
    pub failed: bool,
    /// There is an answer to copy.
    pub answered: bool,
}

/// The left side: the one the user chose, else the one namespace picked for the lists, else
/// the one of the context.
pub fn left(ui: &UiState, open: Option<&ContextEntry>) -> String {
    if let Some(left) = &ui.compare.left {
        return left.clone();
    }
    let mut picked = ui.namespace.iter();
    match (picked.next(), picked.next()) {
        (Some(only), None) => only.to_string(),
        _ => open
            .and_then(|open| open.namespace.clone())
            .unwrap_or_else(|| "default".to_string()),
    }
}

/// The two sides the page asks about, while it is open and both are chosen.
pub fn query(ui: &UiState, open: Option<&ContextEntry>) -> Option<Asked> {
    if ui.screen != Screen::Compare {
        return None;
    }
    let right = ui.compare.right.clone()?;
    Some((left(ui, open), right))
}

/// Two sides.
pub type Asked = (String, ComparedPlace);

/// The last question sent, with its context generation.
pub type Sent = (u64, Asked);

/// The command to send when the page asks for `wanted` and `sent` is the last question, and
/// the question then in force. `None`: nothing to send. Leaving the page stops what is read
/// for it, the connection to another cluster included.
pub fn subscription(
    sent: Option<&Sent>,
    context_gen: u64,
    wanted: Option<Asked>,
) -> Option<(Command, Option<Sent>)> {
    match wanted {
        Some(asked) => {
            let next = (context_gen, asked);
            if sent == Some(&next) {
                return None;
            }
            let (left, right) = next.1.clone();
            Some((ask(CompareRequest::Ask { left, right }), Some(next)))
        }
        None => sent.map(|_| (ask(CompareRequest::Leave), None)),
    }
}

fn ask(request: CompareRequest) -> Command {
    Command::Compare { request }
}

fn send(request: CompareRequest) -> Effect {
    Effect::Send {
        table: TableId::Pods,
        command: ask(request),
    }
}

/// The report, when it is about the two sides the page shows.
pub fn about<'a>(
    report: Option<&'a CompareReport>,
    left: &str,
    right: Option<&ComparedPlace>,
) -> Option<&'a CompareReport> {
    report.filter(|report| report.left == left && Some(&report.right) == right)
}

// ---------------------------------------------------------------- the approval of a plugin

/// Follows what the host says of the exec plugin of the other cluster: it waits for an answer,
/// or it no longer does.
pub fn follow(ui: &mut UiState, report: Option<&CompareReport>) {
    let compare = &mut ui.compare;
    compare.asking &= report.is_some_and(comes_back);
    match report.and_then(|report| report.other.as_ref()) {
        Some(OtherCluster::Approval(request)) => {
            let answered = compare.answered.as_deref() == Some(request.fingerprint.as_str());
            compare.approval = (!answered).then(|| request.clone());
        }
        _ => {
            compare.approval = None;
            compare.answered = None;
        }
    }
}

/// The other cluster was read, or could not be: "Cancel" of a new question comes back to it.
/// Otherwise the question is there already, or its answer is on its way.
fn comes_back(report: &CompareReport) -> bool {
    match report.other {
        Some(OtherCluster::Closed) => report.answer.is_some(),
        Some(OtherCluster::Failed(_)) => true,
        _ => false,
    }
}

/// The plugin that waits for an answer of the user, while the page is open.
pub fn approval(ui: &UiState) -> Option<&PluginApprovalRequest> {
    ui.compare
        .approval
        .as_ref()
        .filter(|_| ui.screen == Screen::Compare)
}

/// Answers the approval of the plugin of the other cluster.
pub fn answer(ui: &mut UiState, approve: bool) -> Vec<Effect> {
    let Some(request) = ui.compare.approval.take() else {
        return Vec::new();
    };
    let fingerprint = request.fingerprint;
    ui.compare.answered = Some(fingerprint.clone());
    let request = if approve {
        CompareRequest::Approve { fingerprint }
    } else {
        CompareRequest::Reject { fingerprint }
    };
    // The button goes away with the dialog. The question that comes back takes the focus after
    // that; what was read before does not.
    vec![
        send(request),
        Effect::Focus(FocusTarget::of_region(Region::Table)),
    ]
}

// ---------------------------------------------------------------- the choice of a side

/// What a row of the menu does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// A namespace of the open cluster.
    Namespace(String),
    /// Another cluster, which nothing contacts yet.
    Context(String),
    /// A context the app cannot open.
    Nothing,
}

/// A row of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The title of its group, on the first row of each.
    pub group: Option<String>,
    /// Its name.
    pub label: String,
    /// Beside its name: how a context authenticates, the side a namespace is on.
    pub hint: Option<String>,
    /// It is the side in force.
    pub checked: bool,
    /// What it does.
    pub pick: Pick,
}

/// Another cluster of the kubeconfig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    /// Its context.
    pub context: String,
    /// How the page names it.
    pub label: String,
    /// How it authenticates.
    pub hint: String,
    /// The app can open it.
    pub supported: bool,
}

/// What a side can be.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offer {
    /// The name of the open cluster.
    pub open: String,
    /// The namespaces of the open cluster.
    pub namespaces: Vec<String>,
    /// They are all of them: the account may list them.
    pub all: bool,
    /// The other clusters.
    pub clusters: Vec<Cluster>,
}

/// The rows of `menu`: the namespaces, then the other clusters for the right side.
pub fn choices(
    catalog: &Catalog,
    menu: &SideMenu,
    left: &str,
    right: Option<&ComparedPlace>,
    offer: &Offer,
) -> Vec<Choice> {
    let query = menu.query.trim().to_lowercase();
    let shown = |name: &str| query.is_empty() || name.to_lowercase().contains(&query);
    let beside = right.filter(|right| right.context.is_none());
    let (own, other, hint) = match menu.side {
        Side::Left => (
            Some(left),
            beside.map(|right| right.namespace.as_str()),
            keys::MENU_RIGHT,
        ),
        Side::Right => (
            beside.map(|right| right.namespace.as_str()),
            Some(left),
            keys::MENU_LEFT,
        ),
    };
    let mut namespaces: Vec<&str> = offer
        .namespaces
        .iter()
        .map(String::as_str)
        .filter(|name| shown(name))
        .collect();
    // An account that may not list the namespaces can still name one.
    let named = menu.query.trim();
    if !offer.all && is_namespace_name(named) && !namespaces.contains(&named) {
        namespaces.push(named);
    }
    let mut choices: Vec<Choice> = namespaces
        .into_iter()
        .map(|name| Choice {
            group: None,
            label: safe(name),
            hint: (other == Some(name)).then(|| catalog.text(hint)),
            checked: own == Some(name),
            pick: Pick::Namespace(name.to_string()),
        })
        .collect();
    if let Some(first) = choices.first_mut() {
        first.group = Some(catalog.text_with(keys::MENU_NAMESPACES, &[("cluster", &offer.open)]));
    }
    if menu.side == Side::Right {
        let before = choices.len();
        let clusters = offer
            .clusters
            .iter()
            .filter(|cluster| shown(&cluster.context));
        choices.extend(clusters.map(|cluster| Choice {
            group: None,
            label: cluster.label.clone(),
            hint: Some(cluster.hint.clone()),
            checked: right.is_some_and(|right| right.context.as_ref() == Some(&cluster.context)),
            pick: if cluster.supported {
                Pick::Context(cluster.context.clone())
            } else {
                Pick::Nothing
            },
        }));
        if let Some(first) = choices.get_mut(before) {
            first.group = Some(catalog.text(keys::MENU_CLUSTERS));
        }
    }
    choices
}

/// Opens the menu of `side`, or closes it. Its search field takes the focus.
pub fn toggle_menu(ui: &mut UiState, side: Side) -> Vec<Effect> {
    let open = ui.compare.menu.as_ref().map(|menu| menu.side);
    ui.compare.menu = (open != Some(side)).then(|| SideMenu {
        side,
        query: String::new(),
        cursor: 0,
    });
    Vec::new()
}

/// Closes the menu. The focus goes back to the page.
pub fn close_menu(ui: &mut UiState) -> Vec<Effect> {
    ui.compare.menu = None;
    Vec::new()
}

/// The search text of the menu changed.
pub fn set_query(ui: &mut UiState, query: String) {
    if let Some(menu) = ui.compare.menu.as_mut() {
        menu.query = query;
        menu.cursor = 0;
    }
}

/// A key while the menu is open (it keeps every key; the others type in its search field).
pub fn menu_key(
    ui: &mut UiState,
    input: &KeyInput,
    choices: &[Choice],
    open: Option<&ContextEntry>,
) -> KeyOutcome {
    let last = choices.len().saturating_sub(1);
    let Some(menu) = ui.compare.menu.as_mut() else {
        return KeyOutcome::ignored();
    };
    let cursor = menu.cursor.min(last);
    let modified = input.command || input.alt;
    match &input.key {
        KeyName::Escape => KeyOutcome::handled(close_menu(ui)),
        KeyName::Enter => KeyOutcome::handled(match choices.get(cursor) {
            Some(choice) => pick(ui, choice.pick.clone(), open),
            None => Vec::new(),
        }),
        KeyName::ArrowDown | KeyName::ArrowUp if !modified => {
            menu.cursor = if input.key == KeyName::ArrowDown {
                (cursor + 1).min(last)
            } else {
                cursor.saturating_sub(1)
            };
            KeyOutcome::handled(vec![Effect::RevealNamespaceRow(menu.cursor)])
        }
        KeyName::Tab => KeyOutcome::handled(Vec::new()),
        _ => KeyOutcome::ignored(),
    }
}

/// A row of the menu was picked. The namespace of the other side changes places with this one.
/// Another cluster is only named: the page asks before it reads it.
pub fn pick(ui: &mut UiState, pick: Pick, open: Option<&ContextEntry>) -> Vec<Effect> {
    let Some(side) = ui.compare.menu.as_ref().map(|menu| menu.side) else {
        return Vec::new();
    };
    let was = left(ui, open);
    let compare = &mut ui.compare;
    let here = |namespace: String| ComparedPlace {
        context: None,
        namespace,
    };
    let beside = compare
        .right
        .as_ref()
        .filter(|right| right.context.is_none())
        .map(|right| right.namespace.clone());
    let sides = match (side, pick) {
        (_, Pick::Nothing) => return Vec::new(),
        (Side::Left, Pick::Context(_)) => return Vec::new(),
        (Side::Left, Pick::Namespace(name)) => {
            let right = if beside.as_ref() == Some(&name) {
                Some(here(was))
            } else {
                compare.right.clone()
            };
            (name, right)
        }
        (Side::Right, Pick::Namespace(name)) if name == was => match beside {
            Some(beside) => (beside, Some(here(name))),
            // Nothing to exchange it with: a namespace is not compared with itself.
            None => return close_menu(ui),
        },
        (Side::Right, Pick::Namespace(name)) => (was, Some(here(name))),
        (Side::Right, Pick::Context(context)) => {
            if compare
                .right
                .as_ref()
                .and_then(|right| right.context.as_ref())
                == Some(&context)
            {
                // The way to another of its namespaces, which the menu does not know.
                compare.asking = true;
                return close_menu(ui);
            }
            if compare
                .right
                .as_ref()
                .is_some_and(|right| right.context.is_none())
            {
                compare.before = compare.right.clone();
            }
            let namespace = was.clone();
            let context = Some(context);
            (was, Some(ComparedPlace { context, namespace }))
        }
    };
    let (left, right) = sides;
    compare.left = Some(left);
    compare.right = right;
    compare.typed = None;
    compare.asking = false;
    compare.selected = None;
    compare.unfolded.clear();
    // "Copied" was about the other two sides.
    ui.live.copied = None;
    close_menu(ui)
}

// ---------------------------------------------------------------- another cluster

/// The namespace the page would read on the other cluster.
pub fn namespace_asked(ui: &CompareUi) -> String {
    let own = ui.right.as_ref().map(|right| right.namespace.as_str());
    let text = ui.typed.as_deref().or(own).unwrap_or_default();
    text.trim().to_string()
}

/// Reads the other cluster, once: the user asked for it here.
pub fn read(ui: &mut UiState) -> Vec<Effect> {
    let namespace = namespace_asked(&ui.compare);
    let Some(right) = ui.compare.right.as_mut() else {
        return Vec::new();
    };
    if right.context.is_none() || !is_namespace_name(&namespace) {
        return Vec::new();
    }
    right.namespace.clone_from(&namespace);
    ui.compare.typed = None;
    ui.compare.asking = false;
    ui.compare.answered = None;
    vec![
        send(CompareRequest::Read { namespace }),
        Effect::Focus(FocusTarget::of_region(Region::Table)),
    ]
}

/// Gives up on the other cluster before it is read: what was on the right comes back, unless
/// the left side became it meanwhile. A namespace is not compared with itself. What was read
/// of the other cluster comes back when it was only chosen again.
pub fn cancel(ui: &mut UiState) -> Vec<Effect> {
    let compare = &mut ui.compare;
    if !std::mem::take(&mut compare.asking) {
        let left = compare.left.as_deref();
        let before = compare.before.take();
        compare.right = before.filter(|own| Some(own.namespace.as_str()) != left);
    }
    compare.typed = None;
    ui.live.copied = None;
    vec![Effect::Focus(FocusTarget::of_region(Region::Table))]
}

/// Stops the plugin or the reading of the other cluster, and closes its connection. Its button
/// goes away: the page gets the focus.
pub fn stop() -> Vec<Effect> {
    vec![
        send(CompareRequest::Stop),
        Effect::Focus(FocusTarget::Table),
    ]
}

/// Reads both sides again.
pub fn refresh() -> Vec<Effect> {
    vec![send(CompareRequest::Refresh)]
}

// ---------------------------------------------------------------- the words

/// What the page is about, for its words.
#[derive(Debug, Clone, Copy)]
pub struct World<'a> {
    /// The contexts of the kubeconfig.
    pub contexts: &'a [ContextEntry],
    /// The left side ([`left`]).
    pub left: &'a str,
    /// The right side.
    pub right: Option<&'a ComparedPlace>,
    /// Now.
    pub now: UnixMillis,
}

impl World<'_> {
    /// The open context.
    fn open(&self) -> Option<&ContextEntry> {
        self.contexts.iter().find(|context| context.current)
    }

    /// The name of the open cluster.
    fn open_name(&self) -> String {
        self.open()
            .map(|context| safe(&context.short_name))
            .unwrap_or_default()
    }

    /// The context of the right side, when it is another cluster.
    fn other(&self) -> Option<&str> {
        self.right?.context.as_deref()
    }

    /// The name of the other cluster.
    fn other_name(&self) -> Option<String> {
        let name = self.other()?;
        let entry = self.contexts.iter().find(|context| context.name == name);
        Some(safe(entry.map_or(name, |context| &context.short_name)))
    }

    /// The name of a side in a sentence: its cluster when there are two, else its namespace.
    fn place(&self, side: Side) -> String {
        match (self.other_name(), side) {
            (Some(_), Side::Left) => self.open_name(),
            (Some(other), Side::Right) => other,
            (None, Side::Left) => safe(self.left),
            (None, Side::Right) => safe(self.right.map_or("", |right| &right.namespace)),
        }
    }
}

/// The name of a side, over its column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideName {
    /// The namespace, or the cluster when the two sides are in two clusters.
    pub big: String,
    /// The other of the two, and whether it was read.
    pub small: String,
}

/// The names of the two sides.
pub fn side_names(
    catalog: &Catalog,
    world: &World<'_>,
    report: Option<&CompareReport>,
) -> [SideName; 2] {
    let open = world.open_name();
    let left = safe(world.left);
    let Some(right) = world.right else {
        return [
            SideName {
                big: left,
                small: open,
            },
            SideName {
                big: catalog.text(keys::SIDE_CHOOSE),
                small: catalog.text(keys::SIDE_CHOOSE_HINT),
            },
        ];
    };
    let namespace = safe(&right.namespace);
    let Some(other) = world.other_name() else {
        return [
            SideName {
                big: left,
                small: open.clone(),
            },
            SideName {
                big: namespace,
                small: open,
            },
        ];
    };
    let read_at = report
        .filter(|report| report.answer.is_some() || !report.absent.is_empty())
        .and_then(|report| report.read_at);
    let small = match (report.is_some_and(|report| report.reading), read_at) {
        (true, _) => catalog.text_with(keys::SIDE_BEING_READ, &[("namespace", &namespace)]),
        (false, Some(at)) => {
            let time = catalog.date_time(at, world.now);
            catalog.text_with(
                keys::SIDE_CLOSED,
                &[("namespace", &namespace), ("time", &time)],
            )
        }
        (false, None) => catalog.text(keys::SIDE_NOT_READ),
    };
    [
        SideName {
            big: open,
            small: catalog.text_with(keys::SIDE_OPEN, &[("namespace", &left)]),
        },
        SideName { big: other, small },
    ]
}

/// The question before another cluster is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// "Read eks-francfort once?".
    pub title: String,
    /// What happens then.
    pub text: String,
    /// The namespace it does not have, when it was read already.
    pub note: Option<String>,
    /// Its name.
    pub cluster: String,
    /// Its API server.
    pub server: String,
    /// How it is reached.
    pub access: Vec<Part>,
}

/// What stands in place of the answer, or over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Panel {
    /// The right side is not chosen: the title and the text.
    Choose(String, String),
    /// Nothing arrived yet.
    Wait,
    /// The page asks before it reads the other cluster.
    Ask(Question),
    /// The other cluster is being reached or read. The state of the login, else a sentence.
    Busy(Box<Banner>),
    /// It could not be reached.
    Failed(Box<Banner>),
    /// A namespace does not exist.
    Absent(Vec<String>),
}

/// What the page shows under the names of the sides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Center {
    /// What stands over the answer, or in its place.
    pub panel: Option<Panel>,
    /// The answer.
    pub page: Option<Page>,
}

/// The center of the page. `report` is about these two sides ([`about`]).
pub fn center(
    catalog: &Catalog,
    world: &World<'_>,
    report: Option<&CompareReport>,
    ui: &CompareUi,
) -> Center {
    let words = Words {
        catalog,
        world,
        hidden: &ui.hidden,
    };
    if let Some(report) = report.filter(|report| ui.asking && comes_back(report)) {
        let question = words.question(report.access.as_ref(), None);
        return Center {
            panel: Some(Panel::Ask(question)),
            page: None,
        };
    }
    let page = report.and_then(|report| {
        let answer = report.answer.as_ref()?;
        Some(words.page(answer, ui))
    });
    let panel = words.panel(report);
    // Nothing to ask again over an answer that is there.
    let panel =
        panel.filter(|panel| page.is_none() || !matches!(panel, Panel::Ask(_) | Panel::Wait));
    Center { panel, page }
}

/// The answer, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// How many objects differ, are on one side only, are the same.
    pub lede: String,
    /// That a difference is not a mistake.
    pub sub: String,
    /// How many objects differ in each group.
    pub groups: Vec<(CompareGroup, usize)>,
    /// What was not read, or not compared.
    pub gaps: Vec<GapText>,
    /// Its lines.
    pub lines: Vec<Line>,
    /// What the page does not say.
    pub limits: Vec<String>,
}

/// Something that was not read, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapText {
    /// What.
    pub what: String,
    /// Why, by side.
    pub why: String,
    /// The commands that say the same.
    pub commands: Vec<String>,
}

/// A line of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The title of a section, and how many objects it has.
    Section(String, usize),
    /// An object that is not the same.
    Row(Box<Row>),
    /// An object of one side only.
    Lone(Lone),
    /// A folded list.
    Fold(Fold),
    /// "12 more objects are not listed."
    More(String),
}

/// What a side has, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The text.
    pub parts: Vec<Part>,
    /// It is a name of a machine: an image, a host.
    pub mono: bool,
    /// Nothing, or something that is not shown.
    pub muted: bool,
}

/// An object that is not the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Its DOM key.
    pub id: String,
    /// Its name on the left.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// Its name on the right, when it is another one.
    pub tag: Option<String>,
    /// The first difference, and how many others.
    pub what: Vec<Part>,
    /// What each side has of it.
    pub cells: [Cell; 2],
    /// Every difference, once it is unfolded.
    pub inside: Option<Box<Inside>>,
}

/// Every difference of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inside {
    /// The lines.
    pub lines: Vec<Detail>,
    /// "9 lines differ, 41 are the same".
    pub counts: String,
    /// Some lines are not listed: `counts` says how many.
    pub cut: bool,
    /// The object of each side.
    pub doors: [Door; 2],
}

/// A difference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    /// What it is about.
    pub label: Vec<Part>,
    /// What each side has.
    pub cells: [Cell; 2],
}

/// The way to the object of a side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Door {
    /// A button that opens it: its DOM key, its text, the object.
    Open(String, String, ObjectKey),
    /// "eks-francfort is not open".
    Closed(String),
}

/// An object of one side only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lone {
    /// Its DOM key.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// "present" and "absent".
    pub cells: [Cell; 2],
    /// What Enter does.
    pub enter: Enter,
}

/// A folded list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// Its DOM key.
    pub id: String,
    /// "23 objects are the same".
    pub title: String,
    /// What is in it, in a few words.
    pub about: String,
    /// It is unfolded.
    pub open: bool,
    /// Its rows, a name and the rest.
    pub rows: Vec<(String, String)>,
}

fn part(text: impl Into<String>, tone: Tone) -> Part {
    Part {
        text: text.into(),
        tone,
    }
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

fn strong(text: impl Into<String>) -> Vec<Part> {
    vec![part(text, Tone::Strong)]
}

/// A side in a DOM key.
fn side_id(side: Side) -> &'static str {
    match side {
        Side::Left => "left",
        Side::Right => "right",
    }
}

/// The plural of a kind, as Kubernetes writes it. A release of Helm has none here.
fn plural(kind: ComparedKind) -> String {
    match kind {
        ComparedKind::Ingress => "Ingresses".to_string(),
        kind => format!("{}s", kind.name()),
    }
}

/// The name of a group.
pub fn group_key(group: CompareGroup) -> &'static str {
    match group {
        CompareGroup::Versions => keys::GROUP_VERSIONS,
        CompareGroup::Replicas => keys::GROUP_REPLICAS,
        CompareGroup::Resources => keys::GROUP_RESOURCES,
        CompareGroup::Configuration => keys::GROUP_CONFIGURATION,
        CompareGroup::Volumes => keys::GROUP_VOLUMES,
        CompareGroup::Network => keys::GROUP_NETWORK,
        CompareGroup::Other => keys::GROUP_OTHER,
    }
}

/// The name of a field. `None`: its path names it.
fn field_key(field: ComparedField) -> Option<&'static str> {
    use ComparedField as F;
    Some(match field {
        F::Image => keys::FIELD_IMAGE,
        F::Chart => keys::FIELD_CHART,
        F::Replicas => keys::FIELD_REPLICAS,
        F::CpuRequest => keys::FIELD_CPU_REQUEST,
        F::MemoryRequest => keys::FIELD_MEMORY_REQUEST,
        F::CpuLimit => keys::FIELD_CPU_LIMIT,
        F::MemoryLimit => keys::FIELD_MEMORY_LIMIT,
        F::SecretType | F::ServiceType => keys::FIELD_TYPE,
        F::Store => keys::FIELD_STORE,
        F::RemoteKey => keys::FIELD_REMOTE_KEY,
        F::Variable => keys::FIELD_VARIABLE,
        F::VariablesFrom => keys::FIELD_VARIABLES_FROM,
        F::Command => keys::FIELD_COMMAND,
        F::Arguments => keys::FIELD_ARGUMENTS,
        F::Key => keys::FIELD_KEY,
        F::Volume => keys::FIELD_VOLUME,
        F::VolumeSize => keys::FIELD_VOLUME_SIZE,
        F::Mount => keys::FIELD_MOUNT,
        F::Hosts => keys::FIELD_HOSTS,
        F::Route => keys::FIELD_ROUTE,
        F::Certificates => keys::FIELD_CERTIFICATES,
        F::IngressClass => keys::FIELD_CLASS,
        F::Port => keys::FIELD_PORT,
        F::Selector => keys::FIELD_SELECTOR,
        F::Container => keys::FIELD_CONTAINER,
        F::ContainerList => keys::FIELD_CONTAINER_LIST,
        F::Schedule => keys::FIELD_SCHEDULE,
        F::Label => keys::FIELD_LABEL,
        F::PodLabel => keys::FIELD_POD_LABEL,
        F::Annotation => keys::FIELD_ANNOTATION,
        F::PodAnnotation => keys::FIELD_POD_ANNOTATION,
        F::Resource | F::VolumePath | F::NetworkPath | F::Path => return None,
    })
}

/// Whether "absent" agrees with a feminine name, in the languages that have one.
fn feminine(field: ComparedField) -> bool {
    use ComparedField as F;
    matches!(
        field,
        F::CpuLimit
            | F::MemoryLimit
            | F::MemoryRequest
            | F::Image
            | F::Variable
            | F::Command
            | F::Key
            | F::RemoteKey
            | F::Route
            | F::VolumeSize
            | F::IngressClass
            | F::Schedule
            | F::Annotation
            | F::PodAnnotation
    )
}

/// An image, cut where its version starts: its place, then `:1.8.2` or `@sha256:…`.
fn image(image: &str) -> (&str, &str) {
    if let Some(at) = image.find('@') {
        return image.split_at(at);
    }
    let name = image.rfind('/').map_or(0, |slash| slash + 1);
    match image[name..].find(':') {
        Some(colon) => image.split_at(name + colon),
        None => (image, ""),
    }
}

struct Words<'a> {
    catalog: &'a Catalog,
    world: &'a World<'a>,
    hidden: &'a BTreeSet<CompareGroup>,
}

impl Words<'_> {
    fn text(&self, key: &str) -> String {
        self.catalog.text(key)
    }

    fn with(&self, key: &str, values: &[(&str, &str)]) -> String {
        self.catalog.text_with(key, values)
    }

    fn counted(&self, key: &str, count: usize) -> String {
        let count = u64::try_from(count).unwrap_or(u64::MAX);
        let text = self.catalog.count(count);
        self.catalog.text_count(key, count, &[("count", &text)])
    }

    fn kind(&self, kind: ComparedKind) -> String {
        match kind {
            ComparedKind::Release => self.text(keys::RELEASE),
            kind => kind.name().to_string(),
        }
    }

    fn kinds(&self, kind: ComparedKind) -> String {
        match kind {
            ComparedKind::Release => self.text(keys::RELEASES),
            kind => plural(kind),
        }
    }

    // ------------------------------------------------------------ in place of the answer

    fn panel(&self, report: Option<&CompareReport>) -> Option<Panel> {
        let world = self.world;
        let Some(right) = world.right else {
            let left = safe(world.left);
            let open = world.open_name();
            return Some(Panel::Choose(
                self.with(keys::CHOOSE_TITLE, &[("namespace", &left)]),
                self.with(keys::CHOOSE_TEXT, &[("cluster", &open)]),
            ));
        };
        let Some(report) = report else {
            return Some(match right.context {
                Some(_) => Panel::Ask(self.question(None, None)),
                None => Panel::Wait,
            });
        };
        let missing = |side: Side| {
            let cluster = match (side, world.other_name()) {
                (Side::Right, Some(other)) => other,
                _ => world.open_name(),
            };
            let namespace = match side {
                Side::Left => safe(world.left),
                Side::Right => safe(&right.namespace),
            };
            let values = [("cluster", cluster.as_str()), ("namespace", &namespace)];
            self.with(keys::NO_NAMESPACE, &values)
        };
        let absent = |report: &CompareReport| {
            let names = report.absent.iter().map(|side| missing(*side));
            Panel::Absent(names.collect())
        };
        let question = |note| Some(Panel::Ask(self.question(report.access.as_ref(), note)));
        let refused = report.not_connected.then(|| {
            let open = world.open_name();
            self.with(keys::ASK_NOT_CONNECTED, &[("open", &open)])
        });
        match &report.other {
            None if report.reading => Some(Panel::Wait),
            None | Some(OtherCluster::Closed) if report.absent.contains(&Side::Left) => {
                Some(absent(report))
            }
            Some(OtherCluster::Closed) if !report.absent.is_empty() => {
                question(refused.or_else(|| Some(missing(Side::Right))))
            }
            None if !report.absent.is_empty() => Some(absent(report)),
            None => report.answer.is_none().then_some(Panel::Wait),
            // Over what was read before, with a way to try again.
            Some(OtherCluster::Closed) => {
                refused.map(|text| Panel::Failed(Box::new(Banner::said(text))))
            }
            Some(OtherCluster::Ask) => question(refused),
            Some(OtherCluster::Approval(request)) => {
                Some(self.busy(&ConnectionState::AwaitingApproval {
                    plugin: request.plugin.clone(),
                }))
            }
            Some(OtherCluster::Connecting(state)) => Some(self.busy(state)),
            Some(OtherCluster::Reading) => {
                let namespace = safe(&right.namespace);
                let cluster = world.other_name().unwrap_or_default();
                let values = [("namespace", namespace.as_str()), ("cluster", &cluster)];
                let title = self.with(keys::READING_OTHER, &values);
                Some(Panel::Busy(Box::new(Banner::said(title))))
            }
            Some(OtherCluster::Failed(failure)) => {
                let state = ConnectionState::Failed {
                    failure: failure.clone(),
                };
                let name = world.other_name().unwrap_or_default();
                let banner = crate::live::state_banner(self.catalog, &state, &name, self.world.now);
                Some(Panel::Failed(Box::new(banner)))
            }
        }
    }

    fn busy(&self, state: &ConnectionState) -> Panel {
        let name = self.world.other_name().unwrap_or_default();
        let banner = crate::live::state_banner(self.catalog, state, &name, self.world.now);
        Panel::Busy(Box::new(banner))
    }

    fn question(&self, access: Option<&OtherAccess>, note: Option<String>) -> Question {
        let world = self.world;
        let name = world.other_name().unwrap_or_default();
        let entry = world
            .contexts
            .iter()
            .find(|context| Some(context.name.as_str()) == world.other());
        let server = access.map_or_else(
            || entry.map_or("", |entry| entry.server.as_str()),
            |access| access.server.as_str(),
        );
        let plugin = match access {
            Some(access) => access.plugin.as_deref(),
            None => entry.and_then(|entry| entry.auth.plugin()),
        };
        let access = match plugin {
            Some(plugin) => {
                let plugin = safe(plugin);
                let key = match access {
                    Some(access) if access.approved => keys::ASK_PLUGIN_KNOWN,
                    Some(_) => keys::ASK_PLUGIN_NEW,
                    None => keys::ASK_PLUGIN_UNKNOWN,
                };
                let segments = self.catalog.text_segments(key, &[("plugin", &plugin)]);
                segments
                    .into_iter()
                    .map(|segment| {
                        let tone = if segment.text == plugin {
                            Tone::Strong
                        } else {
                            Tone::Plain
                        };
                        part(segment.text, tone)
                    })
                    .collect()
            }
            None => vec![part(self.text(keys::ASK_DIRECT), Tone::Plain)],
        };
        Question {
            title: self.with(keys::ASK_TITLE, &[("cluster", &name)]),
            text: self.with(keys::ASK_TEXT, &[("open", &world.open_name())]),
            note,
            cluster: name,
            server: safe(server),
            access,
        }
    }

    // ------------------------------------------------------------ the answer

    fn shows(&self, line: &ComparedLine) -> bool {
        !self.hidden.contains(&line.field.group())
    }

    fn page(&self, answer: &Comparison, ui: &CompareUi) -> Page {
        let (shown, masked): (Vec<&ComparedObject>, Vec<&ComparedObject>) = answer
            .differ
            .iter()
            // What is beyond the lines listed may be of any group.
            .partition(|own| own.more > 0 || own.lines.iter().any(|line| self.shows(line)));
        let mut lines = Vec::new();
        let unlisted = answer.differ_total - answer.differ.len();
        if !shown.is_empty() || unlisted > 0 {
            let total = answer.differ_total - masked.len();
            lines.push(Line::Section(self.text(keys::SECTION_DIFFER), total));
        }
        for object in shown {
            lines.push(Line::Row(Box::new(self.row(object, ui))));
        }
        if unlisted > 0 {
            lines.push(Line::More(self.counted(keys::NOT_LISTED, unlisted)));
        }
        if answer.lone_total > 0 {
            let title = self.text(keys::SECTION_LONE);
            lines.push(Line::Section(title, answer.lone_total));
        }
        lines.extend(answer.lone.iter().map(|own| Line::Lone(self.lone(own))));
        if answer.lone_total > answer.lone.len() {
            let more = answer.lone_total - answer.lone.len();
            lines.push(Line::More(self.counted(keys::NOT_LISTED, more)));
        }
        if !masked.is_empty() {
            lines.push(Line::Fold(self.masked(&masked, ui)));
        }
        if answer.same_total() > 0 {
            lines.push(Line::Fold(self.same(answer, ui)));
        }
        let mut gaps = self.gaps(&answer.gaps);
        gaps.extend(self.not_compared(answer));
        let groups = answer.groups.iter().map(|own| (own.group, own.total));
        Page {
            lede: self.lede(answer),
            sub: self.text(keys::SUB),
            groups: groups.collect(),
            gaps,
            lines,
            limits: vec![self.text(keys::LIMIT_VALUES), self.text(keys::LIMIT_NOISE)],
        }
    }

    fn lede(&self, answer: &Comparison) -> String {
        let same = answer.same_total();
        let differ = self.counted(keys::LEDE_DIFFER, answer.differ_total);
        let first = match (answer.differ_total, answer.lone_total) {
            (0, 0) if answer.unknown_total > 0 => format!("{differ}."),
            (0, 0) if same == 0 => {
                // What was not read may be there.
                let read = |gap: &CompareGap| gap.read == ComparedRead::Autoscalers;
                let empty = answer.gaps.iter().all(read);
                let key = if empty {
                    keys::LEDE_EMPTY
                } else {
                    keys::NOTHING_COMPARED
                };
                return self.text(key);
            }
            (0, 0) => return self.counted(keys::LEDE_ALL_SAME, same),
            (0, lone) => format!("{}.", self.counted(keys::LEDE_LONE_ONLY, lone)),
            (_, 0) => format!("{differ}."),
            (_, lone) => {
                let lone = self.counted(keys::LEDE_LONE, lone);
                self.with(keys::LEDE_BOTH, &[("differ", &differ), ("lone", &lone)])
            }
        };
        if same == 0 {
            return first;
        }
        format!("{first} {}", self.counted(keys::LEDE_SAME, same))
    }

    fn row(&self, object: &ComparedObject, ui: &CompareUi) -> Row {
        let id = format!("{}/{}", object.kind.name(), object.left.name);
        let lines: Vec<&ComparedLine> = object
            .lines
            .iter()
            .filter(|line| self.shows(line))
            .collect();
        let others = lines.len().saturating_sub(1) + object.more;
        let (mut what, cells) = match lines.first() {
            Some(first) => (
                vec![self.label(first)],
                Side::BOTH.map(|side| self.cell(first, side, false)),
            ),
            None => (Vec::new(), Side::BOTH.map(|_| self.nothing())),
        };
        if others > 0 {
            let space = if what.is_empty() { "" } else { " " };
            let others = self.counted(keys::AND_OTHERS, others);
            what.push(part(format!("{space}{others}"), Tone::Muted));
        }
        let tag = (object.left.name != object.right.name).then(|| {
            let name = safe(&object.right.name);
            self.with(keys::NAME_ON_RIGHT, &[("name", &name)])
        });
        let inside = ui.unfolded.contains(&id).then(|| {
            let mut counts = vec![
                self.counted(keys::LINES_DIFFER, object.lines.len() + object.more),
                self.counted(keys::LINES_SAME, object.same),
            ];
            let masked = object.lines.len() - lines.len();
            for (key, count) in [
                (keys::LINES_MASKED, masked),
                (keys::LINES_MORE, object.more),
            ] {
                if count > 0 {
                    counts.push(self.counted(key, count));
                }
            }
            Box::new(Inside {
                lines: lines.iter().map(|line| self.detail(line)).collect(),
                counts: counts.join(", "),
                cut: object.more > 0,
                doors: [
                    self.door(&id, Side::Left, &object.left),
                    self.door(&id, Side::Right, &object.right),
                ],
            })
        });
        Row {
            name: safe(&object.left.name),
            kind: self.kind(object.kind),
            id,
            tag,
            what,
            cells,
            inside,
        }
    }

    fn door(&self, row: &str, side: Side, key: &ObjectKey) -> Door {
        let place = self.world.place(side);
        if side == Side::Right && self.world.other().is_some() {
            return Door::Closed(self.with(keys::NOT_OPEN, &[("cluster", &place)]));
        }
        let id = format!("{row}/{}", side_id(side));
        let text = self.with(keys::OPEN_IN, &[("place", &place)]);
        Door::Open(id, text, key.clone())
    }

    /// What a line is about, in a row.
    fn label(&self, line: &ComparedLine) -> Part {
        match field_key(line.field) {
            Some(key) => part(self.text(key), Tone::Strong),
            None => part(safe(line.name.as_deref().unwrap_or_default()), Tone::Mono),
        }
    }

    fn detail(&self, line: &ComparedLine) -> Detail {
        let mut label = vec![self.label(line)];
        if field_key(line.field).is_some()
            && let Some(name) = &line.name
        {
            label.push(part(" ", Tone::Plain));
            label.push(part(safe(name), Tone::Mono));
        }
        let ranges = [&line.left, &line.right]
            .into_iter()
            .any(|value| matches!(value, ComparedValue::Range { .. }));
        if ranges {
            label.push(part(" HorizontalPodAutoscaler", Tone::Muted));
        }
        if let Some(container) = &line.container {
            label.push(part(format!(" {}", safe(container)), Tone::Muted));
        }
        Detail {
            label,
            cells: Side::BOTH.map(|side| self.cell(line, side, true)),
        }
    }

    fn nothing(&self) -> Cell {
        Cell {
            parts: Vec::new(),
            mono: false,
            muted: true,
        }
    }

    /// What `side` has. In a row (`whole` is false) an image is cut and a volume or a port has
    /// its name before its value: the unfolded line has it already.
    fn cell(&self, line: &ComparedLine, side: Side, whole: bool) -> Cell {
        use ComparedField as F;
        let (value, other) = match side {
            Side::Left => (&line.left, &line.right),
            Side::Right => (&line.right, &line.left),
        };
        let her = feminine(line.field);
        let muted = |key: &str| Cell {
            parts: vec![part(self.text(key), Tone::Plain)],
            mono: false,
            muted: true,
        };
        let mut parts = match value {
            ComparedValue::Absent if her => return muted(keys::ABSENT_HER),
            ComparedValue::Absent => return muted(keys::ABSENT),
            ComparedValue::Hidden if side == Side::Right && *other == ComparedValue::Hidden => {
                return muted(keys::HIDDEN_OTHER);
            }
            ComparedValue::Hidden => return muted(keys::HIDDEN),
            ComparedValue::Present if her => strong(self.text(keys::PRESENT_HER)),
            ComparedValue::Present => strong(self.text(keys::PRESENT)),
            ComparedValue::Text(text) if line.field == F::Image => {
                let other = match other {
                    ComparedValue::Text(other) => other.as_str(),
                    _ => "",
                };
                image_parts(text, other, whole)
            }
            // An empty text is a value too.
            ComparedValue::Text(text) if text.is_empty() => strong("\"\""),
            ComparedValue::Text(text) => strong(safe(text)),
            ComparedValue::Range { min, max } => {
                let values = [("min", min.to_string()), ("max", max.to_string())];
                let values = values
                    .each_ref()
                    .map(|(name, value)| (*name, value.as_str()));
                strong(self.with(keys::RANGE, &values))
            }
            ComparedValue::NoSecret => strong(self.text(keys::NO_SECRET)),
            ComparedValue::Reference { kind, name, key } => {
                let mut parts = vec![
                    part(format!("{} ", safe(kind)), Tone::Plain),
                    part(safe(name), Tone::Strong),
                ];
                if let Some(key) = key {
                    parts.push(part(format!(" · {}", safe(key)), Tone::Plain));
                }
                parts
            }
        };
        let named = matches!(line.field, F::Chart | F::Volume | F::VolumeSize | F::Port);
        if let Some(name) = line.name.as_ref().filter(|_| named && !whole) {
            parts.insert(0, part(format!("{} ", safe(name)), Tone::Plain));
        }
        Cell {
            parts,
            mono: matches!(line.field, F::Image | F::Hosts | F::Schedule | F::Mount),
            muted: false,
        }
    }

    fn lone(&self, object: &LoneObject) -> Lone {
        let cells = Side::BOTH.map(|side| {
            if side != object.side {
                return Cell {
                    parts: vec![part(self.text(keys::ABSENT), Tone::Plain)],
                    mono: false,
                    muted: true,
                };
            }
            let mut parts = strong(self.text(keys::PRESENT));
            if let Some(detail) = &object.detail {
                parts.push(part(format!(" · {}", safe(detail)), Tone::Plain));
            }
            Cell {
                parts,
                mono: false,
                muted: false,
            }
        });
        let closed = object.side == Side::Right && self.world.other().is_some();
        Lone {
            id: format!(
                "{}/{}/{}",
                side_id(object.side),
                object.kind.name(),
                object.key.name
            ),
            name: safe(&object.key.name),
            kind: self.kind(object.kind),
            cells,
            enter: if closed {
                Enter::Nothing
            } else {
                Enter::Open(object.key.clone())
            },
        }
    }

    /// The objects whose every difference is in a hidden group.
    fn masked(&self, objects: &[&ComparedObject], ui: &CompareUi) -> Fold {
        let rows: Vec<(String, String)> = objects
            .iter()
            .map(|own| {
                let groups: BTreeSet<CompareGroup> =
                    own.lines.iter().map(|line| line.field.group()).collect();
                let groups: Vec<String> = groups
                    .into_iter()
                    .map(|group| self.text(group_key(group)))
                    .collect();
                (safe(&own.left.name), groups.join(", "))
            })
            .collect();
        let about = match rows.as_slice() {
            [(name, groups)] => format!("{name} · {groups}"),
            rows => {
                let names: Vec<&str> = rows.iter().map(|(name, _)| name.as_str()).collect();
                names.join(", ")
            }
        };
        Fold {
            id: "masked".to_string(),
            title: self.counted(keys::FOLD_MASKED, objects.len()),
            about,
            open: ui.unfolded.contains("masked"),
            rows,
        }
    }

    fn same(&self, answer: &Comparison, ui: &CompareUi) -> Fold {
        let named = |kind: ComparedKind, total: usize| {
            let count = self.catalog.count(u64::try_from(total).unwrap_or(u64::MAX));
            let kind = if total == 1 {
                self.kind(kind)
            } else {
                self.kinds(kind)
            };
            format!("{count} {kind}")
        };
        let about: Vec<String> = answer
            .same
            .iter()
            .map(|own| named(own.kind, own.total))
            .collect();
        let rows = answer.same.iter().map(|own| {
            let names = self.names(&own.names, own.total);
            (self.kinds(own.kind), names)
        });
        Fold {
            id: "same".to_string(),
            title: self.counted(keys::FOLD_SAME, answer.same_total()),
            about: about.join(", "),
            open: ui.unfolded.contains("same"),
            rows: rows.collect(),
        }
    }

    /// The first of `names`, then how many others there are in `total`.
    fn names(&self, names: &[String], total: usize) -> String {
        let shown: Vec<String> = names.iter().take(MAX_NAMES).map(|own| safe(own)).collect();
        let text = shown.join(", ");
        match total.saturating_sub(shown.len()) {
            0 => text,
            more => format!("{text} {}", self.counted(keys::AND_OTHERS, more)),
        }
    }

    /// What was read, and is neither the same nor different: the releases whose chart nothing
    /// names, and what Kustomize left behind.
    fn not_compared(&self, answer: &Comparison) -> Vec<GapText> {
        let mut said = Vec::new();
        if answer.unknown_total > 0 {
            let names = self.names(&answer.unknown, answer.unknown_total);
            said.push(GapText {
                what: self.with(keys::GAP_UNKNOWN, &[("names", &names)]),
                why: self.text(keys::WHY_UNKNOWN),
                commands: Vec::new(),
            });
        }
        if !answer.aside.is_empty() {
            let sides = answer.aside.iter().map(|own| {
                let count = u64::try_from(own.total).unwrap_or(u64::MAX);
                let count = self.catalog.count(count);
                let place = self.world.place(own.side);
                self.with(keys::WHY_COUNT, &[("place", &place), ("count", &count)])
            });
            said.push(GapText {
                what: self.text(keys::GAP_ASIDE),
                why: format!("{}.", sides.collect::<Vec<_>>().join(", ")),
                commands: Vec::new(),
            });
        }
        said
    }

    /// The kinds refused for one reason on one side are said together.
    fn gaps(&self, gaps: &[CompareGap]) -> Vec<GapText> {
        let mut groups: Vec<(&CompareGap, Vec<ComparedKind>, Vec<String>)> = Vec::new();
        for gap in gaps {
            let commands = gap.command.as_deref().map(safe);
            let ComparedRead::Kind(kind) = gap.read else {
                groups.push((gap, Vec::new(), commands.into_iter().collect()));
                continue;
            };
            let like = |(first, kinds, _): &&mut (&CompareGap, Vec<ComparedKind>, Vec<String>)| {
                !kinds.is_empty()
                    && (first.side, first.why, &first.user) == (gap.side, gap.why, &gap.user)
            };
            match groups.iter_mut().find(like) {
                Some((_, kinds, said)) => {
                    kinds.push(kind);
                    // The Secrets and the releases are one right.
                    if let Some(command) = commands.filter(|command| !said.contains(command)) {
                        said.push(command);
                    }
                }
                None => groups.push((gap, vec![kind], commands.into_iter().collect())),
            }
        }
        let groups = groups.into_iter().map(|(gap, kinds, commands)| {
            let unchecked = gaps.iter().any(|own| {
                let of = |kind: &ComparedKind| own.read == ComparedRead::Kind(*kind);
                own.unchecked && own.side == gap.side && kinds.iter().any(of)
            });
            let what = match kinds.as_slice() {
                [] => self.text(keys::GAP_AUTOSCALERS),
                [ComparedKind::Release] => self.text(keys::GAP_RELEASES),
                kinds => {
                    let kinds: Vec<String> = kinds.iter().map(|kind| self.kinds(*kind)).collect();
                    self.with(keys::GAP_KINDS, &[("kinds", &kinds.join(", "))])
                }
            };
            let place = self.world.place(gap.side);
            let mut why = match (gap.why, gap.user.as_deref().map(safe)) {
                (GapWhy::Forbidden, Some(user)) => {
                    self.with(keys::WHY_REFUSED, &[("place", &place), ("user", &user)])
                }
                (why, _) => {
                    let key = match why {
                        GapWhy::Forbidden => keys::WHY_NO_RIGHT,
                        GapWhy::TooMuch => keys::WHY_TOO_MUCH,
                        GapWhy::Timeout => keys::WHY_TIMEOUT,
                        GapWhy::Unreachable | GapWhy::Failed => keys::WHY_FAILED,
                    };
                    self.with(key, &[("place", &place)])
                }
            };
            if unchecked {
                why = format!("{why} {}", self.text(keys::WHY_NAMES));
            }
            GapText {
                what,
                why,
                commands,
            }
        });
        groups.collect()
    }
}

/// An image: its version is strong when it is not the one of the other side, its place when
/// that is what differs. In a row a long place is cut, unless it differs.
fn image_parts(own: &str, other: &str, whole: bool) -> Vec<Part> {
    let (place, version) = image(own);
    let (other_place, other_version) = image(other);
    let moved = place != other_place && !other.is_empty();
    let differs = version != other_version || !moved;
    let tone = |differs: bool| if differs { Tone::Strong } else { Tone::Plain };
    let mut shown = safe(place);
    if !whole && !moved {
        let parts: Vec<&str> = place.split('/').collect();
        if parts.len() > 2 {
            shown = format!("…/{}", safe(&parts[parts.len() - 2..].join("/")));
        }
    }
    let mut version = safe(version);
    if !whole
        && let Some(digest) = version.strip_prefix("@sha256:")
        && digest.len() > DIGEST
    {
        let short: String = digest.chars().take(DIGEST).collect();
        version = format!("@sha256:{short}…");
    }
    let mut parts = vec![part(shown, tone(moved))];
    // The colon stays with the place: only the version stands out.
    if let Some(tag) = version.strip_prefix(':') {
        parts.push(part(":", Tone::Plain));
        parts.push(part(tag, tone(differs)));
    } else if !version.is_empty() {
        parts.push(part(version, tone(differs)));
    }
    parts
}

// ---------------------------------------------------------------- in Markdown

/// The page in Markdown: what it shows, without the hidden groups, which it names. A value the
/// page does not show is not in it either.
pub fn markdown(
    catalog: &Catalog,
    world: &World<'_>,
    report: Option<&CompareReport>,
    ui: &CompareUi,
) -> Option<String> {
    let report = report?;
    let answer = report.answer.as_ref()?;
    // Every row unfolded: the copy has all the lines.
    let mut all = ui.clone();
    all.unfolded = answer
        .differ
        .iter()
        .map(|own| format!("{}/{}", own.kind.name(), own.left.name))
        .collect();
    let words = Words {
        catalog,
        world,
        hidden: &ui.hidden,
    };
    let page = words.page(answer, &all);
    let right = report.right.namespace.as_str();
    let open = world.open_name();
    let other = world.other_name().unwrap_or_else(|| open.clone());
    let named = |namespace: &str, cluster: &str| format!("{} ({cluster})", safe(namespace));
    let sides = [named(&report.left, &open), named(right, &other)];
    let mut blocks = vec![format!("# {}", markdown_text(&catalog.text(keys::TITLE)))];
    let mut head = vec![markdown_text(&catalog.text_with(
        keys::MARKDOWN_SIDES,
        &[("left", &sides[0]), ("right", &sides[1])],
    ))];
    if let Some(at) = report.read_at {
        let moment = format!("{} {}", catalog.date(at, world.now), catalog.time(at));
        let key = match answer.nothing_read {
            true => keys::MARKDOWN_TRIED,
            false => keys::MARKDOWN_READ,
        };
        let read = catalog.text_with(key, &[("datetime", &moment)]);
        head.push(markdown_text(&read));
    }
    blocks.push(head.join("\\\n"));
    blocks.push(format!(
        "**{}** {}",
        markdown_text(&page.lede),
        markdown_text(&page.sub)
    ));
    if !ui.hidden.is_empty() {
        let hidden: Vec<String> = ui
            .hidden
            .iter()
            .map(|group| catalog.text(group_key(*group)))
            .collect();
        let hidden = catalog.text_with(keys::MARKDOWN_MASKED, &[("groups", &hidden.join(", "))]);
        blocks.push(markdown_text(&hidden));
    }
    if !page.gaps.is_empty() {
        let gaps: Vec<String> = page.gaps.iter().map(gap_markdown).collect();
        blocks.push(gaps.join("\n"));
    }
    let columns =
        [world.place(Side::Left), world.place(Side::Right)].map(|own| markdown_text(&own));
    let what = markdown_text(&catalog.text(keys::COL_WHAT));
    let head = format!(
        "| {what} | {} | {} |\n| --- | --- | --- |",
        columns[0], columns[1]
    );
    let mut lone = Vec::new();
    let mut folds = Vec::new();
    for line in &page.lines {
        match line {
            Line::Section(title, _) => {
                flush(&mut lone, &mut blocks);
                blocks.push(format!("## {}", markdown_text(title)));
            }
            Line::Row(row) => {
                let tag = row
                    .tag
                    .as_deref()
                    .map(|tag| format!(", {}", markdown_text(tag)));
                blocks.push(format!(
                    "### {} ({}{})",
                    markdown_text(&row.name),
                    markdown_text(&row.kind),
                    tag.unwrap_or_default()
                ));
                let lines = row.inside.iter().flat_map(|inside| &inside.lines);
                let lines: Vec<String> = lines
                    .map(|line| {
                        let [left, right] = &line.cells;
                        format!(
                            "| {} | {} | {} |",
                            markdown_text(&joined(&line.label)),
                            markdown_text(&joined(&left.parts)),
                            markdown_text(&joined(&right.parts))
                        )
                    })
                    .collect();
                blocks.push(format!("{head}\n{}", lines.join("\n")));
                if let Some(inside) = row.inside.as_ref().filter(|inside| inside.cut) {
                    blocks.push(markdown_text(&inside.counts));
                }
            }
            Line::Lone(own) => {
                let [left, _] = &own.cells;
                let place = if left.muted { &columns[1] } else { &columns[0] };
                lone.push(format!(
                    "- {} ({}) · {place}",
                    markdown_text(&own.name),
                    markdown_text(&own.kind)
                ));
            }
            Line::Fold(fold) => folds.push(format!(
                "**{}** {}",
                markdown_text(&fold.title),
                markdown_text(&fold.about)
            )),
            Line::More(text) => lone.push(format!("- {}", markdown_text(text))),
        }
    }
    flush(&mut lone, &mut blocks);
    blocks.append(&mut folds);
    blocks.push(format!("## {}", markdown_text(&catalog.text(keys::LIMITS))));
    let limits: Vec<String> = page
        .limits
        .iter()
        .map(|limit| format!("- {}", markdown_text(limit)))
        .collect();
    blocks.push(limits.join("\n"));
    Some(blocks.join("\n\n") + "\n")
}

fn flush(list: &mut Vec<String>, blocks: &mut Vec<String>) {
    if !list.is_empty() {
        blocks.push(std::mem::take(list).join("\n"));
    }
}

fn gap_markdown(gap: &GapText) -> String {
    let commands: Vec<String> = gap
        .commands
        .iter()
        .map(|command| format!(" {}", markdown_code(command)))
        .collect();
    format!(
        "- **{}** {}{}",
        markdown_text(&gap.what),
        markdown_text(&gap.why),
        commands.concat()
    )
}

// ---------------------------------------------------------------- the clicks and the keys

/// The rows of `page`, for the keyboard.
pub fn stops(page: &Page) -> Vec<Stop> {
    let mut stops = Vec::new();
    for line in &page.lines {
        let (id, open, enter) = match line {
            Line::Row(row) => (&row.id, Some(row.inside.is_some()), Enter::Toggle),
            Line::Lone(own) => (&own.id, None, own.enter.clone()),
            Line::Fold(fold) => (&fold.id, Some(fold.open), Enter::Toggle),
            Line::Section(..) | Line::More(_) => continue,
        };
        stops.push(Stop {
            id: id.clone(),
            parent: None,
            open,
            enter,
        });
        let Line::Row(row) = line else {
            continue;
        };
        let Some(inside) = &row.inside else {
            continue;
        };
        for door in &inside.doors {
            if let Door::Open(own, _, key) = door {
                stops.push(Stop {
                    id: own.clone(),
                    parent: Some(id.clone()),
                    open: None,
                    enter: Enter::Open(key.clone()),
                });
            }
        }
    }
    stops
}

/// Where the current row is in `stops`: the one the user went to, else the first one.
fn current(stops: &[Stop], selected: Option<&String>) -> usize {
    selected
        .and_then(|selected| stops.iter().position(|stop| stop.id == *selected))
        .unwrap_or(0)
}

/// The DOM key of the current row of `page`.
pub fn current_id(page: &Page, ui: &CompareUi) -> Option<String> {
    let stops = stops(page);
    let at = current(&stops, ui.selected.as_ref());
    stops.get(at).map(|stop| stop.id.clone())
}

/// Hides a group, or shows it, in every comparison.
pub fn toggle_group(ui: &mut UiState, group: CompareGroup) -> Vec<Effect> {
    let hidden = &mut ui.compare.hidden;
    if !hidden.remove(&group) {
        hidden.insert(group);
    }
    // "Copied" was about the page with the other groups.
    ui.live.copied = None;
    vec![Effect::SaveCompareHidden(hidden.clone())]
}

/// Unfolds the row `id`, or folds it. It becomes the current one.
pub fn toggle(ui: &mut UiState, id: &str) {
    ui.compare.selected = Some(id.to_string());
    if !ui.compare.unfolded.remove(id) {
        ui.compare.unfolded.insert(id.to_string());
    }
}

/// Opens the page, from the list of the Namespaces or the palette. ⌘[ comes back.
pub fn open(ui: &mut UiState) -> Vec<Effect> {
    crate::keys::go_to(ui, Screen::Compare)
}

/// Does what Enter, or a click, does on the row `id`.
pub fn enter(
    ui: &mut UiState,
    id: &str,
    enter: Enter,
    kinds: &kd_api::resources::KindList,
) -> Vec<Effect> {
    ui.compare.selected = Some(id.to_string());
    match enter {
        Enter::Open(key) => {
            let list = crate::palette::list_screen(&key, kinds);
            crate::drawer::open_object(ui, list, key, DetailTab::Overview)
        }
        Enter::Toggle => {
            toggle(ui, id);
            Vec::new()
        }
        Enter::Nothing => Vec::new(),
    }
}

/// The side of the keys `1` and `2`, by the character or by the place of the key (AZERTY).
pub fn side_key(input: &KeyInput) -> Option<Side> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    match produced.or(input.digit)? {
        1 => Some(Side::Left),
        2 => Some(Side::Right),
        _ => None,
    }
}

/// Keys while the page has the focus (see the module documentation).
pub fn list_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    let shown = ui.compare.shown.take().unwrap_or_default();
    if input.is(&KeyName::Escape) {
        if ui.detail.is_some() {
            return KeyOutcome::handled(crate::keys::close_detail(ui));
        }
        if shown.asks {
            return KeyOutcome::handled(cancel(ui));
        }
        return KeyOutcome::ignored();
    }
    if let Some(side) = side_key(input) {
        return KeyOutcome::handled(toggle_menu(ui, side));
    }
    if shown.asks && input.is(&KeyName::Enter) {
        return KeyOutcome::handled(read(ui));
    }
    if input.is_char("r") {
        return KeyOutcome::handled(if shown.failed { read(ui) } else { refresh() });
    }
    if input.is_char("y") && shown.answered {
        return KeyOutcome::handled(vec![Effect::CopyCompare]);
    }
    let stops = shown.stops;
    let at = current(&stops, ui.compare.selected.as_ref());
    let stop = stops.get(at);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        return match stop {
            Some(stop) => KeyOutcome::handled(enter(ui, &stop.id, stop.enter.clone(), cx.kinds)),
            None => KeyOutcome::ignored(),
        };
    }
    if input.is(&KeyName::ArrowRight) || input.is(&KeyName::ArrowLeft) {
        let unfold = input.is(&KeyName::ArrowRight);
        match stop {
            Some(stop) if stop.open == Some(!unfold) => toggle(ui, &stop.id),
            // ← inside of a row folds that one.
            Some(Stop {
                parent: Some(parent),
                ..
            }) if !unfold => {
                toggle(ui, parent);
                return KeyOutcome::handled(vec![Effect::RevealIssue(parent.clone())]);
            }
            _ => {}
        }
        return KeyOutcome::handled(Vec::new());
    }
    let last = stops.len().saturating_sub(1);
    let target = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        at + 1
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        at.saturating_sub(1)
    } else if input.is(&KeyName::PageDown) {
        at + PAGE
    } else if input.is(&KeyName::PageUp) {
        at.saturating_sub(PAGE)
    } else if input.is(&KeyName::Home) {
        0
    } else if input.is(&KeyName::End) {
        last
    } else {
        return KeyOutcome::ignored();
    };
    let Some(stop) = stops.get(target.min(last)) else {
        return KeyOutcome::handled(Vec::new());
    };
    ui.compare.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

#[cfg(test)]
mod tests;
