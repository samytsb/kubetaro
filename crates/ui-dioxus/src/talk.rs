//! The page "Who can talk to whom" (E1 to E12 of `docs/behaviour.md`), without drawing: its two
//! tabs, the question it asks the host, the popovers that pick an end or a port, its current
//! row and its keys. What it says is in [`words`]; it is drawn by [`crate::ui::talk`].
//!
//! The host reads the policies and works the answer out ([`kd_api::talk`]); the page only asks
//! ([`query`]) and puts the answer in words ([`words::page`]). It says what the
//! NetworkPolicies let through, never that something works: nothing is sent between the Pods.
//!
//! # Keys, while the page has the focus
//!
//! `1` `2` the tabs, `/` picks an end, `p` a port, `x` swaps the two ends, `r` reads the
//! policies again, `j` `k` and the arrows the rules, → unfolds and ← folds, Enter opens the
//! policy of a rule.

use std::collections::BTreeSet;
use std::net::IpAddr;

use kd_api::detail::DetailTab;
use kd_api::resources::{KindList, ResourceId};
use kd_api::talk::{TalkAnswer, TalkEnd, TalkPort, TalkQuery, TalkReport, TalkSidePort};
use kd_api::view::TableId;
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_catalog::talk::keys;

use crate::keys::{Effect, KeyContext, KeyInput, KeyName, KeyOutcome};
use crate::state::{Screen, UiState};
use crate::text::display_safe;

pub mod words;

pub use words::{Line, Page, page};

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// Most rows of a popover: the search finds the others.
const MAX_CHOICES: usize = 100;

/// The kinds of the workloads and of the Service an end can be, with their names: the page
/// says them before the kinds of the cluster are known.
const KINDS: [(&str, &str, &str); 6] = [
    ("apps", "deployments", "Deployment"),
    ("apps", "statefulsets", "StatefulSet"),
    ("apps", "daemonsets", "DaemonSet"),
    ("apps", "replicasets", "ReplicaSet"),
    ("batch", "jobs", "Job"),
    ("", "services", "Service"),
];

// ---------------------------------------------------------------- what the UI owns

/// The two questions of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TalkTab {
    /// "Between two Pods".
    #[default]
    Between,
    /// "Around a Pod".
    Around,
}

impl TalkTab {
    /// The tabs, in order (keys `1` and `2`).
    pub const ALL: [TalkTab; 2] = [TalkTab::Between, TalkTab::Around];

    /// Its title.
    pub fn key(self) -> &'static str {
        match self {
            TalkTab::Between => keys::TAB_BETWEEN,
            TalkTab::Around => keys::TAB_AROUND,
        }
    }
}

/// What a popover picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// Who talks.
    From,
    /// Who is talked to.
    To,
    /// The port.
    Port,
    /// The Pod or the workload of the second tab.
    Who,
}

/// The popover of a token, while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TalkMenu {
    /// What it picks.
    pub field: Field,
    /// The text of its search field.
    pub query: String,
    /// The keyboard row.
    pub cursor: usize,
}

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TalkUi {
    /// The tab.
    pub tab: TalkTab,
    /// Who talks.
    pub from: Option<TalkEnd>,
    /// Who is talked to.
    pub to: Option<TalkEnd>,
    /// The port; `None`: every port.
    pub port: Option<TalkPort>,
    /// The end of the second tab.
    pub who: Option<TalkEnd>,
    /// The current row; `None` until it is moved: the first one.
    pub selected: Option<String>,
    /// The rows that are not as they first show: unfolded for the nearest rule of a way that
    /// is closed, folded for the others.
    pub toggled: BTreeSet<String>,
    /// The popover of a token.
    pub menu: Option<TalkMenu>,
    /// The rows on screen ([`stops`]), there while a key is handled only.
    pub stops: Vec<Stop>,
}

impl TalkUi {
    /// The question the tab asks.
    pub fn query(&self) -> TalkQuery {
        match self.tab {
            TalkTab::Between => TalkQuery::Between {
                from: self.from.clone(),
                to: self.to.clone(),
                port: self.port,
            },
            TalkTab::Around => TalkQuery::Around {
                who: self.who.clone(),
            },
        }
    }

    /// The end `field` picks; none for the port.
    pub fn end(&self, field: Field) -> Option<&TalkEnd> {
        match field {
            Field::From => self.from.as_ref(),
            Field::To => self.to.as_ref(),
            Field::Who => self.who.as_ref(),
            Field::Port => None,
        }
    }

    /// The rows are other ones: the first is the current one, each as it first shows.
    fn new_rows(&mut self) {
        self.selected = None;
        self.toggled.clear();
        self.menu = None;
    }
}

/// The page as it was left, for ⌘[. Two are the same place when they ask the same thing,
/// wherever their current row is.
#[derive(Debug, Clone)]
pub struct Left(Box<TalkUi>);

impl Left {
    /// The page as it is now.
    pub fn of(ui: &TalkUi) -> Left {
        Left(Box::new(TalkUi {
            menu: None,
            stops: Vec::new(),
            ..ui.clone()
        }))
    }

    /// The page again.
    pub fn restored(self) -> TalkUi {
        *self.0
    }
}

impl PartialEq for Left {
    fn eq(&self, other: &Self) -> bool {
        self.0.query() == other.0.query()
    }
}

impl Eq for Left {}

// ---------------------------------------------------------------- what is asked and shown

/// What the page asks the host for, while it is the screen shown (a detail over it too). An
/// end not picked yet is asked for as it is: the answer has what it can be.
pub fn query(ui: &UiState) -> Option<TalkQuery> {
    (ui.screen == Screen::Talk).then(|| ui.talk.query())
}

/// The command to send when the page asks for `wanted` and `sent` is the last question
/// (with its context generation), and the question then in force. `None`: nothing to send.
/// Leaving the page stops what is read for it.
pub fn subscription(
    sent: Option<&(u64, TalkQuery)>,
    context_gen: u64,
    wanted: Option<TalkQuery>,
) -> Option<(Command, Option<(u64, TalkQuery)>)> {
    match wanted {
        Some(query) => {
            let next = (context_gen, query);
            (sent != Some(&next)).then(|| {
                let query = next.1.clone();
                (Command::AskTalk { query }, Some(next))
            })
        }
        None => sent.map(|_| (Command::LeaveTalk, None)),
    }
}

/// The report that answers what the page asks now. One about another question says nothing of
/// this one: the two would be read as one.
pub fn shown<'r>(report: Option<&'r TalkReport>, ui: &TalkUi) -> Option<&'r TalkReport> {
    report.filter(|report| report.answer.is_some() && report.query == ui.query())
}

/// Whether `key` can be an end: a Pod, a workload or a Service.
pub fn is_end(key: &ObjectKey) -> bool {
    key.namespace.is_some() && (key.kind == Kind::Pod || known_kind(key.kind).is_some())
}

fn known_kind(kind: Kind) -> Option<&'static str> {
    KINDS
        .into_iter()
        .find(|(group, plural, _)| kind == Kind::Resource(ResourceId::of(group, plural)))
        .map(|(_, _, name)| name)
}

/// The Kubernetes name of the kind of an end.
fn kind_name(kind: Kind) -> &'static str {
    known_kind(kind).unwrap_or_else(|| kind.as_str())
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

/// An end as its token names it: "payments / api", an address.
pub fn end_text(end: &TalkEnd) -> String {
    match end {
        TalkEnd::Object { key } => match &key.namespace {
            Some(namespace) => format!("{} / {}", safe(namespace), safe(&key.name)),
            None => safe(&key.name),
        },
        TalkEnd::Address { address } => address.to_string(),
    }
}

// ---------------------------------------------------------------- the popovers

/// What a row of a popover picks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// An end.
    End(TalkEnd),
    /// A port; `None`: every port.
    Port(Option<TalkPort>),
}

/// A row of a popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Its name.
    pub label: String,
    /// What it is: the kind of an end, the name of a port.
    pub hint: Option<String>,
    /// It is the one in force.
    pub checked: bool,
    /// What it picks.
    pub pick: Pick,
}

/// The rows of the popover `menu`: the workloads and the Pods whose name or namespace holds
/// the search text, or the address that is typed; the ports of the second end, or the one that
/// is typed.
pub fn choices(
    catalog: &Catalog,
    menu: &TalkMenu,
    ui: &TalkUi,
    report: Option<&TalkReport>,
) -> Vec<Choice> {
    if menu.field == Field::Port {
        return ports(catalog, menu, ui, report);
    }
    let written = menu.query.trim();
    let current = ui.end(menu.field);
    let choice = |end: TalkEnd| Choice {
        label: end_text(&end),
        hint: Some(match &end {
            TalkEnd::Object { key } => kind_name(key.kind).to_string(),
            TalkEnd::Address { .. } => catalog.text(keys::OUTSIDE),
        }),
        checked: current == Some(&end),
        pick: Pick::End(end),
    };
    // The second tab is about the Pods of the cluster: an address has no policy.
    if let Ok(address) = written.parse::<IpAddr>()
        && menu.field != Field::Who
    {
        return vec![choice(TalkEnd::Address { address })];
    }
    let query: String = written
        .to_lowercase()
        .chars()
        .filter(|char| !char.is_whitespace())
        .collect();
    let known = report.map_or(&[][..], |report| &report.choices);
    // A Service, or an address, is one the user came with: the list does not have it.
    let own = current
        .filter(|end| !matches!(end, TalkEnd::Object { key } if known.contains(key)))
        .cloned();
    let known = known.iter().map(|key| TalkEnd::Object { key: key.clone() });
    own.into_iter()
        .chain(known)
        .filter(|end| {
            let text = end_text(end).to_lowercase().replace(' ', "");
            query.is_empty() || text.contains(&query)
        })
        .take(MAX_CHOICES)
        .map(choice)
        .collect()
}

/// The ports of the second end, as the answer has them.
fn known_ports<'r>(ui: &TalkUi, report: Option<&'r TalkReport>) -> &'r [TalkSidePort] {
    let Some(TalkAnswer::Between(between)) = report.and_then(|report| report.answer.as_ref())
    else {
        return &[];
    };
    if ui.to.as_ref() == Some(&between.to.end) {
        &between.to.ports
    } else {
        &[]
    }
}

fn ports(
    catalog: &Catalog,
    menu: &TalkMenu,
    ui: &TalkUi,
    report: Option<&TalkReport>,
) -> Vec<Choice> {
    let choice = |label: String, name: Option<&str>, port: Option<TalkPort>| Choice {
        label,
        hint: name.map(safe),
        checked: ui.port == port,
        pick: Pick::Port(port),
    };
    let query = menu.query.trim().to_lowercase();
    let mut rows = Vec::new();
    if query.is_empty() {
        rows.push(choice(catalog.text(keys::ALL_PORTS), None, None));
    }
    let known = known_ports(ui, report);
    let mut seen: Vec<TalkPort> = Vec::new();
    for side in known {
        let name = side.name.as_deref();
        let holds = side.port.to_string().to_lowercase().contains(&query)
            || name.is_some_and(|name| name.to_lowercase().contains(&query));
        if holds && !seen.contains(&side.port) {
            seen.push(side.port);
            rows.push(choice(side.port.to_string(), name, Some(side.port)));
        }
    }
    let typed = TalkPort::parse(&query).or(ui.port.filter(|_| query.is_empty()));
    if let Some(port) = typed.filter(|port| !seen.contains(port)) {
        rows.push(choice(port.to_string(), None, Some(port)));
    }
    rows
}

/// Opens the popover of `field`, or closes it when it is the one open.
pub fn toggle_menu(ui: &mut UiState, field: Field) -> Vec<Effect> {
    let open = ui.talk.menu.as_ref().map(|menu| menu.field);
    if open == Some(field) {
        return close_menu(ui);
    }
    open_menu(ui, field)
}

/// Opens the popover of `field` on its first row; its search field takes the focus.
pub fn open_menu(ui: &mut UiState, field: Field) -> Vec<Effect> {
    ui.namespace_menu = None;
    ui.row_menu = None;
    ui.talk.menu = Some(TalkMenu {
        field,
        query: String::new(),
        cursor: 0,
    });
    Vec::new()
}

/// Closes the popover: the focus goes back to its region.
pub fn close_menu(ui: &mut UiState) -> Vec<Effect> {
    ui.talk.menu = None;
    Vec::new()
}

/// The search text of the popover changed: its first row is the current one.
pub fn set_menu_query(ui: &mut UiState, query: String) {
    if let Some(menu) = ui.talk.menu.as_mut() {
        menu.query = query;
        menu.cursor = 0;
    }
}

/// Picks a row of the open popover, which closes. The port was one of the end that is left.
pub fn pick(ui: &mut UiState, pick: Pick) -> Vec<Effect> {
    let page = &mut ui.talk;
    let Some(field) = page.menu.as_ref().map(|menu| menu.field) else {
        return Vec::new();
    };
    match (field, pick) {
        (Field::Port, Pick::Port(port)) => page.port = port,
        (Field::From, Pick::End(end)) => page.from = Some(end),
        (Field::To, Pick::End(end)) => {
            if page.to.as_ref() != Some(&end) {
                page.port = None;
            }
            page.to = Some(end);
        }
        (Field::Who, Pick::End(end)) => page.who = Some(end),
        (Field::Port, Pick::End(_)) | (_, Pick::Port(_)) => return Vec::new(),
    }
    page.new_rows();
    Vec::new()
}

/// A key while a popover is open (it keeps every key; the others type in its search
/// field): ↑ ↓ move the keyboard row, Enter picks it, Escape closes, Tab stays in it.
pub fn menu_key(ui: &mut UiState, input: &KeyInput, choices: &[Choice]) -> KeyOutcome {
    let Some(menu) = ui.talk.menu.as_mut() else {
        return KeyOutcome::ignored();
    };
    let last = choices.len().saturating_sub(1);
    let cursor = menu.cursor.min(last);
    let modified = input.command || input.alt;
    match &input.key {
        KeyName::Escape => KeyOutcome::handled(close_menu(ui)),
        KeyName::Enter => KeyOutcome::handled(match choices.get(cursor) {
            Some(choice) => pick(ui, choice.pick.clone()),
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

// ---------------------------------------------------------------- the clicks and the keys

/// A rule the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// Its DOM key.
    pub id: String,
    /// Whether it is unfolded; `None`: it has nothing to unfold.
    pub open: Option<bool>,
    /// The policy Enter opens.
    pub policy: ObjectKey,
}

/// The rules of `page`, for the keyboard.
pub fn stops(page: &Page) -> Vec<Stop> {
    page.lines
        .iter()
        .filter_map(|line| match line {
            Line::Rule(rule) => Some(Stop {
                id: rule.id.clone(),
                open: rule.open,
                policy: rule.policy.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// Where the current row is in `stops`: the one the user went to, else the first one.
fn current(stops: &[Stop], selected: Option<&String>) -> usize {
    selected
        .and_then(|selected| stops.iter().position(|stop| stop.id == *selected))
        .unwrap_or(0)
}

/// The DOM key of the current row of `page`.
pub fn current_id(page: &Page, ui: &TalkUi) -> Option<String> {
    let stops = stops(page);
    let at = current(&stops, ui.selected.as_ref());
    stops.get(at).map(|stop| stop.id.clone())
}

/// Shows a tab. The end of the one that is left is the one of the other, when that one has none.
pub fn set_tab(ui: &mut UiState, tab: TalkTab) {
    let page = &mut ui.talk;
    if page.tab == tab {
        return;
    }
    page.tab = tab;
    let is_object = |end: &&TalkEnd| matches!(end, TalkEnd::Object { .. });
    match tab {
        TalkTab::Around if page.who.is_none() => {
            let ends = [&page.to, &page.from];
            page.who = ends.into_iter().flatten().find(is_object).cloned();
        }
        TalkTab::Between if page.from.is_none() && page.to.is_none() => {
            page.to.clone_from(&page.who);
        }
        _ => {}
    }
    page.new_rows();
}

/// Swaps the two ends. The port was one of the second one.
pub fn swap(ui: &mut UiState) {
    let page = &mut ui.talk;
    std::mem::swap(&mut page.from, &mut page.to);
    page.port = None;
    page.new_rows();
}

/// Unfolds the rule `id`, or folds it. It becomes the current one.
pub fn toggle(ui: &mut UiState, id: &str) {
    ui.talk.selected = Some(id.to_string());
    if !ui.talk.toggled.remove(id) {
        ui.talk.toggled.insert(id.to_string());
    }
}

/// Reads the policies again.
pub fn refresh() -> Vec<Effect> {
    vec![Effect::Send {
        table: TableId::Pods,
        command: Command::RefreshTalk,
    }]
}

/// Shows who may come in to the object `key` and where it may go, from any screen. It is the
/// one talked to on the other tab. ⌘[ comes back.
pub fn open_around(ui: &mut UiState, key: ObjectKey) -> Vec<Effect> {
    let effects = crate::keys::go_to(ui, Screen::Talk);
    let end = TalkEnd::Object { key };
    ui.talk = TalkUi {
        tab: TalkTab::Around,
        to: Some(end.clone()),
        who: Some(end),
        ..TalkUi::default()
    };
    effects
}

/// A click on the link of a detail: [`open_around`], unless it is the second click of the
/// double click that opened the detail.
pub fn link_click(ui: &mut UiState, key: ObjectKey) -> Vec<Effect> {
    if ui.detail_click_guarded() {
        return Vec::new();
    }
    crate::keys::chain_click(ui, |ui| open_around(ui, key))
}

/// Opens the policy of the rule `id` over its own list ([`crate::drawer::open_object`]): that
/// rule is the current one, there again once the detail is closed.
pub fn open_policy(ui: &mut UiState, id: &str, policy: ObjectKey, kinds: &KindList) -> Vec<Effect> {
    ui.talk.selected = Some(id.to_string());
    let list = crate::palette::list_screen(&policy, kinds);
    crate::drawer::open_object(ui, list, policy, DetailTab::Overview)
}

/// A click on a rule, beside its link: it is the current one, and unfolds or folds.
pub fn click(ui: &mut UiState, id: &str, unfolds: bool) -> Vec<Effect> {
    if unfolds {
        toggle(ui, id);
    } else {
        ui.talk.selected = Some(id.to_string());
    }
    Vec::new()
}

/// The tab of a digit key, by the character it produces or by its place (AZERTY).
pub fn tab_key(input: &KeyInput) -> Option<TalkTab> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    let index = usize::from(produced.or(input.digit)?).checked_sub(1)?;
    TalkTab::ALL.get(index).copied()
}

/// The end `/` picks: the first one that misses, else the one that is talked to.
fn end_to_pick(ui: &TalkUi) -> Field {
    match ui.tab {
        TalkTab::Around => Field::Who,
        TalkTab::Between if ui.from.is_none() => Field::From,
        TalkTab::Between => Field::To,
    }
}

/// Keys while the page has the focus (see the module documentation).
pub fn list_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    if input.is(&KeyName::Escape) {
        if ui.detail.is_some() {
            return KeyOutcome::handled(crate::keys::close_detail(ui));
        }
        return KeyOutcome::ignored();
    }
    if let Some(tab) = tab_key(input) {
        set_tab(ui, tab);
        return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
    }
    if input.is_char("/") {
        let field = end_to_pick(&ui.talk);
        return KeyOutcome::handled(open_menu(ui, field));
    }
    if input.is_char("r") {
        return KeyOutcome::handled(refresh());
    }
    let is_between = ui.talk.tab == TalkTab::Between;
    if input.is_char("p") && is_between {
        return KeyOutcome::handled(open_menu(ui, Field::Port));
    }
    if input.is_char("x") && is_between {
        swap(ui);
        return KeyOutcome::handled(Vec::new());
    }
    let stops = std::mem::take(&mut ui.talk.stops);
    let at = current(&stops, ui.talk.selected.as_ref());
    let stop = stops.get(at);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        return match stop {
            Some(stop) => {
                let policy = stop.policy.clone();
                KeyOutcome::handled(open_policy(ui, &stop.id, policy, cx.kinds))
            }
            None => KeyOutcome::ignored(),
        };
    }
    if input.is(&KeyName::ArrowRight) || input.is(&KeyName::ArrowLeft) {
        let unfold = input.is(&KeyName::ArrowRight);
        if let Some(stop) = stop.filter(|stop| stop.open == Some(!unfold)) {
            toggle(ui, &stop.id);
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
    ui.talk.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

#[cfg(test)]
mod tests;
