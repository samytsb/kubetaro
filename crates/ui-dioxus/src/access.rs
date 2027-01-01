//! The page "Access rights" (Q1 to Q8 of `docs/behaviour.md`), without drawing: its two
//! tabs, the question it asks the host, the popovers that pick an account, a verb or a
//! resource, its lines with their words, its current row and its keys. It is drawn by
//! [`crate::ui::access`].
//!
//! The host works the rights out ([`kd_api::access`]); the page only asks ([`query`]) and
//! puts the answer in words ([`page`]). An answer that misses something says so, and never
//! says "nobody".
//!
//! # Keys, while the page has the focus
//!
//! `1` `2` the tabs, `n` the next right, `/` finds a resource or an account, `r` reads the
//! roles again, `j` `k` and the arrows the rows, → unfolds and ← folds, Enter opens the
//! rights of an account, or the role of a right.

use std::collections::BTreeSet;

use kd_api::access::{
    AccessAnswer, AccessPlace, AccessQuery, AccessQuestion, AccessReport, AccessRight,
    AccessSource, AccessTarget, AccessYou, Account, AccountAnswer, AccountKind,
    GROUP_AUTHENTICATED, GROUP_SERVICE_ACCOUNTS, GROUP_UNAUTHENTICATED, Grant, Held, Holder,
    HolderList, RbacList, RbacName, RightGroup, RightRow, SensitiveRight, USER_ANONYMOUS,
    WhoAnswer,
};
use kd_api::codes::param;
use kd_api::detail::DetailTab;
use kd_api::resources::{KindList, ResourceId, ResourceKind};
use kd_api::view::TableId;
use kd_api::{Code, Command, Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_catalog::rights::keys;

use crate::keys::{Effect, KeyContext, KeyInput, KeyName, KeyOutcome};
use crate::state::{Screen, UiState};
use crate::text::display_safe;

/// The API group of the roles and the bindings.
const RBAC_GROUP: &str = "rbac.authorization.k8s.io";

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// Most names a row says before "and 3 others".
const MAX_NAMES: usize = 3;

/// Most resources a row says before "and 41 others".
const MAX_RESOURCES: usize = 4;

/// Most rows of a popover: the search finds the others.
const MAX_CHOICES: usize = 100;

/// Most rights the sentence of an account says.
const MAX_SAID: usize = 3;

/// The verbs the popover offers; any other can be typed.
const VERBS: [&str; 15] = [
    "get",
    "list",
    "watch",
    "create",
    "update",
    "patch",
    "delete",
    "deletecollection",
    "*",
    "approve",
    "bind",
    "escalate",
    "impersonate",
    "sign",
    "use",
];

/// The subresources the popover offers beside the kinds of the cluster.
const SUBRESOURCES: [&str; 11] = [
    "pods/attach",
    "pods/ephemeralcontainers",
    "pods/eviction",
    "pods/exec",
    "pods/log",
    "pods/portforward",
    "deployments/scale",
    "statefulsets/scale",
    "serviceaccounts/token",
    "services/proxy",
    "nodes/proxy",
];

// ---------------------------------------------------------------- what the UI owns

/// The two questions of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessTab {
    /// "Who has this right".
    #[default]
    Who,
    /// "The rights of an account".
    Account,
}

impl AccessTab {
    /// The tabs, in order (keys `1` and `2`).
    pub const ALL: [AccessTab; 2] = [AccessTab::Who, AccessTab::Account];

    /// Its title.
    pub fn key(self) -> &'static str {
        match self {
            AccessTab::Who => keys::TAB_WHO,
            AccessTab::Account => keys::TAB_ACCOUNT,
        }
    }
}

/// The rights of the filter row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Asked {
    /// "Read Secrets".
    #[default]
    ReadSecrets,
    /// "Open a shell".
    OpenShell,
    /// "Delete".
    Delete,
    /// "Change the rights".
    ChangeRights,
    /// "Do everything".
    Everything,
    /// "Other…": the verb and the resource of two more tokens.
    Other,
}

impl Asked {
    /// The rights, in order.
    pub const ALL: [Asked; 6] = [
        Asked::ReadSecrets,
        Asked::OpenShell,
        Asked::Delete,
        Asked::ChangeRights,
        Asked::Everything,
        Asked::Other,
    ];

    /// Its text.
    pub fn key(self) -> &'static str {
        match self {
            Asked::ReadSecrets => keys::ASK_SECRETS,
            Asked::OpenShell => keys::ASK_SHELL,
            Asked::Delete => keys::ASK_DELETE,
            Asked::ChangeRights => keys::ASK_RIGHTS,
            Asked::Everything => keys::ASK_EVERYTHING,
            Asked::Other => keys::ASK_OTHER,
        }
    }

    /// The one after it, the first one after the last.
    fn next(self) -> Asked {
        let at = Asked::ALL.iter().position(|asked| *asked == self);
        let next = at.map_or(0, |at| (at + 1) % Asked::ALL.len());
        Asked::ALL.get(next).copied().unwrap_or_default()
    }
}

/// What a popover picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The account of the second tab.
    Account,
    /// The groups of a user.
    Groups,
    /// The verb of "Other…".
    Verb,
    /// The resource of "Other…".
    Resource,
}

/// The popover of a token, while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessMenu {
    /// What it picks.
    pub field: Field,
    /// The text of its search field.
    pub query: String,
    /// The keyboard row.
    pub cursor: usize,
}

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUi {
    /// The tab.
    pub tab: AccessTab,
    /// The right of the first tab.
    pub asked: Asked,
    /// The verb of "Other…".
    pub verb: String,
    /// The resource of "Other…", as the user wrote it.
    pub resource: String,
    /// The account of the second tab. `None`: the one of the user ("You").
    pub account: Option<Account>,
    /// The groups given for a user, which the cluster does not know.
    pub groups: Vec<String>,
    /// The current row; `None` until it is moved: the first one.
    pub selected: Option<String>,
    /// The unfolded rows and lines.
    pub unfolded: BTreeSet<String>,
    /// The popover of a token.
    pub menu: Option<AccessMenu>,
    /// The rows on screen ([`stops`]), there while a key is handled only.
    pub stops: Vec<Stop>,
}

impl Default for AccessUi {
    fn default() -> Self {
        AccessUi {
            tab: AccessTab::default(),
            asked: Asked::default(),
            verb: "create".to_string(),
            resource: "pods".to_string(),
            account: None,
            groups: Vec::new(),
            selected: None,
            unfolded: BTreeSet::new(),
            menu: None,
            stops: Vec::new(),
        }
    }
}

impl AccessUi {
    /// What stays from one context to the next: the right asked for.
    pub fn for_new_context(&self) -> AccessUi {
        AccessUi {
            asked: self.asked,
            verb: self.verb.clone(),
            resource: self.resource.clone(),
            ..AccessUi::default()
        }
    }

    /// Whether it asks what `other` asks.
    fn asks_as(&self, other: &AccessUi) -> bool {
        self.tab == other.tab
            && match self.tab {
                AccessTab::Who => {
                    self.asked == other.asked
                        && (self.asked != Asked::Other
                            || (self.verb == other.verb && self.resource == other.resource))
                }
                AccessTab::Account => self.account == other.account && self.groups == other.groups,
            }
    }

    /// The rows are other ones: the first is the current one, nothing is unfolded.
    fn new_rows(&mut self) {
        self.selected = None;
        self.unfolded.clear();
        self.menu = None;
    }
}

/// The page as it was left, for ⌘[. Two are the same place when they ask the same thing,
/// wherever their current row is.
#[derive(Debug, Clone)]
pub struct Left(Box<AccessUi>);

impl Left {
    /// The page as it is now.
    pub fn of(ui: &AccessUi) -> Left {
        Left(Box::new(AccessUi {
            menu: None,
            stops: Vec::new(),
            ..ui.clone()
        }))
    }

    /// The page again.
    pub fn restored(self) -> AccessUi {
        *self.0
    }
}

impl PartialEq for Left {
    fn eq(&self, other: &Self) -> bool {
        self.0.asks_as(&other.0)
    }
}

impl Eq for Left {}

// ---------------------------------------------------------------- what is asked and shown

/// What a text names, as kubectl reads it: `ingresses`, `applications.argoproj.io`,
/// `deployments/scale`, `/metrics`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// The resource or the URL.
    pub on: AccessTarget,
    /// Its kind, when the cluster serves it.
    pub kind: Option<ResourceId>,
}

impl Named {
    /// Whether it is a resource the app does not know on this cluster.
    pub fn is_unknown(&self) -> bool {
        self.kind.is_none()
            && matches!(&self.on, AccessTarget::Resource { resource, .. } if !resource.starts_with('*'))
    }
}

/// What `text` names on a cluster that serves `kinds`.
pub fn resolve(text: &str, kinds: &KindList) -> Named {
    let text = text.trim();
    if text.starts_with('/') {
        return Named {
            on: AccessTarget::Url(text.to_string()),
            kind: None,
        };
    }
    let (name, sub) = match text.split_once('/') {
        Some((name, sub)) => (name, Some(sub)),
        None => (text, None),
    };
    let (name, group) = match name.split_once('.') {
        Some((name, group)) => (name, Some(group)),
        None => (name, None),
    };
    let name = name.to_lowercase();
    let known = kinds
        .kinds
        .iter()
        .filter(|kind| kind.plural == name || kind.name.to_lowercase() == name)
        .filter(|kind| group.is_none_or(|group| kind.group == group))
        // The core group first, as kubectl does.
        .min_by_key(|kind| !kind.group.is_empty());
    let plural = known.map_or(name, |kind| kind.plural.clone());
    let group = match (known, group) {
        (Some(kind), _) => kind.group.clone(),
        (None, Some(group)) => group.to_string(),
        (None, None) if plural == "*" => "*".to_string(),
        (None, None) => String::new(),
    };
    Named {
        on: AccessTarget::Resource {
            group,
            resource: match sub {
                Some(sub) => format!("{plural}/{sub}"),
                None => plural,
            },
            namespaced: known.is_none_or(|kind| kind.namespaced),
        },
        kind: known.map(|kind| kind.id),
    }
}

/// The right the first tab asks for.
pub fn question(ui: &AccessUi, kinds: &KindList) -> AccessQuestion {
    match ui.asked {
        Asked::ReadSecrets => AccessQuestion::ReadSecrets,
        Asked::OpenShell => AccessQuestion::OpenShell,
        Asked::Delete => AccessQuestion::Delete,
        Asked::ChangeRights => AccessQuestion::ChangeRights,
        Asked::Everything => AccessQuestion::Everything,
        Asked::Other => AccessQuestion::Other(AccessRight {
            verb: ui.verb.clone(),
            on: resolve(&ui.resource, kinds).on,
        }),
    }
}

/// The account of the second tab with the groups to look in: the one picked, else the user
/// (`you`, once the API server said who it is).
pub fn account_shown(ui: &AccessUi, you: Option<&AccessYou>) -> Option<(Account, Vec<String>)> {
    match &ui.account {
        Some(account) => Some((account.clone(), ui.groups.clone())),
        None => you.map(|you| (you.account.clone(), you.groups.clone())),
    }
}

/// What the page asks the host for, while it is the screen shown (a detail over it too).
/// The second tab without an account yet asks the question of the first one: the reading
/// says who the user is.
pub fn query(ui: &UiState, kinds: &KindList, you: Option<&AccessYou>) -> Option<AccessQuery> {
    if ui.screen != Screen::Access {
        return None;
    }
    let account = match ui.access.tab {
        AccessTab::Who => None,
        AccessTab::Account => account_shown(&ui.access, you),
    };
    Some(match account {
        Some((account, groups)) => AccessQuery::Account { account, groups },
        None => AccessQuery::Who {
            question: question(&ui.access, kinds),
            namespaces: ui.namespace.iter().map(str::to_string).collect(),
        },
    })
}

/// The command to send when the page asks for `wanted` and `sent` is the last question
/// (with its context generation), and the question then in force. `None`: nothing to send.
/// Leaving the page stops what is read for it.
pub fn subscription(
    sent: Option<&(u64, AccessQuery)>,
    context_gen: u64,
    wanted: Option<AccessQuery>,
) -> Option<(Command, Option<(u64, AccessQuery)>)> {
    match wanted {
        Some(query) => {
            let next = (context_gen, query);
            (sent != Some(&next)).then(|| {
                let query = next.1.clone();
                (Command::AskAccess { query }, Some(next))
            })
        }
        None => sent.map(|_| (Command::LeaveAccess, None)),
    }
}

/// The answer the tab may show: one to its own question. Another right or another account
/// shows the last answer, which says what it is about, until the new one is there.
pub fn shown(report: Option<&AccessReport>, tab: AccessTab) -> Option<&AccessReport> {
    report.filter(|report| {
        matches!(
            (tab, &report.answer),
            (AccessTab::Who, Some(AccessAnswer::Who(_)))
                | (AccessTab::Account, Some(AccessAnswer::Account(_)))
        )
    })
}

/// Whether the second tab waits for an account to be picked: the roles are read, and the API
/// server did not say who the user is.
pub fn must_choose(report: Option<&AccessReport>, ui: &AccessUi) -> bool {
    ui.tab == AccessTab::Account
        && ui.account.is_none()
        && report.is_some_and(|report| {
            report.you.is_none() && report.read_at.is_some() && !report.reading
        })
}

/// The lists that were not read whole and that this answer needs: those of a namespace do
/// not count when the question is about namespaces that were read.
fn gaps(report: &AccessReport) -> impl Iterator<Item = &kd_api::access::AccessGap> {
    let picked: &[String] = match &report.query {
        AccessQuery::Who { namespaces, .. } => namespaces,
        AccessQuery::Account { .. } => &[],
    };
    report.gaps.iter().filter(move |gap| {
        let read = !picked.is_empty()
            && picked
                .iter()
                .all(|namespace| gap.read_in.contains(namespace));
        !(gap.list.is_namespaced() && read)
    })
}

// ---------------------------------------------------------------- the lines of the page

/// How a part of a text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// As the row.
    Plain,
    /// What the row is about.
    Strong,
    /// The name of an object, in mono.
    Mono,
    /// Beside what matters.
    Muted,
}

/// A part of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The text.
    pub text: String,
    /// How it is drawn.
    pub tone: Tone,
}

fn part(text: impl Into<String>, tone: Tone) -> Part {
    Part {
        text: text.into(),
        tone,
    }
}

/// The text of `parts`, without its drawing.
pub fn joined(parts: &[Part]) -> String {
    parts.iter().map(|part| part.text.as_str()).collect()
}

/// The icon of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// An account.
    Account(AccountKind),
    /// A right of a section.
    Right(RightGroup),
}

/// What Enter does on a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Enter {
    /// The rights of this account.
    Rights(Account),
    /// The detail of this role or binding.
    Open(ObjectKey),
    /// It unfolds or folds.
    Toggle,
}

/// Where a right holds, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceText {
    /// "everywhere", a namespace, "3 namespaces".
    pub text: String,
    /// Every namespace, when the text counts them.
    pub title: Option<String>,
    /// In every namespace.
    pub everywhere: bool,
}

/// A name that opens its object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The kind, for a role ("ClusterRole").
    pub kind: Option<&'static str>,
    /// The name.
    pub name: String,
    /// What it opens; `None` for what does not exist.
    pub opens: Option<ObjectKey>,
}

/// One row of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Its DOM key, unique on the page.
    pub id: String,
    /// The row it is inside of, once that one is unfolded.
    pub parent: Option<String>,
    /// Its icon; none inside of another row.
    pub icon: Option<Icon>,
    /// The account, or the right.
    pub name: Vec<Part>,
    /// The verbs.
    pub verbs: String,
    /// Where it holds.
    pub place: PlaceText,
    /// The role that gives it.
    pub role: Link,
    /// The binding that gives the role.
    pub binding: Link,
    /// "and 2 others", when other bindings give it too.
    pub others: Option<String>,
    /// Whether it is unfolded; `None`: there is nothing more to show.
    pub open: Option<bool>,
    /// What Enter does.
    pub enter: Enter,
}

/// A line that holds rows, folded at first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fold {
    /// Its DOM key.
    pub id: String,
    /// What it holds.
    pub title: String,
    /// What that is.
    pub text: String,
    /// It is unfolded.
    pub open: bool,
}

/// One line of the page, from top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// The title of a section, and how many rows it has.
    Section(String, u64),
    /// A row.
    Row(Box<Row>),
    /// A folded line.
    Fold(Fold),
    /// Text under a row: all its resources, or how many rows are not shown.
    Text(String),
    /// A sentence about the rows above.
    Note(String),
}

/// A list that was not read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapText {
    /// Why, then what may be missing because of it.
    pub text: String,
    /// The command that checks the permission.
    pub command: Option<String>,
}

/// The answer in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// What makes the answer incomplete.
    pub gaps: Vec<GapText>,
    /// The answer in one sentence.
    pub lede: String,
    /// The facts under it.
    pub facts: Vec<Vec<Part>>,
    /// The title of the first column.
    pub first_column: String,
    /// The table and what follows it.
    pub lines: Vec<Line>,
    /// What the page does not know.
    pub limits: Vec<String>,
}

fn number(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

fn safe(text: &str) -> String {
    display_safe(text).into_owned()
}

/// One space between the words, none at the end: a sentence without a place leaves two.
fn tidy(text: &str) -> String {
    text.split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text with a capital first letter.
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// "a, b and c"; the names in `tone`.
pub(crate) fn list_of(catalog: &Catalog, names: &[String], tone: Tone) -> Vec<Part> {
    let Some((last, before)) = names.split_last() else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    for (index, name) in before.iter().enumerate() {
        if index > 0 {
            parts.push(part(", ", Tone::Muted));
        }
        parts.push(part(name, tone));
    }
    if !before.is_empty() {
        let and: String = catalog
            .text_segments(keys::AND, &[("a", ""), ("b", "")])
            .into_iter()
            .map(|segment| segment.text)
            .collect();
        parts.push(part(and, Tone::Muted));
    }
    parts.push(part(last, tone));
    parts
}

/// "and 3 others".
fn others(catalog: &Catalog, count: usize) -> String {
    catalog.text_count(keys::OTHERS, number(count), &[])
}

/// The object of a role or a binding.
fn object(list: RbacList, name: &RbacName) -> ObjectKey {
    ObjectKey {
        kind: Kind::Resource(ResourceId::of(RBAC_GROUP, list.plural())),
        namespace: name.namespace.clone(),
        name: name.name.clone(),
    }
}

fn role_link(role: &RbacName) -> Link {
    let (kind, list) = match role.namespace {
        None => ("ClusterRole", RbacList::ClusterRoles),
        Some(_) => ("Role", RbacList::Roles),
    };
    Link {
        kind: Some(kind),
        name: safe(&role.name),
        opens: Some(object(list, role)),
    }
}

fn binding_link(binding: &RbacName) -> Link {
    let list = match binding.namespace {
        None => RbacList::ClusterRoleBindings,
        Some(_) => RbacList::RoleBindings,
    };
    Link {
        kind: None,
        name: safe(&binding.name),
        opens: Some(object(list, binding)),
    }
}

fn place_text(catalog: &Catalog, place: &AccessPlace) -> PlaceText {
    match place {
        AccessPlace::Everywhere => PlaceText {
            text: catalog.text(keys::EVERYWHERE),
            title: None,
            everywhere: true,
        },
        AccessPlace::Namespaces(namespaces) => {
            let names: Vec<String> = namespaces.iter().map(|name| safe(name)).collect();
            match names.as_slice() {
                [one] => PlaceText {
                    text: one.clone(),
                    title: None,
                    everywhere: false,
                },
                many => PlaceText {
                    text: catalog.text_count(keys::NAMESPACES, number(many.len()), &[]),
                    title: Some(many.join(", ")),
                    everywhere: false,
                },
            }
        }
    }
}

/// The verbs of `held` together, in their order.
fn verbs(held: &[Held]) -> String {
    let mut all: Vec<&str> = Vec::new();
    for verb in held.iter().flat_map(|held| &held.verbs) {
        if !all.contains(&verb.as_str()) {
            all.push(verb);
        }
    }
    safe(&all.join(" "))
}

/// The kind `held` is about, when the cluster serves it.
fn kind_of<'a>(held: &Held, kinds: &'a KindList) -> Option<&'a ResourceKind> {
    held.groups
        .iter()
        .find_map(|group| kinds.get(ResourceId::of(group, &held.resource)))
        .or_else(|| {
            // Every group: the kind of that name, when there is one only.
            let mut named = kinds
                .kinds
                .iter()
                .filter(|kind| kind.plural == held.resource);
            let first = named.next();
            first.filter(|_| held.groups.iter().any(|group| group == "*") && named.next().is_none())
        })
}

/// A resource as a person reads it: "Ingresses", "Every resource", or as RBAC writes it.
fn resource_text(catalog: &Catalog, kinds: &KindList, held: &Held) -> String {
    if held.resource == "*" {
        return if held.groups.iter().any(|group| group == "*") {
            catalog.text(keys::ALL_RESOURCES)
        } else {
            let groups: Vec<&str> = held
                .groups
                .iter()
                .map(|group| if group.is_empty() { "core" } else { group })
                .collect();
            catalog.text_with(keys::ALL_OF_GROUP, &[("group", &safe(&groups.join(", ")))])
        };
    }
    match kind_of(held, kinds) {
        Some(kind) => safe(&catalog.kind_label(kind)),
        None => safe(&held.resource),
    }
}

fn resource_texts(catalog: &Catalog, kinds: &KindList, held: &[Held]) -> Vec<String> {
    let mut texts: Vec<String> = Vec::with_capacity(held.len());
    for held in held {
        let text = resource_text(catalog, kinds, held);
        if !texts.contains(&text) {
            texts.push(text);
        }
    }
    texts
}

/// ", only db and stripe-keys".
fn only(catalog: &Catalog, names: &[String]) -> Vec<Part> {
    if names.is_empty() {
        return Vec::new();
    }
    let mut said: Vec<String> = names
        .iter()
        .take(MAX_NAMES)
        .map(|name| safe(name))
        .collect();
    let more = names.len() - said.len();
    let mut parts = Vec::new();
    for segment in catalog.text_segments(keys::ONLY, &[("names", "\u{0}")]) {
        if !segment.mono {
            parts.push(part(segment.text, Tone::Muted));
        } else if more == 0 {
            parts.extend(list_of(catalog, &said, Tone::Mono));
        } else {
            let last = said.pop().unwrap_or_default();
            for name in said.drain(..) {
                parts.push(part(name, Tone::Mono));
                parts.push(part(", ", Tone::Muted));
            }
            parts.push(part(last, Tone::Mono));
            parts.push(part(format!(" {}", others(catalog, more)), Tone::Muted));
        }
    }
    parts
}

/// Who an account that stands for many is, in words.
fn in_words(catalog: &Catalog, account: &Account) -> Option<String> {
    if !account.is_everybody() {
        return None;
    }
    Some(match account.name.as_str() {
        GROUP_AUTHENTICATED => catalog.text(keys::IS_AUTHENTICATED),
        GROUP_UNAUTHENTICATED | USER_ANONYMOUS => catalog.text(keys::IS_UNAUTHENTICATED),
        GROUP_SERVICE_ACCOUNTS => catalog.text(keys::IS_SERVICE_ACCOUNTS),
        name => {
            let namespace = name.rsplit(':').next().unwrap_or_default();
            catalog.text_with(
                keys::IS_SERVICE_ACCOUNTS_OF,
                &[("namespace", &safe(namespace))],
            )
        }
    })
}

/// An account as a row names it: "**alice**", "argocd / **server**".
fn account_parts(catalog: &Catalog, account: &Account) -> Vec<Part> {
    let mut parts = Vec::new();
    if account.kind == AccountKind::ServiceAccount {
        parts.push(part(
            format!("{} / ", safe(&account.namespace)),
            Tone::Plain,
        ));
    }
    parts.push(part(safe(&account.name), Tone::Strong));
    if let Some(words) = in_words(catalog, account) {
        parts.push(part(format!(", {words}"), Tone::Muted));
    }
    parts
}

/// The word of the kind of an account, and its name in one text.
pub fn account_text(catalog: &Catalog, account: &Account) -> (String, String) {
    let name = safe(&account.name);
    match account.kind {
        AccountKind::Group => (catalog.text(keys::GROUP), name),
        AccountKind::User => (catalog.text(keys::USER), name),
        AccountKind::ServiceAccount => (
            "ServiceAccount".to_string(),
            format!("{} / {name}", safe(&account.namespace)),
        ),
    }
}

/// The answer of `report` in words, with the rows `ui` unfolded. `None`: no answer yet.
pub fn page(
    catalog: &Catalog,
    kinds: &KindList,
    report: &AccessReport,
    ui: &AccessUi,
) -> Option<Page> {
    let gap_texts: Vec<GapText> = gaps(report).map(|gap| gap_text(catalog, gap)).collect();
    let words = Words {
        catalog,
        kinds,
        unfolded: &ui.unfolded,
        incomplete: !gap_texts.is_empty(),
    };
    let mut page = match (&report.answer, &report.query) {
        (
            Some(AccessAnswer::Who(answer)),
            AccessQuery::Who {
                question,
                namespaces,
            },
        ) => words.who(answer, question, namespaces),
        (Some(AccessAnswer::Account(answer)), AccessQuery::Account { account, .. }) => {
            words.account(answer, account, ui.account.is_none())
        }
        _ => return None,
    };
    page.gaps = gap_texts;
    // What the app does not know on this cluster is taken as it is written.
    if ui.tab == AccessTab::Who
        && ui.asked == Asked::Other
        && resolve(&ui.resource, kinds).is_unknown()
    {
        let resource = safe(&ui.resource);
        page.facts.push(vec![part(
            catalog.text_with(keys::NOT_SERVED, &[("resource", &resource)]),
            Tone::Plain,
        )]);
    }
    Some(page)
}

fn gap_text(catalog: &Catalog, gap: &kd_api::access::AccessGap) -> GapText {
    let missing = match gap.list {
        RbacList::ClusterRoleBindings => keys::MISSING_CLUSTER_BINDINGS,
        RbacList::RoleBindings => keys::MISSING_BINDINGS,
        RbacList::ClusterRoles | RbacList::Roles => keys::MISSING_ROLES,
    };
    // The names the cluster gave are drawn as text.
    let mut params = gap.params.clone();
    if let Some(user) = params.get_mut(param::USER) {
        *user = safe(user);
    }
    let mut text = catalog.message(gap.code, &params, 0);
    text.push_str(&catalog.text(missing));
    if !gap.read_in.is_empty() {
        let namespaces: Vec<String> = gap.read_in.iter().map(|name| safe(name)).collect();
        let read = catalog.text_with(
            keys::READ_IN,
            &[(
                "namespaces",
                &joined(&list_of(catalog, &namespaces, Tone::Plain)),
            )],
        );
        text = format!("{text} {read}");
    }
    GapText {
        text,
        command: (gap.code == Code::AccessForbidden)
            .then(|| gap.params.get(param::COMMAND).cloned())
            .flatten(),
    }
}

/// What puts an answer in words.
struct Words<'a> {
    catalog: &'a Catalog,
    kinds: &'a KindList,
    unfolded: &'a BTreeSet<String>,
    /// Some of the roles or the bindings could not be read.
    incomplete: bool,
}

impl Words<'_> {
    fn is_open(&self, id: &str) -> bool {
        self.unfolded.contains(id)
    }

    // ---- who has this right

    fn who(&self, answer: &WhoAnswer, question: &AccessQuestion, namespaces: &[String]) -> Page {
        let mut lines = Vec::new();
        for (title, prefix, list) in [
            (keys::SECTION_PEOPLE, "people", &answer.people),
            (
                keys::SECTION_SERVICE_ACCOUNTS,
                "accounts",
                &answer.service_accounts,
            ),
        ] {
            if list.total > 0 {
                let title = self.catalog.text(title);
                lines.push(Line::Section(title, number(list.total)));
                self.holders(&mut lines, prefix, list, question, None);
            }
        }
        let count = |list: &HolderList| self.catalog.count(number(list.total));
        if answer.by_pod.total > 0 {
            self.fold(
                &mut lines,
                "by-pod",
                self.catalog
                    .text_count(keys::BY_POD, number(answer.by_pod.total), &[]),
                self.catalog.text(keys::BY_POD_TEXT),
                |lines, id| self.holders(lines, "by-pod", &answer.by_pod, question, Some(id)),
            );
        }
        if answer.kubernetes.total > 0 {
            self.fold(
                &mut lines,
                "kubernetes",
                self.catalog
                    .text_with(keys::KUBERNETES, &[("number", &count(&answer.kubernetes))]),
                self.catalog.text(keys::KUBERNETES_TEXT),
                |lines, id| {
                    self.holders(lines, "kubernetes", &answer.kubernetes, question, Some(id));
                },
            );
        }
        Page {
            gaps: Vec::new(),
            lede: self.who_lede(answer, question, namespaces),
            facts: Vec::new(),
            first_column: self.catalog.text(keys::COL_ACCOUNT),
            lines,
            limits: [keys::LIMIT_RBAC, keys::LIMIT_GROUPS, keys::LIMIT_MASTERS]
                .map(|key| self.catalog.text(key))
                .to_vec(),
        }
    }

    /// "4 people or groups and 3 ServiceAccounts can read the Secrets of payments".
    fn who_lede(
        &self,
        answer: &WhoAnswer,
        question: &AccessQuestion,
        namespaces: &[String],
    ) -> String {
        let catalog = self.catalog;
        let what = self.right(question, namespaces);
        let what = [("do", what.as_str())];
        let (people, programs) = (answer.people.total, answer.service_accounts.total);
        let everyone = |names: &[&str]| {
            answer.people.rows.iter().any(|holder| {
                holder.names.is_empty() && names.contains(&holder.account.name.as_str())
            })
        };
        if people + programs == 0 {
            let key = if self.incomplete {
                keys::NONE_FOUND
            } else if answer.kubernetes.total > 0 {
                keys::ONLY_KUBERNETES
            } else if answer.by_pod.total > 0 {
                keys::ONLY_BY_POD
            } else {
                keys::NOBODY
            };
            return catalog.text_with(key, &what);
        }
        let (who, count) = if everyone(&[GROUP_UNAUTHENTICATED, USER_ANONYMOUS]) {
            (catalog.text(keys::ANYBODY), 1)
        } else if everyone(&[GROUP_AUTHENTICATED]) {
            (catalog.text(keys::EVERYBODY), 1)
        } else {
            let counted: Vec<String> = [(keys::PEOPLE, people), (keys::SERVICE_ACCOUNTS, programs)]
                .into_iter()
                .filter(|(_, count)| *count > 0)
                .map(|(key, count)| catalog.text_count(key, number(count), &[]))
                .collect();
            let who = joined(&list_of(catalog, &counted, Tone::Plain));
            let who = if self.incomplete {
                catalog.text_with(keys::AT_LEAST, &[("who", &who)])
            } else {
                who
            };
            (who, people + programs)
        };
        let [what] = what;
        catalog.text_count(keys::CAN, number(count), &[("who", &who), what])
    }

    /// What is asked, after "can": "read the Secrets of payments".
    fn right(&self, question: &AccessQuestion, namespaces: &[String]) -> String {
        let catalog = self.catalog;
        let place = |one: &str, any: &str, some: &str| match namespaces {
            [] => catalog.text(any),
            [namespace] => catalog.text_with(one, &[("namespace", &safe(namespace))]),
            many => catalog.text_with(some, &[("number", &catalog.count(number(many.len())))]),
        };
        let of = || place(keys::OF_ONE, keys::OF_ANY, keys::OF_SOME);
        let inside = || place(keys::IN_ONE, keys::IN_ANY, keys::IN_SOME);
        let ready = |key: &str| catalog.text_with(key, &[("in", &inside())]);
        match question {
            AccessQuestion::ReadSecrets => catalog.text_with(keys::DO_SECRETS, &[("of", &of())]),
            AccessQuestion::OpenShell => ready(keys::DO_SHELL),
            AccessQuestion::Delete => ready(keys::DO_DELETE),
            AccessQuestion::ChangeRights => ready(keys::DO_RIGHTS),
            AccessQuestion::Everything => ready(keys::DO_EVERYTHING),
            AccessQuestion::Other(right) => {
                let (what, inside) = match &right.on {
                    AccessTarget::Url(url) => (safe(url), String::new()),
                    AccessTarget::Resource {
                        group,
                        resource,
                        namespaced,
                    } => {
                        let what = match self.kinds.get(ResourceId::of(group, resource)) {
                            Some(kind) => catalog.text_with(
                                keys::SOME_OF_KIND,
                                &[("kind", &safe(&catalog.kind_label(kind)))],
                            ),
                            None => safe(resource),
                        };
                        let inside = if *namespaced { inside() } else { String::new() };
                        (what, inside)
                    }
                };
                let key = match right.verb.as_str() {
                    "get" => keys::VERB_GET,
                    "list" => keys::VERB_LIST,
                    "watch" => keys::VERB_WATCH,
                    "create" => keys::VERB_CREATE,
                    "update" => keys::VERB_UPDATE,
                    "patch" => keys::VERB_PATCH,
                    "delete" => keys::VERB_DELETE,
                    "deletecollection" => keys::VERB_DELETE_ALL,
                    "*" => keys::VERB_ANY,
                    _ => keys::VERB_OTHER,
                };
                tidy(&catalog.text_with(
                    key,
                    &[
                        ("what", &what),
                        ("in", &inside),
                        ("verb", &safe(&right.verb)),
                    ],
                ))
            }
        }
    }

    /// The rows of `list`, each with its rights under it once it is unfolded.
    fn holders(
        &self,
        lines: &mut Vec<Line>,
        prefix: &str,
        list: &HolderList,
        question: &AccessQuestion,
        parent: Option<&str>,
    ) {
        // The other questions are about one resource: the sentence names it.
        let many = matches!(
            question,
            AccessQuestion::OpenShell | AccessQuestion::Delete | AccessQuestion::ChangeRights
        );
        for holder in &list.rows {
            let Some(first) = holder.grants.first() else {
                continue;
            };
            let account = &holder.account;
            let id = format!(
                "rgt-{prefix}-{:?}-{}/{}",
                account.kind, account.namespace, account.name
            );
            let bindings: BTreeSet<&RbacName> = holder
                .grants
                .iter()
                .map(|grant| &grant.source.binding)
                .collect();
            let open = (holder.grants.len() > 1).then(|| self.is_open(&id));
            let mut name = account_parts(self.catalog, account);
            name.extend(only(self.catalog, &holder.names));
            if many && holder.names.is_empty() {
                name.push(part(
                    format!("  {}", self.some_resources(&holder.held)),
                    Tone::Muted,
                ));
            }
            lines.push(Line::Row(Box::new(Row {
                parent: parent.map(str::to_string),
                icon: Some(Icon::Account(account.kind)),
                name,
                verbs: verbs(&holder.held),
                place: place_text(self.catalog, &holder.place),
                role: role_link(&first.source.role),
                binding: binding_link(&first.source.binding),
                others: (bindings.len() > 1).then(|| others(self.catalog, bindings.len() - 1)),
                open,
                enter: Enter::Rights(account.clone()),
                id: id.clone(),
            })));
            if open == Some(true) {
                self.grants(lines, &id, holder);
            }
        }
        self.not_shown(lines, list.total, list.rows.len());
    }

    /// One line for each right of `holder`.
    fn grants(&self, lines: &mut Vec<Line>, parent: &str, holder: &Holder) {
        for (index, grant) in holder.grants.iter().enumerate() {
            let Grant {
                held,
                place,
                names,
                source,
            } = grant;
            let mut name = vec![part(self.some_resources(held), Tone::Plain)];
            name.extend(only(self.catalog, names));
            lines.push(Line::Row(self.inside(
                format!("{parent}#{index}"),
                parent,
                name,
                held,
                place,
                source,
            )));
        }
    }

    /// A row under the row `parent`.
    fn inside(
        &self,
        id: String,
        parent: &str,
        name: Vec<Part>,
        held: &[Held],
        place: &AccessPlace,
        source: &AccessSource,
    ) -> Box<Row> {
        Box::new(Row {
            id,
            parent: Some(parent.to_string()),
            icon: None,
            name,
            verbs: verbs(held),
            place: place_text(self.catalog, place),
            role: role_link(&source.role),
            binding: binding_link(&source.binding),
            others: None,
            open: None,
            enter: Enter::Open(object(
                if source.role.namespace.is_none() {
                    RbacList::ClusterRoles
                } else {
                    RbacList::Roles
                },
                &source.role,
            )),
        })
    }

    /// "Pods, Deployments, Services, ConfigMaps and 41 others".
    fn some_resources(&self, held: &[Held]) -> String {
        let texts = resource_texts(self.catalog, self.kinds, held);
        if texts.len() <= MAX_RESOURCES {
            return texts.join(", ");
        }
        let said = texts[..MAX_RESOURCES].join(", ");
        format!(
            "{said} {}",
            others(self.catalog, texts.len() - MAX_RESOURCES)
        )
    }

    fn not_shown(&self, lines: &mut Vec<Line>, total: usize, shown: usize) {
        if total > shown {
            lines.push(Line::Text(self.catalog.text_count(
                keys::NOT_SHOWN,
                number(total - shown),
                &[],
            )));
        }
    }

    /// A folded line, then what `rows` adds once it is unfolded.
    fn fold(
        &self,
        lines: &mut Vec<Line>,
        name: &str,
        title: String,
        text: String,
        rows: impl FnOnce(&mut Vec<Line>, &str),
    ) {
        let id = format!("rgt-fold-{name}");
        let open = self.is_open(&id);
        lines.push(Line::Fold(Fold {
            id: id.clone(),
            title,
            text,
            open,
        }));
        if open {
            rows(lines, &id);
        }
    }

    // ---- the rights of an account

    fn account(&self, answer: &AccountAnswer, account: &Account, is_you: bool) -> Page {
        let catalog = self.catalog;
        let mut lines = Vec::new();
        // One section for all the sensitive rights.
        let title = |group: RightGroup| match group {
            RightGroup::Sensitive(_) => keys::SECTION_SENSITIVE,
            RightGroup::Delete => keys::SECTION_DELETE,
            RightGroup::Change => keys::SECTION_CHANGE,
            RightGroup::Read => keys::SECTION_READ,
            RightGroup::Other => keys::SECTION_OTHER,
        };
        let by_pod = answer.rows.iter().any(|row| {
            matches!(
                row.group,
                RightGroup::Sensitive(SensitiveRight::OpenShell | SensitiveRight::CreatePods)
            )
        });
        let mut section = None;
        for row in &answer.rows {
            let own = title(row.group);
            if section != Some(own) {
                if section == Some(keys::SECTION_SENSITIVE) && by_pod {
                    lines.push(Line::Note(catalog.text(keys::NOTE_POD)));
                }
                let count = answer
                    .rows
                    .iter()
                    .filter(|row| title(row.group) == own)
                    .count();
                lines.push(Line::Section(catalog.text(own), number(count)));
                section = Some(own);
            }
            self.right_row(&mut lines, right_id("rgt-right", row), row, None);
        }
        if section == Some(keys::SECTION_SENSITIVE) && by_pod {
            lines.push(Line::Note(catalog.text(keys::NOTE_POD)));
        }
        self.not_shown(&mut lines, answer.total, answer.rows.len());
        if !answer.as_everybody.is_empty() {
            let count = number(answer.as_everybody.len());
            self.fold(
                &mut lines,
                "everybody",
                catalog.text(keys::AS_EVERYBODY),
                catalog.text_count(keys::AS_EVERYBODY_TEXT, count, &[]),
                |lines, id| {
                    for row in &answer.as_everybody {
                        self.right_row(lines, right_id("rgt-all", row), row, Some(id));
                    }
                },
            );
        }
        for (name, title, text, sources) in [
            (
                "without-role",
                keys::WITHOUT_ROLE,
                keys::WITHOUT_ROLE_TEXT,
                &answer.without_role,
            ),
            ("unread", keys::UNREAD, keys::UNREAD_TEXT, &answer.unread),
        ] {
            if sources.is_empty() {
                continue;
            }
            self.fold(
                &mut lines,
                name,
                catalog.text_count(title, number(sources.len()), &[]),
                catalog.text(text),
                |lines, id| {
                    for (index, source) in sources.iter().enumerate() {
                        let mut row = self.inside(
                            format!("{id}#{index}"),
                            id,
                            Vec::new(),
                            &[],
                            &place_of(&source.binding),
                            source,
                        );
                        if name == "without-role" {
                            row.role.opens = None;
                        }
                        row.enter = Enter::Open(object(
                            if source.binding.namespace.is_none() {
                                RbacList::ClusterRoleBindings
                            } else {
                                RbacList::RoleBindings
                            },
                            &source.binding,
                        ));
                        lines.push(Line::Row(row));
                    }
                },
            );
        }
        let mut limits = vec![catalog.text(keys::LIMIT_RBAC)];
        match account.kind {
            AccountKind::User if !is_you => limits.push(catalog.text(keys::LIMIT_USER)),
            AccountKind::Group => limits.push(catalog.text(keys::LIMIT_GROUPS)),
            _ => {}
        }
        Page {
            gaps: Vec::new(),
            lede: self.account_lede(answer, account),
            facts: self.facts(answer, account),
            first_column: catalog.text(keys::COL_RIGHT),
            lines,
            limits,
        }
    }

    /// "In payments, api can read 2 Secrets, open a shell in the Pods and create Pods".
    fn account_lede(&self, answer: &AccountAnswer, account: &Account) -> String {
        let catalog = self.catalog;
        let name = safe(&account.name);
        let about = |key: &str| catalog.text_with(key, &[("account", &name)]);
        if answer.unlimited {
            return about(keys::ACCOUNT_UNLIMITED);
        }
        let mut sensitive: Vec<(SensitiveRight, &RightRow)> = answer
            .rows
            .iter()
            .filter_map(|row| match row.group {
                RightGroup::Sensitive(right) => Some((right, row)),
                _ => None,
            })
            .collect();
        // Who can do everything somewhere: the rest is in it, or beside the point.
        if sensitive
            .iter()
            .any(|(right, _)| *right == SensitiveRight::Everything)
        {
            sensitive.retain(|(right, _)| *right == SensitiveRight::Everything);
        }
        let Some((_, first)) = sensitive.first() else {
            return about(if self.incomplete {
                keys::ACCOUNT_CALM_SEEN
            } else if answer.rows.is_empty() {
                keys::ACCOUNT_NOTHING
            } else {
                keys::ACCOUNT_CALM
            });
        };
        let mut rights: Vec<SensitiveRight> = sensitive.iter().map(|(right, _)| *right).collect();
        rights.dedup();
        let mut said: Vec<String> = rights
            .iter()
            .take(MAX_SAID)
            .map(|right| self.right_said(*right, &sensitive))
            .collect();
        let more = rights.len() - said.len();
        if more > 0 {
            // "a, b, c and 4 others".
            let last = said.pop().unwrap_or_default();
            said.push(format!("{last} {}", others(catalog, more)));
        }
        let list = if more > 0 {
            said.join(", ")
        } else {
            joined(&list_of(catalog, &said, Tone::Plain))
        };
        let values = [("account", name.as_str()), ("list", list.as_str())];
        let same = sensitive.iter().all(|(_, row)| row.place == first.place);
        match &first.place {
            AccessPlace::Everywhere if same => {
                catalog.text_with(keys::ACCOUNT_CAN_EVERYWHERE, &values)
            }
            AccessPlace::Namespaces(namespaces) if same && namespaces.len() == 1 => {
                let namespace = safe(&namespaces[0]);
                let [account, list] = values;
                catalog.text_with(
                    keys::ACCOUNT_CAN_IN,
                    &[account, list, ("namespace", &namespace)],
                )
            }
            _ => catalog.text_with(keys::ACCOUNT_CAN_SOMEWHERE, &values),
        }
    }

    /// A sensitive right after "can"; "read 2 Secrets" when it is about two of them.
    fn right_said(&self, right: SensitiveRight, rows: &[(SensitiveRight, &RightRow)]) -> String {
        if right == SensitiveRight::ReadSecrets {
            let own = || rows.iter().filter(|(own, _)| *own == right);
            if own().all(|(_, row)| !row.names.is_empty()) {
                let names: BTreeSet<(String, &String)> = own()
                    .flat_map(|(_, row)| {
                        row.names
                            .iter()
                            .map(|name| (format!("{:?}", row.place), name))
                    })
                    .collect();
                let count = number(names.len());
                return self.catalog.text_count(keys::CAN_SOME_SECRETS, count, &[]);
            }
        }
        self.catalog.text(right_key(right))
    }

    /// How many Pods run as it, and the groups it was looked for in.
    fn facts(&self, answer: &AccountAnswer, account: &Account) -> Vec<Vec<Part>> {
        let catalog = self.catalog;
        let mut facts = Vec::new();
        if account.kind == AccountKind::ServiceAccount {
            facts.push(vec![part(
                if answer.pods == 0 {
                    catalog.text(keys::NO_POD)
                } else {
                    catalog.text_count(keys::PODS, number(answer.pods), &[])
                },
                Tone::Plain,
            )]);
        }
        if !answer.groups.is_empty() {
            let count = number(answer.groups.len());
            let mut parts = Vec::new();
            for segment in
                catalog.text_count_segments(keys::IN_GROUPS, count, &[("groups", "\u{0}")])
            {
                if !segment.mono {
                    parts.push(part(segment.text, Tone::Plain));
                    continue;
                }
                for (index, group) in answer.groups.iter().enumerate() {
                    if index > 0 {
                        parts.push(part(", ", Tone::Plain));
                    }
                    parts.push(part(safe(group), Tone::Strong));
                }
            }
            facts.push(parts);
        }
        facts
    }

    /// What a role gives, then its other bindings and all its resources once unfolded.
    fn right_row(&self, lines: &mut Vec<Line>, id: String, row: &RightRow, parent: Option<&str>) {
        let catalog = self.catalog;
        let Some(first) = row.sources.first() else {
            return;
        };
        let texts = resource_texts(catalog, self.kinds, &row.held);
        let mut name = Vec::new();
        match row.group {
            RightGroup::Sensitive(right) => {
                name.push(part(capital(&catalog.text(right_key(right))), Tone::Strong));
                if let Some(ways) = self.ways(right, &row.held) {
                    name.push(part(format!(" {ways}"), Tone::Muted));
                }
            }
            _ => {
                let said = texts
                    .iter()
                    .take(MAX_RESOURCES)
                    .cloned()
                    .collect::<Vec<_>>();
                name.push(part(said.join(", "), Tone::Strong));
                if texts.len() > said.len() {
                    let more = others(catalog, texts.len() - said.len());
                    name.push(part(format!(" {more}"), Tone::Muted));
                }
            }
        }
        name.extend(only(catalog, &row.names));
        // The groups that give it, when the account has it by them only.
        let groups: Option<BTreeSet<&String>> = row
            .sources
            .iter()
            .map(|source| source.group.as_ref())
            .collect();
        if let Some(group) = groups.as_ref().and_then(|groups| groups.first())
            && parent.is_none()
        {
            let by = catalog.text_with(keys::BY_GROUP, &[("group", &safe(group))]);
            name.push(part(format!(", {by}"), Tone::Muted));
        }
        let all_resources = texts.len() > MAX_RESOURCES;
        let open = (all_resources || row.sources.len() > 1).then(|| self.is_open(&id));
        lines.push(Line::Row(Box::new(Row {
            parent: parent.map(str::to_string),
            icon: Some(Icon::Right(row.group)),
            name,
            verbs: verbs(&row.held),
            place: place_text(catalog, &row.place),
            role: role_link(&first.role),
            binding: binding_link(&first.binding),
            others: (row.sources.len() > 1).then(|| others(catalog, row.sources.len() - 1)),
            open,
            enter: role_link(&first.role)
                .opens
                .map_or(Enter::Toggle, Enter::Open),
            id: id.clone(),
        })));
        if open != Some(true) {
            return;
        }
        if all_resources {
            lines.push(Line::Text(texts.join(", ")));
        }
        if row.sources.len() > 1 {
            for (index, source) in row.sources.iter().enumerate() {
                let by = source.group.as_ref().map(|group| {
                    let by = catalog.text_with(keys::BY_GROUP, &[("group", &safe(group))]);
                    part(by, Tone::Plain)
                });
                lines.push(Line::Row(self.inside(
                    format!("{id}#{index}"),
                    &id,
                    by.into_iter().collect(),
                    &[],
                    &place_of(&source.binding),
                    source,
                )));
            }
        }
    }

    /// The resources a sensitive right goes through, when its name does not say them.
    fn ways(&self, right: SensitiveRight, held: &[Held]) -> Option<String> {
        let texts = |held: &[Held]| {
            let texts = resource_texts(self.catalog, self.kinds, held);
            (!texts.is_empty()).then_some(texts)
        };
        match right {
            SensitiveRight::CreatePods => {
                if held
                    .iter()
                    .any(|held| held.resource == "pods" || held.resource == "*")
                {
                    return None;
                }
                let kinds = texts(held)?;
                let said = if kinds.len() > MAX_RESOURCES {
                    self.some_resources(held)
                } else {
                    joined(&list_of(self.catalog, &kinds, Tone::Plain))
                };
                Some(self.catalog.text_with(keys::WITH, &[("kinds", &said)]))
            }
            SensitiveRight::ChangeRights | SensitiveRight::PassLimits => {
                let named = held.iter().all(|held| held.resource != "*");
                named.then(|| self.some_resources(held))
            }
            _ => None,
        }
    }
}

fn place_of(name: &RbacName) -> AccessPlace {
    match &name.namespace {
        None => AccessPlace::Everywhere,
        Some(namespace) => AccessPlace::Namespaces(vec![namespace.clone()]),
    }
}

/// The DOM key of a right: all that makes it a row of its own (Q4). Its place among the others
/// would name another one once the roles are read again.
fn right_id(prefix: &str, row: &RightRow) -> String {
    let RightRow {
        group,
        held,
        place,
        names,
        sources,
    } = row;
    let role = sources.first().map(|source| &source.role);
    // One more namespace is not another row.
    let everywhere = *place == AccessPlace::Everywhere;
    format!("{prefix}-{group:?}/{everywhere}/{role:?}/{names:?}/{held:?}")
}

fn right_key(right: SensitiveRight) -> &'static str {
    match right {
        SensitiveRight::Everything => keys::CAN_EVERYTHING,
        SensitiveRight::ReadSecrets => keys::CAN_SECRETS,
        SensitiveRight::OpenShell => keys::CAN_SHELL,
        SensitiveRight::CreatePods => keys::CAN_PODS,
        SensitiveRight::ChangeRights => keys::CAN_RIGHTS,
        SensitiveRight::PassLimits => keys::CAN_PASS,
        SensitiveRight::Impersonate => keys::CAN_IMPERSONATE,
        SensitiveRight::CreateTokens => keys::CAN_TOKENS,
        SensitiveRight::NodeProxy => keys::CAN_NODES,
        SensitiveRight::ApproveCertificates => keys::CAN_CERTIFICATES,
        SensitiveRight::AdmissionWebhooks => keys::CAN_WEBHOOKS,
        SensitiveRight::CreateVolumes => keys::CAN_VOLUMES,
        SensitiveRight::ChangeNamespaces => keys::CAN_NAMESPACES,
    }
}

// ---------------------------------------------------------------- the popovers

/// What a row of a popover picks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// The user of the app.
    You,
    /// An account.
    Account(Account),
    /// A group of the user, added or taken away.
    Group(String),
    /// A verb.
    Verb(String),
    /// A resource, as it is written.
    Resource(String),
}

/// A row of a popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Its name.
    pub label: String,
    /// What it is: the kind of an account, the group of a resource.
    pub hint: Option<String>,
    /// It is the one in force.
    pub checked: bool,
    /// What it picks.
    pub pick: Pick,
}

/// The rows of the popover `menu`: what the cluster knows whose name holds the search text,
/// then the text itself as it is written, when it is another one.
pub fn choices(
    catalog: &Catalog,
    menu: &AccessMenu,
    ui: &AccessUi,
    report: Option<&AccessReport>,
    kinds: &KindList,
) -> Vec<Choice> {
    let written = menu.query.trim();
    let query = written.to_lowercase();
    let holds = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
    let mut rows: Vec<Choice> = Vec::new();
    match menu.field {
        Field::Account => {
            let account = |account: &Account| {
                let (hint, label) = account_text(catalog, account);
                Choice {
                    label,
                    hint: Some(hint),
                    checked: ui.account.as_ref() == Some(account),
                    pick: Pick::Account(account.clone()),
                }
            };
            if let Some(you) = report.and_then(|report| report.you.as_ref()) {
                let label = catalog.text(keys::YOU);
                let name = safe(&you.account.name);
                if holds(&label) || holds(&name) {
                    rows.push(Choice {
                        label,
                        hint: Some(name),
                        checked: ui.account.is_none(),
                        pick: Pick::You,
                    });
                }
            }
            let known = report.map_or(&[][..], |report| &report.accounts);
            let found = known.iter().filter(|account| {
                holds(&account.name)
                    || (account.kind == AccountKind::ServiceAccount
                        && holds(&format!("{}/{}", account.namespace, account.name)))
                    || (account.kind == AccountKind::ServiceAccount && holds(&account.namespace))
            });
            rows.extend(found.take(MAX_CHOICES).map(account));
            if !written.is_empty() {
                let program = written
                    .split_once('/')
                    .map(|(namespace, name)| (namespace.trim(), name.trim()))
                    .filter(|(namespace, name)| !namespace.is_empty() && !name.is_empty())
                    .map(|(namespace, name)| Account::service_account(namespace, name));
                let typed = program
                    .into_iter()
                    .chain([Account::user(written), Account::group(written)]);
                rows.extend(
                    typed
                        .filter(|typed| !known.contains(typed))
                        .map(|typed| account(&typed)),
                );
            }
        }
        Field::Groups => {
            let group = |name: &str| Choice {
                label: safe(name),
                hint: None,
                checked: ui.groups.iter().any(|own| own == name),
                pick: Pick::Group(name.to_string()),
            };
            // Those picked first: they stay a choice whatever the bindings name.
            let known: Vec<&str> = report
                .map_or(&[][..], |report| &report.accounts)
                .iter()
                .filter(|account| account.kind == AccountKind::Group && !account.is_everybody())
                .map(|account| account.name.as_str())
                .collect();
            let picked = ui.groups.iter().map(String::as_str);
            let others = known
                .iter()
                .copied()
                .filter(|name| !ui.groups.iter().any(|own| own == name));
            rows.extend(
                picked
                    .chain(others)
                    .filter(|name| holds(name))
                    .take(MAX_CHOICES)
                    .map(group),
            );
            if !written.is_empty()
                && !known.contains(&written)
                && !ui.groups.iter().any(|own| own == written)
            {
                rows.push(group(written));
            }
        }
        Field::Verb => {
            let verb = |name: &str| Choice {
                label: safe(name),
                hint: (name == "*").then(|| catalog.text(keys::ALL_VERBS)),
                checked: ui.verb == name,
                pick: Pick::Verb(name.to_string()),
            };
            rows.extend(VERBS.into_iter().filter(|name| holds(name)).map(verb));
            // A verb is one word, in lower case.
            if !query.is_empty() && !VERBS.contains(&query.as_str()) && !query.contains(' ') {
                rows.push(verb(&query));
            }
        }
        Field::Resource => {
            let current = resolve(&ui.resource, kinds);
            let resource = |text: String, hint: Option<String>| Choice {
                checked: resolve(&text, kinds) == current,
                label: safe(&text),
                hint,
                pick: Pick::Resource(text),
            };
            let mut found: Vec<&ResourceKind> = kinds
                .kinds
                .iter()
                .filter(|kind| {
                    holds(&kind.plural)
                        || holds(&kind.name)
                        || holds(&format!("{}.{}", kind.plural, kind.group))
                })
                .collect();
            // Those that start as the text does first.
            found.sort_by_key(|kind| (!kind.plural.starts_with(&query), &kind.plural, &kind.group));
            rows.extend(found.into_iter().take(MAX_CHOICES).map(|kind| {
                let short = resolve(&kind.plural, kinds).kind == Some(kind.id);
                let text = if short {
                    kind.plural.clone()
                } else {
                    format!("{}.{}", kind.plural, kind.group)
                };
                let hint = (!kind.group.is_empty() && short).then(|| safe(&kind.group));
                resource(text, hint)
            }));
            rows.extend(
                SUBRESOURCES
                    .into_iter()
                    .filter(|name| holds(name))
                    .map(|name| resource(name.to_string(), None)),
            );
            let is_new = |rows: &[Choice]| {
                let named = resolve(written, kinds);
                !rows.iter().any(
                    |row| matches!(&row.pick, Pick::Resource(text) if resolve(text, kinds) == named),
                )
            };
            if !written.is_empty() && !written.contains(' ') && is_new(&rows) {
                rows.push(resource(written.to_string(), None));
            }
        }
    }
    rows
}

/// Opens the popover of `field`, or closes it when it is the one open.
pub fn toggle_menu(ui: &mut UiState, field: Field) -> Vec<Effect> {
    if ui
        .access
        .menu
        .as_ref()
        .is_some_and(|menu| menu.field == field)
    {
        return close_menu(ui);
    }
    open_menu(ui, field)
}

/// Opens the popover of `field` on its first row; its search field takes the focus.
pub fn open_menu(ui: &mut UiState, field: Field) -> Vec<Effect> {
    ui.namespace_menu = None;
    ui.row_menu = None;
    ui.access.menu = Some(AccessMenu {
        field,
        query: String::new(),
        cursor: 0,
    });
    Vec::new()
}

/// Closes the popover: the focus goes back to its region.
pub fn close_menu(ui: &mut UiState) -> Vec<Effect> {
    ui.access.menu = None;
    Vec::new()
}

/// The search text of the popover changed: its first row is the current one.
pub fn set_menu_query(ui: &mut UiState, query: String) {
    if let Some(menu) = ui.access.menu.as_mut() {
        menu.query = query;
        menu.cursor = 0;
    }
}

/// Picks a row of a popover, which closes; the one of the groups stays open.
pub fn pick(ui: &mut UiState, pick: Pick) -> Vec<Effect> {
    let page = &mut ui.access;
    match pick {
        Pick::You => {
            page.account = None;
            page.groups.clear();
        }
        Pick::Account(account) => {
            if page.account.as_ref() != Some(&account) {
                page.groups.clear();
            }
            page.account = Some(account);
        }
        Pick::Group(group) => {
            match page.groups.iter().position(|own| *own == group) {
                Some(at) => {
                    page.groups.remove(at);
                }
                None => page.groups.push(group),
            }
            let menu = page.menu.take();
            page.new_rows();
            page.menu = menu;
            return Vec::new();
        }
        Pick::Verb(verb) => page.verb = verb,
        Pick::Resource(resource) => page.resource = resource,
    }
    page.new_rows();
    Vec::new()
}

/// A key while a popover is open (it keeps every key; the others type in its search
/// field): ↑ ↓ move the keyboard row, Enter picks it, Escape closes, Tab stays in it.
pub fn menu_key(ui: &mut UiState, input: &KeyInput, choices: &[Choice]) -> KeyOutcome {
    let Some(menu) = ui.access.menu.as_mut() else {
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

/// A row the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// Its DOM key.
    pub id: String,
    /// The row it is inside of.
    pub parent: Option<String>,
    /// Whether it is unfolded; `None`: it has nothing to unfold.
    pub open: Option<bool>,
    /// What Enter does.
    pub enter: Enter,
}

/// The rows of `page`, for the keyboard.
pub fn stops(page: &Page) -> Vec<Stop> {
    page.lines
        .iter()
        .filter_map(|line| match line {
            Line::Row(row) => Some(Stop {
                id: row.id.clone(),
                parent: row.parent.clone(),
                open: row.open,
                enter: row.enter.clone(),
            }),
            Line::Fold(fold) => Some(Stop {
                id: fold.id.clone(),
                parent: None,
                open: Some(fold.open),
                enter: Enter::Toggle,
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
pub fn current_id(page: &Page, ui: &AccessUi) -> Option<String> {
    let stops = stops(page);
    let at = current(&stops, ui.selected.as_ref());
    stops.get(at).map(|stop| stop.id.clone())
}

/// Shows a tab.
pub fn set_tab(ui: &mut UiState, tab: AccessTab) {
    if ui.access.tab != tab {
        ui.access.tab = tab;
        ui.access.new_rows();
        // "Copied" was about the other tab.
        ui.live.copied = None;
    }
}

/// Asks for a right.
pub fn ask(ui: &mut UiState, asked: Asked) {
    if ui.access.asked != asked {
        ui.access.asked = asked;
        ui.access.new_rows();
    }
}

/// Unfolds the row or the line `id`, or folds it. It becomes the current one.
pub fn toggle(ui: &mut UiState, id: &str) {
    ui.access.selected = Some(id.to_string());
    if !ui.access.unfolded.remove(id) {
        ui.access.unfolded.insert(id.to_string());
    }
}

/// Reads the roles and the bindings again.
pub fn refresh() -> Vec<Effect> {
    vec![Effect::Send {
        table: TableId::Pods,
        command: Command::RefreshAccess,
    }]
}

/// Shows the rights of `account`, from any screen. ⌘[ comes back.
pub fn open_rights(ui: &mut UiState, account: Account) -> Vec<Effect> {
    let from_page = ui.screen == Screen::Access && ui.detail.is_none();
    let before = ui.place();
    let effects = if from_page {
        Vec::new()
    } else {
        crate::keys::go_to(ui, Screen::Access)
    };
    ui.access.tab = AccessTab::Account;
    ui.access.account = Some(account);
    ui.access.groups.clear();
    ui.access.new_rows();
    if from_page {
        ui.note_navigation(before);
    }
    effects
}

/// A click on "Its rights" of a detail: [`open_rights`], unless it is the second click of
/// the double click that opened the detail.
pub fn rights_click(ui: &mut UiState, account: Account) -> Vec<Effect> {
    if ui.detail_click_guarded() {
        return Vec::new();
    }
    crate::keys::chain_click(ui, |ui| open_rights(ui, account))
}

/// A click on the role or the binding of the row `id`: that row is the current one, there
/// again once the detail is closed.
pub fn link_click(ui: &mut UiState, id: &str, key: ObjectKey, kinds: &KindList) -> Vec<Effect> {
    ui.access.selected = Some(id.to_string());
    open(ui, key, kinds)
}

/// Opens a role or a binding over its own list ([`crate::drawer::open_object`]).
fn open(ui: &mut UiState, key: ObjectKey, kinds: &KindList) -> Vec<Effect> {
    let list = crate::palette::list_screen(&key, kinds);
    crate::drawer::open_object(ui, list, key, DetailTab::Overview)
}

/// Does what Enter does on the row `id`.
fn enter(ui: &mut UiState, id: &str, enter: Enter, kinds: &KindList) -> Vec<Effect> {
    ui.access.selected = Some(id.to_string());
    match enter {
        Enter::Rights(account) => open_rights(ui, account),
        Enter::Open(key) => open(ui, key, kinds),
        Enter::Toggle => {
            toggle(ui, id);
            Vec::new()
        }
    }
}

/// A click on a row, beside its links: the rights of its account, else it unfolds.
pub fn click(ui: &mut UiState, row: &Row) -> Vec<Effect> {
    ui.access.selected = Some(row.id.clone());
    match &row.enter {
        Enter::Rights(account) => open_rights(ui, account.clone()),
        _ => {
            if row.open.is_some() {
                toggle(ui, &row.id);
            }
            Vec::new()
        }
    }
}

/// The tab of a digit key, by the character it produces or by its place (AZERTY).
pub fn tab_key(input: &KeyInput) -> Option<AccessTab> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    let index = usize::from(produced.or(input.digit)?).checked_sub(1)?;
    AccessTab::ALL.get(index).copied()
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
        let field = match ui.access.tab {
            AccessTab::Who => {
                ask(ui, Asked::Other);
                Field::Resource
            }
            AccessTab::Account => Field::Account,
        };
        return KeyOutcome::handled(open_menu(ui, field));
    }
    if input.is_char("n") {
        if ui.access.tab != AccessTab::Who {
            return KeyOutcome::handled(Vec::new());
        }
        let next = ui.access.asked.next();
        ask(ui, next);
        return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
    }
    if input.is_char("r") {
        return KeyOutcome::handled(refresh());
    }
    let stops = std::mem::take(&mut ui.access.stops);
    let at = current(&stops, ui.access.selected.as_ref());
    let stop = stops.get(at);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        return match stop {
            Some(stop) => KeyOutcome::handled(enter(ui, &stop.id, stop.enter.clone(), cx.kinds)),
            None => KeyOutcome::ignored(),
        };
    }
    if input.is(&KeyName::ArrowRight) || input.is(&KeyName::ArrowLeft) {
        let unfold = input.is(&KeyName::ArrowRight);
        return KeyOutcome::handled(match stop {
            Some(Stop {
                id,
                open: Some(open),
                ..
            }) if *open != unfold => {
                toggle(ui, id);
                Vec::new()
            }
            // ← inside of a row folds that one.
            Some(Stop {
                parent: Some(parent),
                ..
            }) if !unfold => {
                toggle(ui, parent);
                vec![Effect::RevealIssue(parent.clone())]
            }
            _ => Vec::new(),
        });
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
    ui.access.selected = Some(stop.id.clone());
    KeyOutcome::handled(vec![Effect::RevealIssue(stop.id.clone())])
}

#[cfg(test)]
mod tests;
