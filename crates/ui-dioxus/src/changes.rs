//! The page "What changed" (J1 to J7 of `docs/behaviour.md`), without drawing: its tabs,
//! its period, its current row, its keys, its subscription, the failure it is opened
//! around, and the words of a row. It is drawn by [`crate::ui::changes`].
//!
//! The host groups and dates what happened ([`kd_api::changes`]); the page only asks for
//! a period and the namespaces picked for every list ([`query`]), and picks the tab.
//!
//! # Keys, while the list has the focus
//!
//! `1` to `5` the tabs, `p` the next period, `j` `k` and the arrows the rows (the gaps are
//! not stops), Enter or `d` opens the object of the row, Escape leaves the page around a
//! failure for the whole one.

use kd_api::changes::{
    Change, ChangeFocus, ChangeGap, ChangeGroup, ChangeId, ChangeLine, ChangeList, ChangeQuery,
    ChangeRange, ChangeWhat, GapReason,
};
use kd_api::detail::{DetailStatus, DetailSummary, DetailTab, DetailView};
use kd_api::issues::{Issue, IssueList, IssueSource};
use kd_api::resources::argo::applications;
use kd_api::resources::cert_manager::certificates;
use kd_api::resources::{KindList, ResourceId};
use kd_api::rows::{EsoSyncState, Severity};
use kd_api::{Command, Kind, ObjectKey, UnixMillis};
use kd_catalog::Catalog;
use kd_catalog::changes::keys;

use crate::issues::{Unread, duration, kind_word};
use crate::keys::{Effect, KeyContext, KeyInput, KeyName, KeyOutcome};
use crate::state::{Region, Screen, UiState};
use crate::text::display_safe;

/// The tabs, in order: all, then each group (keys `1` to `5`).
pub const TABS: [Option<ChangeGroup>; 5] = [
    None,
    Some(ChangeGroup::Versions),
    Some(ChangeGroup::ArgoCd),
    Some(ChangeGroup::Pods),
    Some(ChangeGroup::Configuration),
];

/// How many rows a page key moves by.
const PAGE: usize = 10;

/// What the UI owns about the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangesUi {
    /// The tab shown; `None` is "All".
    pub tab: Option<ChangeGroup>,
    /// The period.
    pub range: ChangeRange,
    /// The failure the page is opened around, in place of the period and the namespaces.
    pub focus: Option<ChangeFocus>,
    /// The current row; `None` until it is moved: the one of the failure, else the first.
    pub selected: Option<ChangeId>,
    /// The rows on screen, there while a key is handled only ([`stops`]).
    pub stops: Vec<Stop>,
}

impl ChangesUi {
    /// What stays from one context to the next: the tab and the period.
    pub fn for_new_context(&self) -> ChangesUi {
        ChangesUi {
            tab: self.tab,
            range: self.range,
            ..ChangesUi::default()
        }
    }
}

/// A row the keyboard moves through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// The row.
    pub id: ChangeId,
    /// What Enter opens; `None` for what is gone.
    pub opens: Option<ObjectKey>,
    /// It is the current one.
    pub current: bool,
}

// ---------------------------------------------------------------- what is asked and shown

/// What the page asks the host for: while it is the screen shown (a detail over it too).
pub fn query(ui: &UiState) -> Option<ChangeQuery> {
    (ui.screen == Screen::Changes).then(|| ChangeQuery {
        range: ui.changes.range,
        namespaces: ui.namespace.iter().map(str::to_string).collect(),
        focus: ui.changes.focus.clone(),
    })
}

/// The command to send when the page asks for `wanted` and `sent` is the last question
/// (with its context generation), and the question then in force. `None`: nothing to send.
/// Leaving the page stops the subscription.
pub fn subscription(
    sent: Option<&(u64, ChangeQuery)>,
    context_gen: u64,
    wanted: Option<ChangeQuery>,
) -> Option<(Command, Option<(u64, ChangeQuery)>)> {
    match wanted {
        Some(query) => {
            let next = (context_gen, query);
            (sent != Some(&next)).then(|| {
                let query = next.1.clone();
                (Command::SubscribeChanges { query }, Some(next))
            })
        }
        None => sent.map(|_| (Command::UnsubscribeChanges, None)),
    }
}

/// The list the page may show: not the one of the whole page around a failure, nor the
/// other way round. Another period or other namespaces show the last list until the new one
/// is there.
pub fn shown<'a>(list: Option<&'a ChangeList>, ui: &ChangesUi) -> Option<&'a ChangeList> {
    let about = |focus: Option<&ChangeFocus>| focus.map(|focus| focus.object.clone());
    list.filter(|list| about(list.query.focus.as_ref()) == about(ui.focus.as_ref()))
}

/// The changes of `tab`, the last first.
pub fn tab_changes(list: &ChangeList, tab: Option<ChangeGroup>) -> impl Iterator<Item = &Change> {
    list.changes()
        .filter(move |change| tab.is_none_or(|tab| change.group() == tab))
}

/// The current row: the one the user went to, else the failure the page is around, else
/// the first one.
pub fn current(list: &ChangeList, ui: &ChangesUi) -> Option<ChangeId> {
    let in_tab = |id: ChangeId| tab_changes(list, ui.tab).any(|change| change.id == id);
    ui.selected
        .filter(|id| in_tab(*id))
        .or_else(|| list.current.filter(|id| in_tab(*id)))
        .or_else(|| tab_changes(list, ui.tab).next().map(|change| change.id))
}

/// The rows of the tab, for the keyboard.
pub fn stops(list: Option<&ChangeList>, ui: &ChangesUi) -> Vec<Stop> {
    let Some(list) = shown(list, ui) else {
        return Vec::new();
    };
    let current = current(list, ui);
    tab_changes(list, ui.tab)
        .map(|change| Stop {
            id: change.id,
            opens: change.opens().then(|| change.object.clone()),
            current: current == Some(change.id),
        })
        .collect()
}

/// The DOM key of a row.
pub fn row_key(id: ChangeId) -> String {
    let end = if id.end { "-end" } else { "" };
    format!("chg-{}{end}", id.record)
}

/// What one draws from top to bottom: the title of a day, a change, a gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item<'a> {
    /// The title of a day and its number of changes.
    Day(String, u64),
    /// Something happened.
    Change(&'a Change),
    /// Nobody watched.
    Gap(&'a ChangeGap),
}

/// The items of `tab`. The gaps are in every tab; one is in the day of its end.
pub fn items<'a>(
    catalog: &Catalog,
    list: &'a ChangeList,
    tab: Option<ChangeGroup>,
) -> Vec<Item<'a>> {
    let mut items: Vec<Item<'a>> = Vec::with_capacity(list.lines.len() + 8);
    let mut title_at = None;
    for line in &list.lines {
        let (at, item) = match line {
            ChangeLine::Change(change) => {
                if tab.is_some_and(|tab| change.group() != tab) {
                    continue;
                }
                (change.at, Item::Change(change))
            }
            ChangeLine::Gap(gap) => (gap.to.unwrap_or(list.at), Item::Gap(gap)),
        };
        let day = kd_catalog::changes::day(catalog, at, list.at);
        let same = title_at
            .and_then(|index: usize| items.get(index))
            .is_some_and(|item| matches!(item, Item::Day(title, _) if *title == day));
        if !same {
            title_at = Some(items.len());
            items.push(Item::Day(day, 0));
        }
        if matches!(item, Item::Change(_))
            && let Some(Item::Day(_, count)) = title_at.and_then(|index| items.get_mut(index))
        {
            *count += 1;
        }
        items.push(item);
    }
    items
}

/// The sources of the page that were refused or could not be read, as the Issues screen says
/// them.
pub fn unread(issues: Option<&IssueList>) -> Vec<Unread> {
    let mut unread = crate::issues::unread(issues, None);
    unread.retain(|unread| {
        matches!(
            unread.source,
            Some(
                IssueSource::Pods
                    | IssueSource::ExternalSecrets
                    | IssueSource::SecretStores
                    | IssueSource::Deployments
                    | IssueSource::Applications
            )
        )
    });
    unread
}

// ---------------------------------------------------------------- around a failure

/// The failure of `issue`: its cause, since when.
pub fn failure_of_issue(issue: &Issue, now: UnixMillis) -> ChangeFocus {
    ChangeFocus {
        object: issue.cause.key.clone(),
        at: issue.since.unwrap_or(now),
    }
}

/// The failure of the object of a detail: the one of the open problem it is the cause of,
/// else its own when it `fails`. The Pods of a workload fail together: the failure of a Pod
/// is the one of its workload. `None`: it does not fail.
pub fn failure_of_detail(
    detail: &DetailView,
    fails: bool,
    issues: Option<&IssueList>,
) -> Option<ChangeFocus> {
    let object = workload(detail);
    let issue = issues.and_then(|issues| {
        issues
            .open
            .iter()
            .chain(&issues.watching)
            .find(|issue| issue.cause.key == object)
    });
    let status_fails = match &detail.header.status {
        DetailStatus::Pod { severity, .. } => *severity == Severity::Failing,
        DetailStatus::ExternalSecret { state } => *state == EsoSyncState::Failing,
        _ => false,
    };
    // An open problem can be older than the detail (an Application, a Certificate, read every few
    // minutes), or be about the other Pods of the workload.
    let is_well = match &detail.summary {
        DetailSummary::Pod(_) => true,
        DetailSummary::Resource(summary) => {
            summary.severity == Severity::Healthy
                && [certificates(), applications()]
                    .map(Kind::Resource)
                    .contains(&detail.key.kind)
        }
        _ => false,
    };
    // The host finds the start of a failure that lasts from any time inside it.
    match issue {
        Some(issue) if !is_well || status_fails || fails => {
            Some(failure_of_issue(issue, detail.computed_at))
        }
        _ => (fails || status_fails).then_some(ChangeFocus {
            object,
            at: detail.computed_at,
        }),
    }
}

/// The object whose failures the host records for the object of `detail`: the workload of a
/// Pod, any other object itself.
fn workload(detail: &DetailView) -> ObjectKey {
    let key = &detail.key;
    let Some(owner) = detail
        .metadata
        .owner
        .as_ref()
        .filter(|_| key.kind == Kind::Pod)
    else {
        return key.clone();
    };
    let hash = detail
        .metadata
        .labels
        .iter()
        .find(|(label, _)| label == "pod-template-hash")
        .map(|(_, hash)| hash.as_str());
    let deployment = hash
        .filter(|hash| !hash.is_empty())
        .and_then(|hash| owner.name.strip_suffix(hash)?.strip_suffix('-'));
    let (id, name) = match (owner.kind.as_str(), deployment) {
        ("ReplicaSet", Some(name)) => (ResourceId::of("apps", "deployments"), name),
        ("ReplicaSet", None) => (ResourceId::of("apps", "replicasets"), owner.name.as_str()),
        ("StatefulSet", _) => (ResourceId::of("apps", "statefulsets"), owner.name.as_str()),
        ("DaemonSet", _) => (ResourceId::of("apps", "daemonsets"), owner.name.as_str()),
        ("Job", _) => (ResourceId::of("batch", "jobs"), owner.name.as_str()),
        _ => return key.clone(),
    };
    ObjectKey {
        kind: Kind::Resource(id),
        namespace: key.namespace.clone(),
        name: name.to_string(),
    }
}

/// A click on "What changed just before": [`open_around`], unless it is the second click of
/// the double click that opened the detail or the pane it stands in.
pub fn before_click(ui: &mut UiState, focus: ChangeFocus) -> Vec<Effect> {
    if ui.detail_click_guarded() {
        return Vec::new();
    }
    crate::keys::chain_click(ui, |ui| open_around(ui, focus))
}

/// "What changed just before": the page, around `focus`. ⌘[ comes back.
pub fn open_around(ui: &mut UiState, focus: ChangeFocus) -> Vec<Effect> {
    let effects = crate::keys::go_to(ui, Screen::Changes);
    ui.changes.tab = None;
    ui.changes.selected = None;
    ui.changes.focus = Some(focus);
    effects
}

/// The whole page again, from the page around a failure.
pub fn leave_failure(ui: &mut UiState) {
    ui.changes.focus = None;
    ui.changes.selected = None;
}

/// [`leave_failure`] from its × or from "Voir tout ce qui a changé", which go away with it.
pub fn show_all(ui: &mut UiState) -> Vec<Effect> {
    leave_failure(ui);
    crate::keys::focus_region(ui, Region::Table)
}

// ---------------------------------------------------------------- the clicks and the keys

/// Shows a tab.
pub fn set_tab(ui: &mut UiState, tab: Option<ChangeGroup>) {
    if ui.changes.tab != tab {
        ui.changes.tab = tab;
        ui.changes.selected = None;
    }
}

/// Shows a period.
pub fn set_range(ui: &mut UiState, range: ChangeRange) {
    ui.changes.range = range;
}

/// Opens the object of the row `id`, over its own list when it has one
/// ([`crate::drawer::open_object`]); what is gone only becomes the current row.
pub fn open(
    ui: &mut UiState,
    id: ChangeId,
    object: Option<ObjectKey>,
    kinds: &KindList,
) -> Vec<Effect> {
    ui.changes.selected = Some(id);
    let Some(key) = object else {
        return Vec::new();
    };
    let list = crate::palette::list_screen(&key, kinds);
    crate::drawer::open_object(ui, list, key, DetailTab::Overview)
}

/// The tab of a digit key, by the character it produces or by its place (AZERTY).
pub fn tab_key(input: &KeyInput) -> Option<Option<ChangeGroup>> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => text.parse::<u8>().ok(),
        _ => None,
    };
    let index = usize::from(produced.or(input.digit)?).checked_sub(1)?;
    TABS.get(index).copied()
}

/// Keys while the list has the focus (see the module documentation).
pub fn list_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    if input.is(&KeyName::Escape) {
        if ui.detail.is_some() {
            return KeyOutcome::handled(crate::keys::close_detail(ui));
        }
        if ui.changes.focus.is_some() {
            leave_failure(ui);
            return KeyOutcome::handled(Vec::new());
        }
        return KeyOutcome::ignored();
    }
    // Around a failure there is no tab and no period.
    let whole = ui.changes.focus.is_none();
    if let Some(tab) = tab_key(input) {
        if whole {
            set_tab(ui, tab);
            return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
        }
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("p") {
        if whole {
            let next = ui.changes.range.next();
            set_range(ui, next);
            return KeyOutcome::handled(crate::keys::focus_after_pick(ui));
        }
        return KeyOutcome::handled(Vec::new());
    }
    let stops = std::mem::take(&mut ui.changes.stops);
    let at = stops.iter().position(|stop| stop.current);
    if input.is(&KeyName::Enter) || input.is_char("d") {
        return match at.and_then(|at| stops.get(at)) {
            Some(stop) => KeyOutcome::handled(open(ui, stop.id, stop.opens.clone(), cx.kinds)),
            None => KeyOutcome::ignored(),
        };
    }
    let last = stops.len().saturating_sub(1);
    let at = at.unwrap_or(0);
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
    ui.changes.selected = Some(stop.id);
    KeyOutcome::handled(vec![Effect::RevealIssue(row_key(stop.id))])
}

// ---------------------------------------------------------------- words

/// How a part of a text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// As the row.
    Plain,
    /// The name of the object.
    Name,
    /// What broke.
    Bad,
    /// An image or a revision.
    Mono,
    /// What was there before.
    Was,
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

/// "**api** : 3 Pods en échec".
pub fn what(catalog: &Catalog, change: &Change) -> Vec<Part> {
    let name = display_safe(&change.object.name).into_owned();
    let values = [("name", name.as_str())];
    let application = change.kind == "Application";
    let mut strong = name.clone();
    let segments = match &change.what {
        ChangeWhat::Version {
            number: Some(number),
            ..
        } => catalog.text_segments(
            keys::VERSION,
            &[("name", &name), ("number", &number.to_string())],
        ),
        ChangeWhat::Version { number: None, .. } => {
            catalog.text_segments(keys::NEW_VERSION, &values)
        }
        ChangeWhat::Synced { .. } => catalog.text_segments(keys::SYNCED, &values),
        ChangeWhat::SyncFailed { .. } => catalog.text_segments(keys::SYNC_FAILED, &values),
        ChangeWhat::Failing { .. } if change.object.kind == Kind::Pod => {
            catalog.text_segments(keys::POD_FAILING, &values)
        }
        ChangeWhat::Failing { pods, .. } => {
            catalog.text_count_segments(keys::FAILING, u64::from(*pods), &values)
        }
        ChangeWhat::Recovered { .. } => catalog.text_segments(keys::RECOVERED, &values),
        ChangeWhat::NotReady { .. } => catalog.text_segments(keys::NOT_READY, &values),
        ChangeWhat::Ready { .. } => catalog.text_segments(keys::READY, &values),
        ChangeWhat::Written { .. } => catalog.text_segments(keys::WRITTEN, &values),
        ChangeWhat::Deleted { count, .. } if *count > 1 => {
            let key = if application {
                keys::APP_DELETED_MANY
            } else {
                keys::DELETED_MANY
            };
            let kind = kind_word(&display_safe(&change.kind), *count);
            strong = format!("{} {kind}", catalog.count(u64::from(*count)));
            catalog.text_segments(key, &[("objects", &strong)])
        }
        ChangeWhat::Deleted { .. } => {
            let key = if application {
                keys::APP_DELETED
            } else {
                keys::DELETED
            };
            catalog.text_segments(key, &values)
        }
    };
    let rest = if change.is_failure() {
        Tone::Bad
    } else {
        Tone::Plain
    };
    segments
        .into_iter()
        .map(|segment| {
            let tone = if segment.mono && segment.text == strong {
                Tone::Name
            } else {
                rest
            };
            part(segment.text, tone)
        })
        .collect()
}

/// The one detail of a row: the image, the revision, the reason, how long it lasted, the
/// names of what was deleted.
pub fn more(catalog: &Catalog, change: &Change) -> Vec<Part> {
    let mut pieces: Vec<Vec<Part>> = Vec::new();
    let plain = |text: String| vec![part(text, Tone::Plain)];
    if !change.exact {
        let time = catalog.time(change.at);
        pieces.push(plain(
            catalog.text_with(keys::BEFORE_TIME, &[("time", &time)]),
        ));
    }
    let lasting =
        |key: &str, millis: i64| plain(catalog.text_with(key, &[("duration", &duration(millis))]));
    match &change.what {
        ChangeWhat::Version { image, before, .. } => {
            pieces.push(images(catalog, image.as_deref(), before.as_deref()));
        }
        ChangeWhat::Synced {
            revision,
            automated,
        }
        | ChangeWhat::SyncFailed {
            revision,
            automated,
        } => {
            if let Some(revision) = revision {
                let revision = short_revision(&display_safe(revision));
                let segments = catalog.text_segments(keys::REVISION, &[("revision", &revision)]);
                pieces.push(mono_parts(segments));
            }
            if let Some(automated) = automated {
                pieces.push(plain(catalog.text(if *automated {
                    keys::AUTOMATIC
                } else {
                    keys::BY_HAND
                })));
            }
        }
        ChangeWhat::Failing {
            reasons, lasted, ..
        } => {
            pieces.extend(
                reasons
                    .iter()
                    .map(|reason| plain(display_safe(reason).into_owned())),
            );
            pieces.extend(lasted.map(|lasted| lasting(keys::LASTED, lasted)));
        }
        ChangeWhat::NotReady { reason, lasted } => {
            pieces.extend(
                reason
                    .iter()
                    .map(|reason| plain(display_safe(reason).into_owned())),
            );
            pieces.extend(lasted.map(|lasted| lasting(keys::LASTED, lasted)));
        }
        ChangeWhat::Recovered { after } | ChangeWhat::Ready { after } => {
            pieces.push(lasting(keys::AFTER, *after));
        }
        ChangeWhat::Written { times } => {
            if *times > 1 {
                pieces.push(plain(catalog.text_count(
                    keys::TIMES,
                    u64::from(*times),
                    &[],
                )));
            }
        }
        ChangeWhat::Deleted { count, names } => {
            if *count > 1 {
                let left = u64::from(*count).saturating_sub(names.len() as u64);
                pieces.extend(
                    names
                        .iter()
                        .map(|name| plain(display_safe(name).into_owned())),
                );
                if left > 0 {
                    pieces.push(plain(catalog.text_count(
                        kd_catalog::issues::keys::MORE,
                        left,
                        &[],
                    )));
                }
            }
        }
    }
    let mut parts = Vec::new();
    for piece in pieces {
        if !parts.is_empty() {
            parts.push(part(", ", Tone::Plain));
        }
        parts.extend(piece);
    }
    parts
}

/// The detail of a row whole, for its tooltip: the images with their registry.
pub fn more_title(catalog: &Catalog, change: &Change) -> String {
    match &change.what {
        ChangeWhat::Version {
            image: Some(image),
            before,
            ..
        } => {
            let image = display_safe(image);
            match before {
                Some(before) => catalog.text_with(
                    keys::IMAGE_BEFORE,
                    &[("image", &image), ("before", &display_safe(before))],
                ),
                None => catalog.text_with(keys::IMAGE, &[("image", &image)]),
            }
        }
        _ => joined(&more(catalog, change)),
    }
}

/// Every value in mono.
fn mono_parts(segments: Vec<kd_catalog::TextSegment>) -> Vec<Part> {
    segments
        .into_iter()
        .map(|segment| {
            let tone = if segment.mono {
                Tone::Mono
            } else {
                Tone::Plain
            };
            part(segment.text, tone)
        })
        .collect()
}

/// "image `2.4.0`, avant 2.3.9".
fn images(catalog: &Catalog, image: Option<&str>, before: Option<&str>) -> Vec<Part> {
    let Some(image) = image else {
        return vec![part(catalog.text(keys::SAME_IMAGES), Tone::Plain)];
    };
    let (image, before) = short_images(image, before);
    let Some(before) = before else {
        return mono_parts(catalog.text_segments(keys::IMAGE, &[("image", &image)]));
    };
    let segments = catalog.text_segments(
        keys::IMAGE_BEFORE,
        &[("image", &image), ("before", &before)],
    );
    let mut parts = Vec::new();
    // After the new image, all is about the one before.
    let mut seen = false;
    for segment in segments {
        let tone = match (seen, segment.mono) {
            (true, _) => Tone::Was,
            (false, true) => Tone::Mono,
            (false, false) => Tone::Plain,
        };
        seen |= segment.mono;
        parts.push(part(segment.text, tone));
    }
    parts
}

/// What tells two images apart: their tags when they are of the same repository, else the
/// last part of their names with the tag.
fn short_images(image: &str, before: Option<&str>) -> (String, Option<String>) {
    let new = split_image(image);
    let old = before.map(split_image);
    if let (Some(tag), Some((repository, Some(old_tag)))) = (new.1, old)
        && repository == new.0
        && tag != old_tag
    {
        return (short_tag(tag), Some(short_tag(old_tag)));
    }
    let named = |(repository, tag): (&str, Option<&str>)| {
        let name = repository.rsplit('/').next().unwrap_or(repository);
        let text = match tag {
            Some(tag) => format!("{name}:{}", short_tag(tag)),
            None => name.to_string(),
        };
        display_safe(&text).into_owned()
    };
    (named(new), old.map(named))
}

/// The repository of an image, and its digest or its tag.
fn split_image(image: &str) -> (&str, Option<&str>) {
    let (name, digest) = match image.split_once('@') {
        Some((name, digest)) => (name, Some(digest)),
        None => (image, None),
    };
    // A colon before the last slash is the port of the registry.
    let start = name.rfind('/').map_or(0, |slash| slash + 1);
    let (repository, tag) = match name[start..].rfind(':') {
        Some(colon) => (&name[..start + colon], Some(&name[start + colon + 1..])),
        None => (name, None),
    };
    (repository, digest.or(tag))
}

/// A tag as it is, a digest by its first 12 characters.
fn short_tag(tag: &str) -> String {
    let short = match tag.split_once(':') {
        Some((_, digest)) => digest.chars().take(12).collect(),
        None => tag.to_string(),
    };
    display_safe(&short).into_owned()
}

/// A commit by its first 12 characters, as everywhere; the version of a chart as it is.
fn short_revision(revision: &str) -> String {
    let commit = revision.len() >= 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
    if commit {
        revision.chars().take(12).collect()
    } else {
        revision.to_string()
    }
}

/// "**12:10 à 13:38** : rien n'a été vu, l'app était fermée ou sur un autre cluster".
pub fn gap_text(catalog: &Catalog, gap: &ChangeGap, now: UnixMillis) -> Vec<Part> {
    // The date of a time that is not in the day of the gap (the one of its end).
    let from = catalog.date_time(gap.from, gap.to.unwrap_or(now));
    let span = match gap.to {
        Some(to) => catalog.text_with(keys::SPAN, &[("from", &from), ("to", &catalog.time(to))]),
        None => catalog.text_with(keys::SPAN_OPEN, &[("from", &from)]),
    };
    let key = match gap.reason {
        GapReason::Closed => keys::GAP_CLOSED,
        GapReason::Offline => keys::GAP_OFFLINE,
    };
    catalog
        .text_segments(key, &[("span", &span)])
        .into_iter()
        .map(|segment| {
            let tone = if segment.mono {
                Tone::Name
            } else {
                Tone::Plain
            };
            part(segment.text, tone)
        })
        .collect()
}

/// "api en échec à 14:04": the token of the page around a failure. The host corrects the
/// time once it found the failure.
pub fn around(catalog: &Catalog, focus: &ChangeFocus, now: UnixMillis) -> String {
    catalog.text_with(
        keys::AROUND_FAILURE,
        &[
            ("name", &display_safe(&focus.object.name)),
            ("time", &catalog.date_time(focus.at, now)),
        ],
    )
}

/// What an empty list says; `None` when it is not empty. "Nothing changed" is only said of a
/// time that was watched to its end.
pub fn nothing(catalog: &Catalog, list: &ChangeList, tab: Option<ChangeGroup>) -> Option<String> {
    let watched = list.is_fully_watched();
    if list.query.focus.is_some() {
        // The failure itself is not what the page is asked for.
        let other = list.changes().any(|change| Some(change.id) != list.current);
        let key = if watched {
            keys::NOTHING_AROUND
        } else {
            keys::NOTHING_AROUND_SEEN
        };
        let values = [
            ("from", catalog.date_time(list.from, list.at)),
            ("to", catalog.date_time(list.to, list.at)),
        ];
        let values = values.each_ref().map(|(name, text)| (*name, text.as_str()));
        return (!other).then(|| catalog.text_with(key, &values));
    }
    if tab_changes(list, tab).next().is_some() {
        return None;
    }
    Some(catalog.text(match list.query.range {
        _ if !watched => keys::NOTHING_SEEN,
        _ if list.changes().next().is_some() => keys::NOTHING_TAB,
        ChangeRange::Hour => keys::NOTHING_HOUR,
        ChangeRange::Day => keys::NOTHING_DAY,
        ChangeRange::Week => keys::NOTHING_WEEK,
    }))
}

/// The lines after the last row: what the page covers around a failure, what was left out,
/// since when the cluster is followed, what an older app did not record.
pub fn ending(catalog: &Catalog, list: &ChangeList) -> Vec<String> {
    let now = list.at;
    let mut lines = Vec::new();
    if let Some(focus) = &list.query.focus {
        let from = catalog.date_time(list.from, now);
        let to = catalog.date_time(list.to, now);
        lines.push(match &focus.object.namespace {
            Some(namespace) => catalog.text_with(
                keys::WINDOW_IN,
                &[
                    ("from", &from),
                    ("to", &to),
                    ("namespace", &display_safe(namespace)),
                ],
            ),
            None => catalog.text_with(keys::WINDOW, &[("from", &from), ("to", &to)]),
        });
    }
    if list.cut {
        lines.push(catalog.text_count(keys::CUT, list.changes().count() as u64, &[]));
    }
    let since = |key: &str, at: UnixMillis| {
        let moment = kd_catalog::changes::moment(catalog, at, now);
        catalog.text_with(key, &[("moment", &moment)])
    };
    // Older than what is shown: not the end of the list.
    if !list.cut {
        lines.extend(
            list.external_secrets_only_before
                .map(|at| since(keys::OLDER_APP, at)),
        );
        lines.extend(list.followed_since.map(|at| since(keys::FOLLOWED, at)));
    }
    lines
}

#[cfg(test)]
mod tests;
