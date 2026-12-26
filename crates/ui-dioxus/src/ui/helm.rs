//! The detail of a Helm release: its history, from the labels of its Secrets, and the
//! content of one revision, read on request ([`crate::helm`]).
//!
//! [`overview`] replaces the Overview of a generic object: a release has no uid, no
//! condition, no event and no YAML of its own. The content comes first in two columns,
//! beside the history; in one column the history comes first, since a content may be long.
//!
//! The texts of a content are text nodes ([`crate::text::display_safe`]), never an
//! attribute, a list key or a script. "Copier" puts the text shown on the clipboard as the
//! value of a Secret (concealed, cleared after 30 s on macOS).

use dioxus::prelude::*;
use kd_api::ObjectKey;
use kd_api::detail::{DetailPresence, DetailSummary, DetailView};
use kd_api::helm::{ReleaseContent, ReleaseObject, ReleaseRevision, ReleaseSummary};
use kd_api::rows::Severity;
use kd_api::view::TableId;
use kd_catalog::detail::keys as dkeys;
use kd_catalog::keys;
use kd_catalog::kinds::helm::keys as hkeys;
use kd_catalog::kinds::keys as kind_keys;

use super::View;
use super::detail::{labels_part, section, two_columns, yaml_lines};
use super::protected::{guarded_class, send};
use super::secret_values::values_failure;
use crate::clipboard::{self, Copied};
use crate::helm::{
    ContentTab, ReleaseState, TEXT_ELEMENT_ID, copy_note, hide_click, revision_severity, sent,
    show_click,
};
use crate::table::StatusTone;
use crate::text::display_safe;

/// The lines of a text drawn with their number and their key; the rest of a very long one
/// is one block of plain text.
const DRAWN_LINES: usize = 3_000;

/// The Overview of a release.
pub(super) fn overview(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    let state_text = |text: String| {
        rsx! {
            div { class: "detail-state", role: "status", "{text}" }
        }
    };
    let release = match &detail.summary {
        _ if detail.presence == DetailPresence::NotFound => None,
        DetailSummary::Resource(summary) => summary.release.as_deref(),
        _ => None,
    };
    let Some(release) = release else {
        return state_text(
            catalog.text(if detail.presence == DetailPresence::NotFound {
                keys::DETAIL_NOT_FOUND
            } else {
                kind_keys::SUMMARY_LOADING
            }),
        );
    };
    let history = history(view, &detail.key, release);
    let content = content_part(view, &detail.key, release);
    let labels = labels_part(view, &detail.metadata);
    let latest = release.latest().map_or(0, |latest| latest.revision);
    let band = super::release_changes::band(view, &detail.key, latest);
    if two_columns(view) {
        return rsx! {
            {band}
            div { class: "ov",
                div { class: "ov-main", {content} }
                div { class: "ov-side",
                    {history}
                    {labels}
                }
            }
        };
    }
    rsx! {
        {band}
        div { class: "ov one",
            div { class: "ov-main",
                {history}
                {content}
                {labels}
            }
        }
    }
}

/// The badge of the header: the status of the latest revision, in the tone of its row when
/// the list holds it (an operation that lasts needs attention).
pub(super) fn badge(release: &ReleaseSummary, row: Severity) -> Element {
    let Some(latest) = release.latest() else {
        return rsx! {};
    };
    let severity = match row {
        Severity::Unknown => revision_severity(latest),
        known => known,
    };
    super::badges::badge(tone_of(severity), &display_safe(&latest.status))
}

pub(super) fn tone_of(severity: Severity) -> StatusTone {
    match severity {
        Severity::Failing => StatusTone::Critical,
        Severity::Warning => StatusTone::Warning,
        Severity::Progressing => StatusTone::Progress,
        Severity::Healthy => StatusTone::Good,
        Severity::Unknown => StatusTone::Done,
    }
}

// ------------------------------------------------------------------ history

/// "Historique": one row per revision, newest first; its button shows its content.
fn history(view: &View, key: &ObjectKey, release: &ReleaseSummary) -> Element {
    let catalog = view.catalog();
    let rows: Vec<Element> = release
        .history
        .iter()
        .map(|revision| revision_row(view, key, revision))
        .collect();
    let more = (release.more > 0)
        .then(|| catalog.text_count(hkeys::HISTORY_MORE, u64::from(release.more), &[]));
    section(
        catalog.text(hkeys::HISTORY),
        None,
        rsx! {
            div { class: "helm-revs", {rows.into_iter()} }
            if let Some(more) = more {
                p { class: "rel-more", "{more}" }
            }
            {super::release_changes::no_helm(view)}
        },
    )
}

/// The class of the status of `revision`.
pub(super) fn revision_tone(revision: &ReleaseRevision) -> &'static str {
    tone_of(revision_severity(revision)).css_class()
}

fn revision_row(view: &View, key: &ObjectKey, revision: &ReleaseRevision) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let number = revision.revision;
    let tone = revision_tone(revision);
    let status = display_safe(&revision.status).into_owned();
    let (age, at) = match revision.updated_at {
        Some(at) => (catalog.date_cell(at, now), catalog.date_time(at, now)),
        None => (String::new(), String::new()),
    };
    let open = view.data.release.as_ref().is_some_and(|data| {
        &data.release == key && data.revision == number && data.state != ReleaseState::Changed
    });
    let label = catalog.text_with(hkeys::SHOW_REVISION, &[("revision", &number.to_string())]);
    let revision_word = catalog.text(hkeys::REVISION);
    let class = guarded_class(view, "helm-rev");
    let click_view = view.clone();
    let click_key = key.clone();
    rsx! {
        button {
            key: "{number}",
            class: "{class}",
            r#type: "button",
            title: "{label}",
            "aria-label": "{revision_word} {number}, {status}. {label}",
            "aria-pressed": if open { "true" } else { "false" },
            onclick: move |_| show(&click_view, &click_key, number),
            span { class: "n", "{number}" }
            span { class: "{tone}", i {} span { "{status}" } }
            span { class: "at", title: "{at}", "{age}" }
        }
    }
}

// ------------------------------------------------------------------ content

/// "Contenu de la révision 3": the button in its heading, then what was read.
fn content_part(view: &View, key: &ObjectKey, release: &ReleaseSummary) -> Element {
    let catalog = view.catalog();
    let data = view
        .data
        .release
        .as_ref()
        .filter(|data| &data.release == key);
    let latest = release.latest().map_or(0, |latest| latest.revision);
    // After a change, the button reads the latest: the one shown may be gone.
    let revision = match data {
        Some(data) if data.state != ReleaseState::Changed => data.revision,
        _ => latest,
    };
    let state = data.map(|data| &data.state);
    let title = catalog.text_with(hkeys::CONTENT, &[("revision", &revision.to_string())]);
    let hint = || {
        let text = catalog.text(hkeys::CONTENT_HINT);
        rsx! {
            p { class: "muted helm-hint", "{text}" }
        }
    };
    let body = match state {
        Some(ReleaseState::Shown(content)) => shown(view, key, content, &title),
        Some(ReleaseState::Failed { code, params }) => values_failure(view, *code, params),
        Some(ReleaseState::Changed) => {
            let note = catalog.text(hkeys::CHANGED);
            rsx! {
                p { class: "helm-hint", role: "status", "{note}" }
                {hint()}
            }
        }
        Some(ReleaseState::Reading) | None => hint(),
    };
    section(title, Some(button(view, key, revision, state)), body)
}

/// "Afficher le contenu", "Lecture du contenu…" or "Masquer".
fn button(view: &View, key: &ObjectKey, revision: u32, state: Option<&ReleaseState>) -> Element {
    let catalog = view.catalog();
    let click_view = view.clone();
    match state {
        Some(ReleaseState::Shown(_)) => {
            let label = catalog.text(keys::SECRET_VALUES_HIDE);
            rsx! {
                button {
                    class: "btn small secret-values-action",
                    r#type: "button",
                    onclick: move |_| hide(&click_view),
                    "{label}"
                }
            }
        }
        Some(ReleaseState::Reading) => {
            let label = catalog.text(hkeys::READING);
            rsx! {
                button {
                    class: "btn small secret-values-action",
                    r#type: "button",
                    disabled: true,
                    "{label}"
                }
            }
        }
        Some(ReleaseState::Failed { .. } | ReleaseState::Changed) | None => {
            let label = catalog.text(hkeys::SHOW);
            let class = guarded_class(view, "btn small secret-values-action");
            let click_key = key.clone();
            rsx! {
                button {
                    class: "{class}",
                    r#type: "button",
                    onclick: move |_| show(&click_view, &click_key, revision),
                    "{label}"
                }
            }
        }
    }
}

/// One read of the content of `revision` (ignored while the click guard of a detail just
/// opened runs, and for the revision already read or shown).
fn show(view: &View, key: &ObjectKey, revision: u32) {
    let held = view.host_data.peek().release.as_ref().is_some_and(|data| {
        &data.release == key
            && data.revision == revision
            && matches!(data.state, ReleaseState::Reading | ReleaseState::Shown(_))
    });
    let Some(command) = show_click(&view.state.peek(), key, revision).filter(|_| !held) else {
        return;
    };
    // The command first, then the state, and only once it is sent: a read never sent must
    // not wait forever.
    let asked = view
        .app
        .source
        .send(view.frame.generation_for(TableId::Pods), command);
    if asked.is_ok() {
        let mut data = view.host_data;
        view.update(|ui| {
            data.with_mut(|data| sent(&mut data.release, &mut ui.release, key, revision));
            Vec::new()
        });
    }
}

/// "Masquer": the content goes now, and the host is told.
fn hide(view: &View) {
    let mut data = view.host_data;
    let mut command = None;
    view.update(|ui| {
        command = Some(data.with_mut(|data| hide_click(&mut data.release, &mut ui.release)));
        Vec::new()
    });
    if let Some(command) = command {
        send(&view.app.source, &view.frame, command);
    }
}

/// The content read: the chart and what Helm says, the choice of a part, and that part.
fn shown(view: &View, key: &ObjectKey, content: &ReleaseContent, title: &str) -> Element {
    let catalog = view.catalog();
    let mut facts: Vec<(String, String, bool)> = Vec::new();
    if let Some(chart) = &content.chart {
        facts.push((
            catalog.text(hkeys::CHART),
            format!(
                "{} {}",
                display_safe(&chart.name),
                display_safe(&chart.version)
            ),
            true,
        ));
        if let Some(version) = &chart.app_version {
            facts.push((
                catalog.text(hkeys::APP_VERSION),
                display_safe(version).into_owned(),
                true,
            ));
        }
    }
    if let Some(description) = &content.description {
        facts.push((
            catalog.text(hkeys::DESCRIPTION),
            display_safe(description.expose()).into_owned(),
            false,
        ));
    }
    let tab = view.ui.release.tab;
    rsx! {
        dl { class: "okv",
            for (index , (label , value , mono)) in facts.into_iter().enumerate() {
                div { key: "{index}", class: "okv-row",
                    dt { "{label}" }
                    dd { class: if mono { "mono" } else { "" }, "{value}" }
                }
            }
        }
        {parts(view, key, content, tab, title)}
        {part(view, key, content, tab)}
    }
}

/// The choice of the part, and "Copier" for a text.
fn parts(
    view: &View,
    key: &ObjectKey,
    content: &ReleaseContent,
    tab: ContentTab,
    title: &str,
) -> Element {
    let catalog = view.catalog();
    let buttons = ContentTab::ALL.into_iter().map(|choice| {
        let text = catalog.text(match choice {
            ContentTab::Set => hkeys::TAB_SET,
            ContentTab::All => hkeys::TAB_ALL,
            ContentTab::Notes => hkeys::TAB_NOTES,
            ContentTab::Objects => hkeys::TAB_OBJECTS,
        });
        let count = (choice == ContentTab::Objects && !content.objects.is_empty())
            .then(|| catalog.count(content.objects.len() as u64 + u64::from(content.more_objects)));
        let on = choice == tab;
        let click_view = view.clone();
        rsx! {
            button {
                key: "{text}",
                class: if on { "on" },
                r#type: "button",
                role: "radio",
                "aria-checked": if on { "true" } else { "false" },
                onclick: move |_| {
                    click_view
                        .update(|ui| {
                            ui.release.tab = choice;
                            Vec::new()
                        })
                },
                "{text}"
                if let Some(count) = count {
                    span { class: "n", "{count}" }
                }
            }
        }
    });
    let copy = tab.text(content).is_some().then(|| {
        let label = catalog.text(keys::ACTION_COPY);
        let note = view
            .ui
            .release
            .copied
            .filter(|(copied, _)| *copied == tab)
            .map(|(_, clears)| {
                catalog.text(if clears {
                    keys::SECRET_VALUES_COPIED
                } else {
                    keys::SECRET_VALUES_COPIED_NO_CLEAR
                })
            });
        let copy_view = view.clone();
        let copy_key = key.clone();
        rsx! {
            div { class: "edit-actions",
                if let Some(note) = note {
                    span { class: "copied", role: "status", "{note}" }
                }
                button {
                    class: "btn small copy",
                    r#type: "button",
                    onclick: move |_| copy_text(&copy_view, &copy_key, tab),
                    "{label}"
                }
            }
        }
    });
    rsx! {
        div { class: "yaml-bar helm-bar",
            div { class: "segm", role: "radiogroup", "aria-label": "{title}", {buttons} }
            if let Some(copy) = copy {
                {copy}
            }
        }
    }
}

/// The part chosen, or that it is empty.
fn part(view: &View, key: &ObjectKey, content: &ReleaseContent, tab: ContentTab) -> Element {
    let catalog = view.catalog();
    let empty = |text: &str| {
        let text = catalog.text(text);
        rsx! {
            p { class: "muted", "{text}" }
        }
    };
    let text = tab.text(content);
    match (tab, text) {
        (ContentTab::Objects, _) if content.objects.is_empty() => empty(hkeys::OBJECTS_NONE),
        (ContentTab::Objects, _) => objects(view, key, content),
        (ContentTab::Set, None) => empty(hkeys::SET_NONE),
        (ContentTab::All, None) => empty(hkeys::ALL_NONE),
        (ContentTab::Notes, None) => empty(hkeys::NOTES_NONE),
        (ContentTab::Notes, Some(text)) => {
            let text = display_safe(text.expose()).into_owned();
            rsx! {
                pre { id: TEXT_ELEMENT_ID, class: "yaml helm-notes selectable", "{text}" }
            }
        }
        (ContentTab::Set | ContentTab::All, Some(text)) => {
            let text = text.expose();
            // The start of the line after the last one drawn.
            let cut = text
                .match_indices('\n')
                .nth(DRAWN_LINES - 1)
                .map_or(text.len(), |(at, _)| at + 1);
            let lines = yaml_lines(&text[..cut]);
            let rest = display_safe(&text[cut..]).into_owned();
            rsx! {
                pre { id: TEXT_ELEMENT_ID, class: "yaml selectable",
                    for (index , line) in lines.into_iter().enumerate() {
                        span { key: "{index}", class: "yl",
                            "{line.indent}"
                            if !line.key.is_empty() {
                                span { class: "yk", "{line.key}" }
                            }
                            "{line.rest}\n"
                        }
                    }
                    if !rest.is_empty() {
                        span { class: "helm-rest", "{rest}" }
                    }
                }
            }
        }
    }
}

/// "Copier" of the part `tab`, read from the host data now (it may have gone since the
/// render).
fn copy_text(view: &View, key: &ObjectKey, tab: ContentTab) {
    let copied = {
        let data = view.host_data.peek();
        let text = match data.release.as_ref().filter(|data| &data.release == key) {
            Some(crate::helm::ReleaseData {
                state: ReleaseState::Shown(content),
                ..
            }) => tab.text(content),
            _ => None,
        };
        match text {
            Some(text) => clipboard::copy_secret(text.expose()),
            None => return,
        }
    };
    if copied == Copied::Unsupported {
        super::banner::copy_element_text(TEXT_ELEMENT_ID);
    }
    if let Some(note) = copy_note(tab, copied) {
        view.update(move |ui| {
            ui.release.copied = Some(note);
            Vec::new()
        });
    }
}

/// The objects of the manifest, in its order: the name of one the app can open is a link.
fn objects(view: &View, key: &ObjectKey, content: &ReleaseContent) -> Element {
    let catalog = view.catalog();
    let namespace = key.namespace.as_deref().unwrap_or_default();
    let rows: Vec<Element> = content
        .objects
        .iter()
        .enumerate()
        .map(|(index, object)| object_row(view, index, object, namespace))
        .collect();
    let more = (content.more_objects > 0)
        .then(|| catalog.text_count(hkeys::OBJECTS_MORE, u64::from(content.more_objects), &[]));
    rsx! {
        div { class: "helm-objects", {rows.into_iter()} }
        if let Some(more) = more {
            p { class: "rel-more", "{more}" }
        }
    }
}

fn object_row(view: &View, index: usize, object: &ReleaseObject, release: &str) -> Element {
    let catalog = view.catalog();
    let kind = display_safe(&object.kind).into_owned();
    // The namespace only when it is not the one of the release.
    let name = match object.namespace.as_deref() {
        Some(namespace) if namespace != release => {
            format!("{}/{}", display_safe(namespace), display_safe(&object.name))
        }
        _ => display_safe(&object.name).into_owned(),
    };
    let api_version = display_safe(&object.api_version).into_owned();
    let target = object.key(&view.frame.kinds, release);
    let title = catalog.text_with(dkeys::LINK_TITLE, &[("object", &format!("{kind} {name}"))]);
    let open_view = view.clone();
    rsx! {
        div { key: "{index}", class: "rel",
            span { class: "kd", title: "{api_version}", "{kind}" }
            if let Some(target) = target {
                a {
                    class: "rlink mono",
                    href: "#",
                    title: "{title}",
                    onclick: move |event: MouseEvent| {
                        event.prevent_default();
                        super::badges::open_in_drawer(&open_view, target.clone());
                    },
                    "{name}"
                }
            } else {
                span { class: "rname mono", title: "{name}", "{name}" }
            }
        }
    }
}
