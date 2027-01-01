//! The detail of one object ("Detail" of `DESIGN.md`): one layout for every kind, a page in
//! the place of the list or the screen it was opened from ([`crate::drawer`]).
//!
//! - **Top**, one line: the way back (Escape), the name with the freshness badge when the
//!   source is not live, then the actions of the object ([`super::actions`]: its kind's
//!   buttons, "Logs l" off the Logs tab, "Shell s", "Redirection de port… ⇧F" for a Pod;
//!   "Redirection de port…" for a Service, Deployment or StatefulSet, then "Éditer ⌘E" and
//!   "Supprimer… ⌘⌫" on every listed kind, each disabled with its reason as everywhere)
//!   and "⋯" with the copies (the name, the chain `y` where a chain applies).
//! - **Facts**, under it: the status first ("CrashLoopBackOff · 38 restarts"), then by kind
//!   ("Pod in payments · Node kwok-node-4307 · Ready 0/1 · Created 2h 41m ago"); the
//!   namespace leads to the list of the kind on it.
//! - **Tabs**, in the order of [`kd_api::detail::DetailTab::for_object`]: Overview, Why
//!   (only for a Pod, an ExternalSecret, an Application or a Certificate, only while it
//!   fails or its known chain has a cause, with a red dot; kept while it is the tab
//!   shown), Events with their count, Logs (Pods and workloads), YAML. Each tab is a
//!   keyed element; the dot and the count are elements of their tab.
//! - **Overview**: the cause in one sentence, the charts of its CPU and memory, then two
//!   columns ([`kd_tokens::layout::DETAIL_SIDE_WIDTH`] on the right), one in a narrow page.
//!   First, or left: the cause
//!   ([`super::cause`], only from a chain the app already holds), the containers of a
//!   Pod with their ports (or the key fields of the kind and its declared ports, each
//!   TCP port with its own "Rediriger…": [`super::ports`]), the conditions, the three
//!   latest events
//!   ("All n" opens the Events tab). Then, or right: the related objects with their states, the
//!   properties, the labels and the annotations.
//! - **Events**: every event, newest first, in the rows of "Latest events".
//! - **Why**: the shared "Why?" ([`super::why`]): the chain of a Pod or an
//!   ExternalSecret, or the "Why?" of an Application or a Certificate read from its
//!   detail. The relations of the other kinds are in "Related" of the Overview. Reached
//!   with the arrows, the tab asks for nothing: the chain is asked for by `w`, Enter, a
//!   click on the tab or on "See the chain" (a chain request widens the Secret/ConfigMap
//!   watches, rule V6).
//! - **YAML**: read only, mono, line numbers (CSS counters: "Copier" copies the text
//!   only), with "Éditer" next to "Copier"; in edit mode, the editor of
//!   [`super::edit`] ([`crate::edit`]: a text field with line numbers, "Vérifier…" and
//!   "Annuler", what the host refused).
//!
//! Everything comes from the core ([`kd_api::detail::DetailView`]), the chain the app
//! already holds, the index of what the host holds and the catalog: drawing a tab sends
//! nothing. Cluster text goes through `display_safe` and is drawn as text nodes only; a
//! name in a raw message is a link when the app holds the object (`crate::linkify`). A
//! Secret is never more than its name and its key names. The YAML text is kept only
//! while its tab is open, and "Copier" copies the element of its own id
//! ([`YAML_ELEMENT_ID`]): no cluster text goes into a script.

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::chain::ChainDocument;
use kd_api::codes::param;
use kd_api::deletion::DeletionState;
use kd_api::detail::{
    ConditionState, ConditionView, ContainerRole, ContainerStateView, ContainerView, DetailEvent,
    DetailEventType, DetailPresence, DetailStatus, DetailSummary, DetailTab, DetailView,
    EventsRead, ExternalSecretSummary, KeyList, KeysSummary, MetadataView, PodSummary,
    StoreSummary,
};
use kd_api::resources::{RelationKind, ResourceSummary, cert_manager};
use kd_api::rows::Severity;
use kd_api::scaling::ScalingState;
use kd_api::scans::ScanTools;
use kd_api::{Code, Kind, ObjectKey};
use kd_catalog::detail::keys as dkeys;
use kd_catalog::kinds::keys as kind_keys;
use kd_catalog::{Catalog, format, keys};
use kd_tokens::layout;

use super::kinds::{condition_tone, tone_of};
use super::usage::Subject;
use super::{View, icons};
use crate::actions::{ObjectAction, Place};
use crate::keys::{
    Effect, FocusTarget, chain_click, close_detail, copy_detail_chain, drawer_namespace, has_chain,
    request_why, select_tab, why_requested,
};
use crate::source::YamlAnswer;
use crate::state::{DetailUi, Region};
use crate::table::{StatusTone, pod_status_tone};
use crate::text::{Face, Weight, display_safe, face_width, middle_fit, ui_text_width};

/// The id of the element that holds the YAML text ("Copier" copies it).
pub const YAML_ELEMENT_ID: &str = "detail-yaml";

/// The id of the title of the detail: the name of the object, cut in its middle when it is long.
pub const NAME_ELEMENT_ID: &str = "detail-name";

/// The id of the element out of sight with the whole name ("Copy name" copies it where the
/// webview copies).
pub const NAME_SOURCE_ID: &str = "detail-name-source";

/// How many related objects the Related section shows before "n more".
pub const RELATED_SHOWN: usize = 12;

/// The widest the kind column of Related gets (a longer kind ends with an ellipsis,
/// whole in its tooltip); it is as wide as the longest kind of the lines shown.
const RELATED_KIND_MAX: f64 = 140.0;

/// The gap between the kind, the name and the state of a related line.
pub(super) const RELATED_GAP: f64 = 10.0;

/// The narrowest a related name is cut to before its state goes under it, about 18
/// letters.
const RELATED_NAME_FLOOR: f64 = 112.0;

/// How many events "Latest events" shows.
pub const LATEST_EVENTS: usize = 3;

/// The detail of the object the UI opened, drawn only when it is that object (a late
/// answer for another one is never drawn).
pub fn shown_detail<'a>(view: &'a View, state: &DetailUi) -> Option<&'a DetailView> {
    view.data
        .detail
        .as_deref()
        .filter(|detail| detail.key == state.key)
}

/// Whether the bar under the header says that the object of the detail is gone.
pub fn is_deleted(view: &View) -> bool {
    let detail = (view.ui.detail.as_ref()).and_then(|state| shown_detail(view, state));
    detail.is_some_and(|detail| matches!(detail.presence, DetailPresence::Deleted { .. }))
}

/// The chain the app already holds for the object of the detail (the last chain the
/// core sent, when it starts there): the banner, the Why dot and `y` read only this
/// one. Nothing is asked for.
pub fn known_detail_chain(view: &View) -> Option<&ChainDocument> {
    let key = &view.ui.detail.as_ref()?.key;
    crate::chain::known_chain(view.data.chain.as_deref(), key)
}

/// Copies the chain the app holds for the object of the detail, in Markdown, then says
/// so ([`say_chain_copied`]). Where the webview copies, the
/// page holds the copy sources of that chain ([`render`]).
pub fn copy_known_chain(view: &View) {
    let fresh = view.state.peek().clone();
    let Some(key) = fresh.detail.as_ref().map(|detail| detail.key.clone()) else {
        return;
    };
    let Some(document) = crate::chain::known_chain(view.data.chain.as_deref(), &key) else {
        return;
    };
    let format = crate::chain::CopyFormat::Markdown;
    let text = crate::chain::copy_text(
        view.catalog(),
        document,
        format,
        view.frame.context_name(),
        view.frame.now,
    );
    super::banner::copy_text(view, format.element_id(), &text, say_chain_copied);
}

/// Copies the name of the object of the detail (a name, never a value), then says so.
fn copy_name(view: &View, name: &str) {
    view.update(|ui| {
        if let Some(detail) = ui.detail.as_mut() {
            detail.copied = false;
            detail.menu = false;
        }
        vec![Effect::Focus(FocusTarget::Detail)]
    });
    super::banner::copy_text(view, NAME_SOURCE_ID, name, super::banner::say_copied);
}

/// "Copié dans le presse-papiers" of the chain of the detail: next to its button where the tab
/// shown draws one (the cause banner, the "Why?"), else in a toast.
pub(super) fn say_chain_copied(view: &View) {
    let mut fresh = view.clone();
    fresh.ui = view.state.peek().clone();
    let tab = fresh.ui.detail.as_ref().map(|detail| detail.tab);
    let has_note = match tab {
        Some(DetailTab::Overview) => known_detail_chain(&fresh)
            .is_some_and(|document| crate::chain::cause(document).is_some()),
        Some(DetailTab::Why) => super::why::keyboard(&fresh).shown,
        _ => false,
    };
    if !has_note {
        return super::banner::say_copied(view);
    }
    let mut state = view.state;
    state.with_mut(|ui| {
        if let Some(detail) = ui.detail.as_mut() {
            detail.copied = true;
        }
    });
}

/// `ns/name`, or the name of a cluster-scoped object.
pub fn qualified(key: &ObjectKey) -> String {
    let name = display_safe(&key.name);
    match &key.namespace {
        Some(namespace) => format!("{}/{name}", display_safe(namespace)),
        None => name.into_owned(),
    }
}

// ------------------------------------------------------------------ top

/// The font size of the name of a detail (the role `object-name`).
const NAME_FONT_SIZE: f64 = 20.0;

/// How much wider than [`Face::Strong`], the face of the tables, the name of a detail is drawn:
/// heavier and not as narrow (the role `object-name`). A name in lower case takes 1.05 to 1.07.
const NAME_WIDER: f64 = 1.08;

/// What the line of the name holds beside the name, its badge and its actions: its paddings,
/// the way back, "⋯" and the gaps between them (`.dtop`, app.css), and a few pixels kept so
/// that a rounding never lets the browser cut the name a second time.
const TOP_CHROME: f64 = 12.0 + 28.0 + 8.0 + 8.0 + 28.0 + 18.0 + 6.0;

/// The dot, the paddings and the gap of the freshness badge beside the name.
const BADGE_CHROME: f64 = 44.0;

/// The top of a detail: the way back to the list, its name and the actions of the object
/// ([`super::actions::bar`]) with "⋯" on one line, its facts under them ([`meta_line`]), the
/// same on every tab. The name is cut in its middle, whole in its tooltip. A click there
/// right after the click on the row that opened the detail does nothing ([`chain_click`]).
fn top(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let key = state.key.clone();
    let back_label = view.catalog().text(dkeys::DRAWER_CLOSE);
    let logs_shown = state.tab != DetailTab::Logs;
    let name = display_safe(&key.name).into_owned();
    let badge = detail
        .and_then(|detail| {
            view.catalog()
                .badge_if_not_live(&detail.header.freshness, view.frame.now)
        })
        .map(|badge| display_safe(&badge).into_owned());
    let badge_width = badge.as_deref().map_or(0.0, |badge| {
        crate::table::status_width(badge) + BADGE_CHROME
    });
    let room = page_width(view) - TOP_CHROME - badge_width;
    let size = NAME_FONT_SIZE * NAME_WIDER;
    let name_width = face_width(&name, size, Face::Strong);
    let bar = super::actions::bar(view, &key, logs_shown, room, name_width);
    let shown = middle_fit(&name, bar.name_room, size, Face::Strong).into_owned();
    let actions = super::actions::buttons(view, &key, &bar);
    // On a line too short for "Change the mode", its menu opens under the "⋯".
    let modes = (state.mode_menu && bar.folds(ObjectAction::PolicyMode))
        .then(|| super::compliance_orders::mode_menu(view, &key));
    let menu = more_menu(view, state, &name, bar.folded);
    let back_view = view.clone();
    rsx! {
        div { class: "dtop",
            button {
                class: "icon-btn dback",
                r#type: "button",
                title: "{back_label} (esc)",
                "aria-label": "{back_label}",
                onclick: move |_| back_view.update(|ui| chain_click(ui, close_detail)),
                {icons::arrow_left(16)}
            }
            div { class: "oname",
                h2 { id: NAME_ELEMENT_ID, title: "{name}", "{shown}" }
                if crate::clipboard::COPIES_IN_WEBVIEW {
                    span { id: NAME_SOURCE_ID, class: "copy-source selectable", "aria-hidden": "true", "{name}" }
                }
                if let Some(badge) = badge {
                    span { class: "pbadge done fresh", i {} "{badge}" }
                }
            }
            {meta_line(view, state, detail)}
            div { class: "dactions", {actions} {menu} {modes} }
        }
    }
}

/// The namespace of an object: a link to the list of its kind on it, when the kind has a
/// list.
fn namespace_link(view: &View, key: &ObjectKey, namespace: &str) -> Element {
    let Some(screen) = crate::palette::list_screen(key, &view.frame.kinds) else {
        return rsx! {
            b { "{namespace}" }
        };
    };
    let list = super::mainbar::screen_title(view, screen);
    let title = view.catalog().text_with(
        dkeys::CRUMB_NAMESPACE,
        &[("list", &list), ("namespace", namespace)],
    );
    let open_view = view.clone();
    let value = key.namespace.clone().unwrap_or_default();
    rsx! {
        button {
            class: "ns",
            r#type: "button",
            title: "{title}",
            onclick: move |_| {
                let namespace = value.clone();
                open_view
                    .update(move |ui| {
                        chain_click(ui, |ui| drawer_namespace(ui, screen, namespace))
                    })
            },
            "{namespace}"
        }
    }
}

/// The "⋯" menu of the detail: the actions its line has no room for (`folded`), then the
/// copies of the object ([`crate::actions::Place::Menu`]: "Copier le nom", then "Copier la
/// chaîne `y`" where a chain applies), then "Supprimer…" alone when it left the line too.
fn more_menu(
    view: &View,
    state: &DetailUi,
    name: &str,
    folded: Vec<(ObjectAction, Option<String>)>,
) -> Element {
    let catalog = view.catalog();
    let more = catalog.text(dkeys::MORE);
    let open = state.menu;
    let key = state.key.clone();
    let items = crate::actions::placed(&key, Place::Menu);
    let copy_name_item = items.contains(&ObjectAction::CopyName);
    let chain = items.contains(&ObjectAction::CopyChain);
    let known = known_detail_chain(view).is_some();
    let copy_chain = catalog.text(keys::ACTION_COPY_CHAIN);
    let copy_name_label = catalog.text(dkeys::MENU_COPY_NAME);
    let toggle_view = view.clone();
    let chain_view = view.clone();
    let name_view = view.clone();
    let name = name.to_string();
    let (delete, folded): (Vec<_>, Vec<_>) = folded
        .into_iter()
        .partition(|(action, _)| *action == ObjectAction::Delete);
    let item = |(action, reason)| super::actions::folded_item(view, &state.key, action, reason);
    let folded: Vec<Element> = folded.into_iter().map(item).collect();
    let delete = delete.into_iter().next().map(item);
    let actions_first = !folded.is_empty();
    rsx! {
        div { class: "pmore dmore",
            button {
                class: "icon-btn",
                r#type: "button",
                title: "{more}",
                "aria-label": "{more}",
                "aria-expanded": if open { "true" } else { "false" },
                onclick: move |_| {
                    toggle_view
                        .update(|ui| {
                            chain_click(
                                ui,
                                |ui| {
                                    // One menu at a time: the "⋯" of the Why tab closes.
                                    ui.row_menu = None;
                                    if let Some(detail) = ui.detail.as_mut() {
                                        detail.menu = !detail.menu;
                                        detail.why_menu = false;
                                        detail.mode_menu = false;
                                    }
                                    Vec::new()
                                },
                            )
                        })
                },
                {icons::more(16)}
            }
            if open {
                div { class: "pmenu on-slab", role: "menu",
                    {folded.into_iter()}
                    if actions_first {
                        div { class: "pmenu-sep", role: "separator" }
                    }
                    if copy_name_item {
                        button {
                            class: "pmenu-item",
                            r#type: "button",
                            role: "menuitem",
                            onclick: move |_| copy_name(&name_view, &name),
                            {icons::copy(14)}
                            "{copy_name_label}"
                        }
                    }
                    if chain {
                        button {
                            class: "pmenu-item",
                            r#type: "button",
                            role: "menuitem",
                            onclick: move |_| chain_view.update(|ui| copy_detail_chain(ui, known)),
                            {icons::copy(14)}
                            "{copy_chain}"
                            span { class: "kbd", "y" }
                        }
                    }
                    if let Some(delete) = delete {
                        div { class: "pmenu-sep", role: "separator" }
                        {delete}
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ page

/// The detail, in the place of the screen it was opened from.
pub fn render(view: &View) -> Element {
    let Some(state) = view.ui.detail.clone() else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let region = catalog.text(keys::DETAIL_TITLE);
    let detail = shown_detail(view, &state);
    let deleted = detail.and_then(|detail| match detail.presence {
        DetailPresence::Deleted { at } => Some(at),
        _ => None,
    });
    let deleted_text = deleted.map(|at| {
        let name = display_safe(&state.key.name).into_owned();
        catalog.text_with(
            keys::DETAIL_DELETED,
            &[
                ("name", &name),
                ("time", &catalog.date_time(at, view.frame.now)),
            ],
        )
    });
    let class = if deleted.is_some() {
        "drawer on-slab deleted"
    } else {
        "drawer on-slab"
    };
    let double_view = view.clone();
    let body_class = match state.tab {
        DetailTab::Logs
        | DetailTab::Files
        | DetailTab::Resources
        | DetailTab::History
        | DetailTab::Analyses
        | DetailTab::Applications
        | DetailTab::Scans => "detail-body logs-body",
        _ => "detail-body",
    };
    // The change of a release has the place of the tabs.
    let changes = shown_change(&state).is_some();
    let mut handle = view.handles.detail;
    let focus_on_mount = view.ui.focus == Region::Detail;
    let focus_view = view.clone();
    // Where the webview copies, the chain the app holds is in the page (hidden) for
    // "Copy chain" outside the Why tab, which draws its own.
    let copy_sources = (crate::clipboard::COPIES_IN_WEBVIEW && state.tab != DetailTab::Why)
        .then(|| {
            known_detail_chain(view)
                .map(|document| super::why::document_copy_sources(view, document))
        })
        .flatten();
    rsx! {
        aside {
            class: class,
            tabindex: "0",
            role: "region",
            "aria-label": "{region}",
            // The second half of a double click on the row that just opened the detail
            // (nothing once the guard has passed).
            ondoubleclick: move |_| double_view.update(crate::keys::drawer_double_click),
            onmounted: move |event| {
                let element = event.data();
                handle.set(Some(element.clone()));
                // The detail was opened with the keyboard focus on it: the element did
                // not exist when the focus was asked for.
                if focus_on_mount {
                    spawn(async move {
                        let _ = element.set_focus(true).await;
                    });
                }
            },
            onfocus: move |_| {
                focus_view
                    .update(|ui| {
                        ui.focus = Region::Detail;
                        // A press in the drawer closes the "⋯" menus (of its top and of
                        // the Why tab).
                        if let Some(detail) = ui.detail.as_mut() {
                            detail.menu = false;
                            detail.why_menu = false;
                            detail.mode_menu = false;
                        }
                        Vec::new()
                    })
            },
            {top(view, &state, detail)}
            if let Some(text) = deleted_text {
                p { class: "detail-deleted", role: "status", "{text}" }
            }
            if changes {
                div { class: "detail-body hu-body", {tab_body(view, &state, detail)} }
            } else {
                {tab_bar(view, &state, detail)}
                div { class: body_class, role: "tabpanel",
                    {tab_body(view, &state, detail)}
                }
            }
            if let Some(sources) = copy_sources {
                {sources}
            }
        }
    }
}

/// The status badge of the object: a Pod ("CrashLoopBackOff · 38 restarts"), an
/// ExternalSecret, a store ("Pas prêt"), a kind of the generic browser (the columns
/// of its row with a tone, or its `Ready` condition).
fn status_badge(view: &View, detail: &DetailView) -> Element {
    // A rule has a mode, which says more than what its engine wrote.
    if let Some(mode) = super::compliance::badge(view, &detail.key) {
        return mode;
    }
    let catalog = view.catalog();
    match &detail.header.status {
        DetailStatus::Pod {
            status,
            severity,
            restarts,
            ..
        } => {
            let tone = pod_status_tone(status, *severity);
            let mut text = display_safe(status).into_owned();
            if *restarts > 0 {
                text.push_str(" · ");
                text.push_str(&catalog.text_count(
                    keys::DETAIL_RESTARTS,
                    u64::from(*restarts),
                    &[],
                ));
            }
            super::badges::badge(tone, &text)
        }
        DetailStatus::ExternalSecret { state } => super::badges::badge(
            super::tables::eso_state_tone(*state),
            &catalog.eso_state(*state),
        ),
        DetailStatus::Store { ready } => {
            super::badges::badge(condition_tone("Ready", ready), &ready_word(catalog, ready))
        }
        DetailStatus::None => match &detail.summary {
            DetailSummary::Resource(summary) => generic_badge(view, detail, summary),
            _ => rsx! {},
        },
    }
}

/// The badge of an object of the generic browser: the phase of a Rollout, else the statuses of
/// its row when the list under the detail holds it (the sync and health of an Application), else
/// the Status of a Node, else its `Ready` condition in its tone. A Certificate has its `Ready` and
/// its expiry from its row or from its summary.
fn generic_badge(view: &View, detail: &DetailView, summary: &ResourceSummary) -> Element {
    if let Some((severity, word)) = super::argo_rollout::status(detail) {
        return super::badges::badge(super::helm::tone_of(severity), word);
    }
    let kind_view = Arc::clone(&view.frame.kind_view);
    // The rows around the scroll of the list beside the drawer first: the row of the
    // drawer is usually the selected one, on screen.
    let scroll_top = view.ui.table(kd_api::view::TableId::Resources).scroll_top;
    if let Some(row) = super::badges::find_row(&kind_view.table, &detail.key, scroll_top) {
        return super::badges::generic_badges(view, &kind_view, Some(row));
    }
    if let Some(release) = &summary.release {
        return super::helm::badge(release, summary.severity);
    }
    if let Some((severity, word)) = super::application_set::status(detail, summary) {
        return super::badges::badge(super::helm::tone_of(severity), word);
    }
    if let Some((tone, status)) = node_status(summary) {
        return super::badges::badge(tone, status);
    }
    let ready = summary
        .conditions
        .iter()
        .find(|condition| condition.condition_type == "Ready");
    if detail.key.kind == Kind::Resource(cert_manager::certificates()) {
        // Not read yet: nobody knows when it ends.
        if summary.fields.is_empty() {
            return rsx! {};
        }
        let ready = ready.map_or("", |ready| ready_text(&ready.status));
        let ends = (summary.fields.iter())
            .find(|field| field.label == cert_manager::fields::NOT_AFTER)
            .and_then(|field| crate::why_chain::parse_utc(&field.value));
        return super::badges::certificate_badges(view, ready, summary.severity, ends);
    }
    match ready {
        Some(ready) => {
            let tone = match summary.severity {
                Severity::Failing => StatusTone::Critical,
                Severity::Warning => StatusTone::Warning,
                _ => condition_tone("Ready", &ready.status),
            };
            super::badges::badge(tone, &ready_word(view.catalog(), &ready.status))
        }
        None => rsx! {},
    }
}

/// The Status of a Node ("Ready,SchedulingDisabled") in the tone of its row, as its list has it.
fn node_status(summary: &ResourceSummary) -> Option<(StatusTone, &str)> {
    let field = (summary.fields.iter()).find(|field| field.label == "kinds.field.node_status")?;
    let tone = match field.value.as_str() {
        "Ready" => StatusTone::Good,
        "Ready,SchedulingDisabled" => StatusTone::Warning,
        _ => StatusTone::Critical,
    };
    Some((tone, &field.value))
}

/// The status of a `Ready` condition, as the cluster writes it in the cell of a list.
fn ready_text(ready: &ConditionState) -> &'static str {
    match ready {
        ConditionState::True => "True",
        ConditionState::False => "False",
        ConditionState::Unknown => "Unknown",
    }
}

/// A `Ready` condition as a state ("Prêt", "Pas prêt"), as the lists write it.
fn ready_word(catalog: &Catalog, ready: &ConditionState) -> String {
    super::why::status_word(catalog, "Ready", ready_text(ready)).unwrap_or_default()
}

/// One fact: its label, its value in the first ink, and its tooltip (the date and time of
/// an age).
struct Meta {
    label: String,
    value: String,
    title: Option<String>,
}

/// The facts: the status, "Pod in payments", then the fields of the kind, then "Created 2h 41m
/// ago".
fn meta_line(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let status = detail.map(|detail| status_badge(view, detail));
    let catalog = view.catalog();
    let now = view.frame.now;
    let kind = super::kinds::kind_name(view, state.key.kind);
    // "Pod in payments": the namespace drawn as a value.
    let first: Vec<(String, bool)> = match state.key.namespace.as_deref() {
        Some(namespace) => {
            let namespace = display_safe(namespace).into_owned();
            catalog
                .text_segments(
                    dkeys::META_IN,
                    &[("kind", &kind), ("namespace", &namespace)],
                )
                .into_iter()
                .map(|segment| {
                    let value = segment.mono && segment.text == namespace;
                    (segment.text, value)
                })
                .collect()
        }
        None => vec![(kind.clone(), false)],
    };
    let mut items: Vec<Meta> = Vec::new();
    if let Some(detail) = detail {
        match (&detail.summary, &detail.header.status) {
            (DetailSummary::Pod(pod), DetailStatus::Pod { ready, .. }) => {
                if let Some(node) = &pod.node {
                    items.push(Meta {
                        label: catalog.text(keys::DETAIL_NODE),
                        value: display_safe(node).into_owned(),
                        title: None,
                    });
                }
                items.push(Meta {
                    label: catalog.text(dkeys::FIELD_READY),
                    value: catalog.ready(*ready),
                    title: None,
                });
            }
            (DetailSummary::ExternalSecret(summary), _) => {
                if let Some(store) = &summary.store {
                    items.push(Meta {
                        label: catalog.text(keys::DETAIL_STORE),
                        value: display_safe(&store.name).into_owned(),
                        title: None,
                    });
                }
                if !summary.target_secret.is_empty() {
                    items.push(Meta {
                        label: Kind::Secret.as_str().to_string(),
                        value: display_safe(&summary.target_secret).into_owned(),
                        title: None,
                    });
                }
                items.push(Meta {
                    label: catalog.text(dkeys::FIELD_LAST_SYNC),
                    value: catalog.last_success(summary.refresh_time, now),
                    title: summary.refresh_time.map(|at| catalog.date_time(at, now)),
                });
            }
            (DetailSummary::Store(summary), _) => {
                if let Some(provider) = &summary.provider {
                    items.push(Meta {
                        label: catalog.text(keys::DETAIL_PROVIDER),
                        value: display_safe(provider).into_owned(),
                        title: None,
                    });
                }
            }
            (
                DetailSummary::Keys(KeysSummary {
                    keys: KeyList::Known(names),
                }),
                _,
            ) => items.push(Meta {
                label: String::new(),
                value: catalog.text_count(dkeys::META_KEYS, names.len() as u64, &[]),
                title: None,
            }),
            _ => {}
        }
        // "Created 2h 41m ago", its date and time in its tooltip (Properties does not
        // repeat it).
        let created = detail.metadata.created_at;
        if created > 0 && detail.presence != DetailPresence::NotFound {
            items.push(Meta {
                label: String::new(),
                value: catalog
                    .text_with(dkeys::META_CREATED, &[("age", &catalog.age(created, now))]),
                title: Some(catalog.date_time(created, now)),
            });
        }
    }
    let going = detail.is_some_and(|detail| {
        detail.presence == DetailPresence::Present && detail.metadata.deleting_at.is_some()
    });
    // The badge of a Pod says it already.
    let going = going && state.key.kind != Kind::Pod;
    rsx! {
        div { class: "ometa",
            {status}
            span { key: "in",
                for (index , (text , value)) in first.into_iter().enumerate() {
                    if value {
                        Fragment { key: "{index}", {namespace_link(view, &state.key, &text)} }
                    } else {
                        span { key: "{index}", "{text}" }
                    }
                }
            }
            // Kubernetes' word, never translated.
            if going {
                span { "Terminating" }
            }
            for (index , item) in items.into_iter().enumerate() {
                span { key: "{index}", title: item.title,
                    if item.label.is_empty() {
                        "{item.value}"
                    } else {
                        "{item.label} "
                        b { "{item.value}" }
                    }
                }
            }
        }
    }
}

/// Whether the object of the detail is being deleted, so that its Why tab says what keeps it:
/// the host says so, or its metadata does. Before either is there, as it was opened
/// ([`DetailUi::leaving`]).
pub(super) fn leaving(view: &View) -> bool {
    let Some(state) = view.ui.detail.as_ref() else {
        return false;
    };
    let said = crate::deletion::said(&view.data.deletion, &state.key);
    let detail = shown_detail(view, state);
    match (said, detail) {
        (None, None) => state.leaving,
        (Some(DeletionState::Gone) | None, _) => {
            detail.is_some_and(|detail| detail.metadata.deleting_at.is_some())
        }
        (Some(_), _) => true,
    }
}

/// Whether the Why tab of the detail says where the scale-up of a workload stops: the host
/// followed its road, because an autoscaler drives it or because it lacks Pods. Once the tab
/// is shown it stays, whatever the next reading says.
pub(super) fn scales(view: &View) -> bool {
    let Some(state) = view.ui.detail.as_ref() else {
        return false;
    };
    kd_api::scaling::may_scale(state.key.kind)
        && !leaving(view)
        && match crate::scaling::said(&view.data.scaling, &state.key) {
            Some(ScalingState::Read { .. }) => true,
            Some(_) => state.tab == DetailTab::Why,
            None => false,
        }
}

/// Whether the detail is the one of a Pod that waits for room on a Node, and the chain of the
/// core, when the app has it, finds no other cause: its Why tab says why no Node takes it. With
/// another cause that chain stays, and the Nodes are under it.
pub(super) fn waits(view: &View) -> bool {
    let Some(state) = view.ui.detail.as_ref() else {
        return false;
    };
    state.key.kind == Kind::Pod
        && !leaving(view)
        && crate::scaling::read_of(&view.data.scaling, &state.key)
            .is_some_and(|scaling| scaling.room.is_some())
        && known_detail_chain(view)
            .and_then(crate::chain::cause)
            .is_none()
}

/// Whether the Why tab is there whatever the kind of the object and its state: what keeps an
/// object that is being deleted, where the scale-up of a workload stops, or why no Node takes a
/// Pod.
pub(super) fn explained(view: &View) -> bool {
    leaving(view) || scales(view) || waits(view)
}

/// The tab drawn: the one chosen, or the Overview when it was the "Why?" of an object of a
/// kind that has none and that has nothing to explain ([`explained`]).
fn drawn_tab(state: &DetailUi, explained: bool) -> DetailTab {
    match state.tab {
        DetailTab::Why if !explained && !DetailTab::has_why(state.key.kind) => DetailTab::Overview,
        tab => tab,
    }
}

/// Whether the object of the detail fails, so that its Why tab shows with its red dot
/// (only for the kinds with a cause analysis, [`DetailTab::has_why`]): a failing Pod, or one
/// that runs between two crashes, an ExternalSecret in error, an Application or a Certificate
/// whose "Why?" has a cause, or an object whose chain the app already holds has a cause. An
/// object that is being deleted: something broken keeps it. An autoscaler, a workload whose
/// scale-up is followed or a Pod that waits for room: something broken stops it, which a lack
/// of room is not (rule A5).
pub fn why_failing(view: &View, detail: Option<&DetailView>) -> bool {
    if leaving(view) {
        return (view.ui.detail.as_ref())
            .is_some_and(|state| crate::deletion::fails(&view.data.deletion, &state.key));
    }
    if scales(view) || waits(view) {
        return (view.ui.detail.as_ref())
            .is_some_and(|state| crate::scaling::fails(&view.data.scaling, &state.key));
    }
    // An Application or a Certificate: its "Why?" has a cause.
    if let Some(cause) = super::why::summary_has_cause(view) {
        return cause;
    }
    let loops = detail.is_some_and(|detail| match &detail.summary {
        DetailSummary::Pod(pod) => {
            (pod.crash_loop_until).is_some_and(|until| view.frame.now <= until)
        }
        _ => false,
    });
    let failing = detail.is_some_and(|detail| match &detail.header.status {
        DetailStatus::Pod { severity, .. } => *severity == Severity::Failing,
        DetailStatus::ExternalSecret { state } => {
            super::tables::eso_state_tone(*state) == StatusTone::Critical
        }
        _ => false,
    });
    failing
        || loops
        || known_detail_chain(view)
            .and_then(crate::chain::cause)
            .is_some()
}

/// Notes in `ui` whether the object of its detail fails, as this render shows it
/// ([`why_failing`]): the reducers then offer its Why tab (`w`, the arrows, a click,
/// "Copier la chaîne") exactly when the tab bar draws it. Called before each key and
/// click is applied; a detail of another object than the one drawn is left as it is.
pub fn note_failing(view: &View, ui: &mut crate::state::UiState) {
    let Some(state) = view.ui.detail.as_ref() else {
        return;
    };
    let failing = why_failing(view, shown_detail(view, state));
    let leaving = leaving(view);
    let scales = scales(view);
    let waits = waits(view);
    let gone =
        crate::protected::gone_block(&view.frame, &view.data.protected, &state.key).is_some();
    if let Some(detail) = ui.detail.as_mut().filter(|detail| detail.key == state.key) {
        detail.failing = failing;
        detail.leaving = leaving;
        detail.scales = scales;
        detail.waits = waits;
        detail.gone = gone;
        detail.scanned = scanned(view);
    }
}

/// Whether the cluster has the reports of a scanner: a workload has its tab "Scans".
fn scanned(view: &View) -> bool {
    ScanTools::of(&view.frame.kinds).any()
}

/// The tabs of the object: Overview, Why (only while it fails, with its red dot), what an
/// Application deploys and deployed, Events (each with its count), Logs, Files, YAML.
fn tab_bar(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let catalog = view.catalog();
    let dot = why_failing(view, detail);
    let explained = explained(view);
    let drawn = drawn_tab(state, explained);
    let dot_label = catalog.text(dkeys::WHY_FAILING);
    let events = detail.map_or(0, |detail| detail.events.len());
    // As [`note_failing`] notes it.
    let state = &DetailUi {
        scanned: scanned(view),
        ..state.clone()
    };
    let tabs: Vec<Element> = state
        .tabs_when(dot, explained)
        .into_iter()
        .map(|tab| {
            let label = catalog.detail_tab(tab);
            let selected = tab == drawn;
            let items = match tab {
                DetailTab::Events => events,
                _ => detail
                    .and_then(|detail| super::argo_tabs::count(view, detail, tab))
                    .unwrap_or(0),
            };
            let count = (items > 0).then(|| catalog.count(items as u64));
            let show_dot = tab == DetailTab::Why && dot;
            tab_button(
                view,
                tab,
                label,
                selected,
                count,
                show_dot.then(|| dot_label.clone()),
            )
        })
        .collect();
    rsx! {
        div { class: "utabs", role: "tablist", {tabs.into_iter()} }
    }
}

/// One tab, with the count of its items or the red dot of a failing cause.
fn tab_button(
    view: &View,
    tab: DetailTab,
    label: String,
    selected: bool,
    count: Option<String>,
    dot: Option<String>,
) -> Element {
    let click_view = view.clone();
    let class = if selected { "utab on" } else { "utab" };
    let aria = if selected { "true" } else { "false" };
    let id = format!("{tab:?}");
    rsx! {
        button {
            key: "{id}",
            class: class,
            r#type: "button",
            role: "tab",
            "aria-selected": aria,
            onclick: move |_| {
                click_view
                    .update(move |ui| {
                        let table = ui.active_table();
                        let mut effects = select_tab(ui, table, tab);
                        ui.focus = Region::Detail;
                        effects.push(Effect::Focus(FocusTarget::Detail));
                        effects
                    })
            },
            "{label}"
            if let Some(dot) = dot {
                i { class: "wdot", role: "img", "aria-label": "{dot}", title: "{dot}" }
            }
            if let Some(count) = count {
                span { class: "c", "{count}" }
            }
        }
    }
}

/// The change of a release being prepared, in the place of its Overview.
fn shown_change(state: &DetailUi) -> Option<&crate::release_changes::ChangeUi> {
    let change = state.release.change.as_ref();
    change.filter(|_| state.tab == DetailTab::Overview)
}

/// The content of the tab shown.
fn tab_body(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    if let Some(change) = shown_change(state) {
        return super::release_changes::page(view, state, change, detail);
    }
    let explained = explained(view);
    match drawn_tab(state, explained) {
        DetailTab::Overview => match detail {
            Some(detail) => overview_tab(view, detail),
            None => rsx! {},
        },
        DetailTab::Events => match detail {
            Some(detail) => events_tab(view, detail),
            None => rsx! {},
        },
        // An object that is being deleted, a workload whose scale-up is followed, a Pod that waits
        // for room, an Application or a Certificate: the shared "Why?" from its detail (nothing
        // asked for).
        DetailTab::Why if explained || super::why::has_summary_why(&state.key) => {
            super::why::tab(view)
        }
        // A Pod or an ExternalSecret: its chain, once asked for. No other kind has the
        // tab (its relations are in "Related").
        DetailTab::Why if !DetailTab::has_why(state.key.kind) => rsx! {},
        DetailTab::Why if !why_requested(&view.ui) => why_prompt(view),
        DetailTab::Why => super::why::tab(view),
        DetailTab::Yaml => yaml_tab(view, state),
        DetailTab::Logs => super::logs_tab::render(view, state, detail),
        DetailTab::Files => super::files_tab::render(view, state, detail),
        DetailTab::Scans => super::scans_tab::tab(view),
        DetailTab::Resources => match detail {
            Some(detail) => super::argo_tabs::resources(view, state, detail),
            None => rsx! {},
        },
        DetailTab::History => match detail {
            Some(detail) => super::argo_tabs::history(view, state, detail),
            None => rsx! {},
        },
        DetailTab::Analyses => match detail {
            Some(detail) => super::argo_rollout::analyses(view, state, detail),
            None => rsx! {},
        },
        DetailTab::Applications => match detail {
            Some(detail) => super::application_set::applications(view, state, detail),
            None => rsx! {},
        },
    }
}

/// The Why tab reached with the arrows before its chain was asked for: "See the chain
/// `w`" asks for it (the request widens the Secret/ConfigMap watches: never without
/// the user).
fn why_prompt(view: &View) -> Element {
    let label = view.catalog().text(dkeys::SEE_CHAIN);
    let ask_view = view.clone();
    rsx! {
        div { class: "why-ask",
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| {
                    ask_view
                        .update(|ui| {
                            let table = ui.active_table();
                            let mut effects = request_why(ui, table);
                            effects.push(Effect::Focus(FocusTarget::Detail));
                            effects
                        })
                },
                "{label}"
                span { class: "kbd", "w" }
            }
        }
    }
}

// ------------------------------------------------------------------ Overview

/// A titled section with its rule, and an optional link at its right.
pub(super) fn section(title: String, link: Option<Element>, body: Element) -> Element {
    rsx! {
        div { class: "osec",
            div { class: "sec",
                span { role: "heading", "aria-level": "3", "{title}" }
                i { class: "ln" }
                if let Some(link) = link {
                    {link}
                }
            }
            {body}
        }
    }
}

/// One line of a key-value list.
struct Field {
    label: String,
    value: String,
    mono: bool,
}

impl Field {
    fn plain(label: String, value: String) -> Field {
        Field {
            label,
            value,
            mono: false,
        }
    }

    fn mono(label: String, value: String) -> Field {
        Field {
            label,
            value,
            mono: true,
        }
    }
}

/// A key-value list.
fn fields(list: Vec<Field>) -> Element {
    rsx! {
        dl { class: "okv",
            for (index , field) in list.into_iter().enumerate() {
                div { key: "{index}", class: "okv-row",
                    dt { title: "{field.label}", "{field.label}" }
                    dd { class: if field.mono { "mono" } else { "" }, "{field.value}" }
                }
            }
        }
    }
}

/// The "Overview" tab: the sentence of the cause, then the charts that lead; under them
/// what the kind has on the left, and the related objects, the properties and the labels on
/// the right.
fn overview_tab(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    if detail.presence == DetailPresence::NotFound {
        let text = catalog.text(keys::DETAIL_NOT_FOUND);
        return rsx! {
            div { class: "detail-state", role: "status", "{text}" }
        };
    }
    let key = &detail.key;
    if kd_api::helm::is_release(key.kind) {
        return super::helm::overview(view, detail);
    }
    if let Some(rule) = super::compliance::overview(view, detail) {
        return rule;
    }
    let banner = has_chain(key)
        .then(|| super::cause::banner(view, key))
        .or_else(|| super::argo_rollout::banner(view, detail))
        .or_else(|| super::application_set::banner(view, detail));
    let subject = match &detail.summary {
        DetailSummary::Pod(_) => Some(Subject::Pod(key)),
        DetailSummary::Resource(summary) => {
            Subject::of(key, &summary.kind_name, &summary.api_version)
        }
        _ => None,
    };
    let lead = subject.map(|subject| super::usage::section(view, subject));
    let main = match &detail.summary {
        DetailSummary::Empty => {
            let text = catalog.text(keys::DETAIL_NOT_FOUND);
            rsx! {
                div { class: "detail-state", role: "status", "{text}" }
            }
        }
        DetailSummary::Pod(pod) => rsx! {
            {containers_part(view, key, pod)}
            {conditions_part(view, &pod.conditions)}
        },
        DetailSummary::ExternalSecret(summary) => rsx! {
            {external_secret_part(view, summary)}
            {conditions_part(view, &summary.conditions)}
        },
        DetailSummary::Store(store) => rsx! {
            {store_part(view, store)}
            {conditions_part(view, &store.conditions)}
        },
        DetailSummary::Keys(keys_summary) => keys_part(view, key, keys_summary),
        DetailSummary::Other => rsx! {},
        // How full its volume is, for a claim, beside the Pods that mount it; then the key fields
        // of its kind, the part of its group, its conditions.
        DetailSummary::Resource(summary) => rsx! {
            if key.kind == kd_api::Kind::Resource(crate::volume_usage::claims()) {
                {super::volume_usage::section(view, key)}
            }
            div { class: "osec ogeneric", {super::kinds::summary(view, summary)} }
        },
    };
    // The steps and the versions of a Rollout, the Applications of an ApplicationSet.
    let own = super::argo_rollout::main_sections(view, detail)
        .or_else(|| super::application_set::main_section(view, detail));
    let own_side = super::argo_rollout::side_section(view, detail)
        .or_else(|| super::application_set::side_section(view, detail));
    // The last versions of an Application.
    let versions = super::argo_tabs::versions_section(view, detail);
    let events = latest_events(view, detail);
    let one_column = !two_columns(view);
    let before = super::incident::detail_links(view, detail);
    let rights = super::access::rights_link(view, &detail.key);
    rsx! {
        if let Some(banner) = banner {
            {banner}
        }
        if let Some(before) = before {
            {before}
        }
        if let Some(rights) = rights {
            {rights}
        }
        if let Some(lead) = lead {
            {lead}
        }
        div { class: if one_column { "ov one" } else { "ov" },
            div { class: "ov-main",
                {own}
                {main}
                {events}
            }
            div { class: "ov-side",
                {own_side}
                if let Some(versions) = versions {
                    {versions}
                }
                {related_part(view, detail)}
                {properties_part(view, detail)}
                {labels_part(view, &detail.metadata)}
            }
        }
    }
}

/// The state of a container, its reason ("waiting", "CreateContainerConfigError"), the
/// message of its state and its tone.
struct ContainerState {
    state: String,
    reason: Option<String>,
    message: Option<String>,
    tone: StatusTone,
}

/// The state of `container`.
fn container_state(view: &View, container: &ContainerView) -> ContainerState {
    let catalog = view.catalog();
    let state = catalog.text(kd_api::catalog::container_state_key(&container.state));
    let safe = |text: &str| display_safe(text).into_owned();
    match &container.state {
        ContainerStateView::Waiting { reason, message } => ContainerState {
            state,
            reason: reason.as_deref().map(safe),
            message: message.clone(),
            tone: if container.restart_count > 0 {
                StatusTone::Critical
            } else {
                StatusTone::Warning
            },
        },
        ContainerStateView::Running => ContainerState {
            state,
            reason: None,
            message: None,
            // The kubelet never says a debug container is ready.
            tone: if container.ready || container.role == ContainerRole::Ephemeral {
                StatusTone::Good
            } else {
                StatusTone::Warning
            },
        },
        ContainerStateView::Terminated {
            reason, exit_code, ..
        } => ContainerState {
            state,
            reason: Some(match reason {
                Some(reason) => format!("{} ({exit_code})", safe(reason)),
                None => format!("({exit_code})"),
            }),
            message: None,
            // A debug container ends as its shell is closed, whatever its code.
            tone: if *exit_code == 0 || container.role == ContainerRole::Ephemeral {
                StatusTone::Done
            } else {
                StatusTone::Critical
            },
        },
        ContainerStateView::Unknown => ContainerState {
            state,
            reason: None,
            message: None,
            tone: StatusTone::Done,
        },
    }
}

/// "Containers": each container of the Pod with its image, its state at the right in
/// its tone, its last termination, its ports (each with "Rediriger…", [`super::ports`]),
/// and the raw message of its state with the names of the objects the app holds as
/// links.
fn containers_part(view: &View, pod_key: &ObjectKey, pod: &PodSummary) -> Element {
    let catalog = view.catalog();
    let items: Vec<Element> = pod
        .containers
        .iter()
        .map(|container| container_element(view, pod_key, container))
        .collect();
    section(
        catalog.text(keys::DETAIL_CONTAINERS),
        None,
        rsx! {
            div { class: "ctrs", {items.into_iter()} }
        },
    )
}

/// One container.
fn container_element(view: &View, pod: &ObjectKey, container: &ContainerView) -> Element {
    let catalog = view.catalog();
    let name = display_safe(&container.name).into_owned();
    let role = (container.role != ContainerRole::Regular)
        .then(|| catalog.text(kd_api::catalog::container_role_key(container.role)));
    let image = container
        .image
        .as_deref()
        .map(|image| display_safe(image).into_owned());
    let ContainerState {
        state,
        reason,
        message,
        tone,
    } = container_state(view, container);
    let restarts = (container.restart_count > 0).then(|| {
        catalog.text_count(
            keys::DETAIL_RESTARTS,
            u64::from(container.restart_count),
            &[],
        )
    });
    let last = container.last_terminated.as_ref().map(|last| {
        let reason = display_safe(last.reason.as_deref().unwrap_or_default()).into_owned();
        let code = last.exit_code.to_string();
        match last.finished_at {
            Some(at) => catalog.text_with(
                keys::DETAIL_LAST_TERMINATED,
                &[
                    ("reason", &reason),
                    ("exit_code", &code),
                    ("time", &catalog.date_time(at, view.frame.now)),
                ],
            ),
            None => catalog.text_with(
                keys::DETAIL_LAST_TERMINATED_UNDATED,
                &[("reason", &reason), ("exit_code", &code)],
            ),
        }
    });
    let message = message.map(|message| display_safe(&message).into_owned());
    let dot = tone.code();
    let tone = tone.css_class();
    // Its ports, each with its own forward of the Pod.
    let ports =
        (!container.ports.is_empty()).then(|| super::ports::rows(view, pod, &container.ports));
    let usage = super::usage::container(view, pod, &container.name, &container.meters);
    rsx! {
        div { key: "{name}", class: "ctr",
            div { class: "top",
                i { class: "d0 {dot}", "aria-hidden": "true" }
                span { class: "nm", "{name}" }
                if let Some(role) = role {
                    span { class: "tag start", "{role}" }
                }
                if let Some(image) = image {
                    span { class: "mono img", title: "{image}", "{image}" }
                }
                span { class: "{tone} cst",
                    span { "{state}" }
                    if let Some(reason) = reason {
                        span { class: "sep", "·" }
                        span { "{reason}" }
                    }
                }
                if let Some(restarts) = restarts {
                    span { class: "rs", "{restarts}" }
                }
            }
            if let Some(last) = last {
                p { class: "ct-last", "{last}" }
            }
            if let Some(usage) = usage {
                {usage}
            }
            if let Some(ports) = ports {
                {ports}
            }
            if let Some(message) = message {
                {super::badges::linked_message(view, pod, &message)}
            }
        }
    }
}

/// The tooltip of a condition: its whole type, which its column may cut, then its message.
pub(super) fn condition_title(kind: &str, message: Option<&str>) -> String {
    match message {
        Some(message) => format!("{kind}\n{message}"),
        None => kind.to_string(),
    }
}

/// "Conditions": the type after its dot, the state, the reason, the time; the message of a
/// condition that is not in its good state under it (only in its tooltip otherwise).
fn conditions_part(view: &View, list: &[ConditionView]) -> Element {
    let catalog = view.catalog();
    let title = catalog.text(keys::DETAIL_CONDITIONS);
    if list.is_empty() {
        let text = catalog.text(keys::DETAIL_NO_CONDITIONS);
        return section(
            title,
            None,
            rsx! {
                p { class: "muted", "{text}" }
            },
        );
    }
    let rows: Vec<Element> = list
        .iter()
        .enumerate()
        .map(|(index, condition)| {
            let kind = display_safe(&condition.condition_type).into_owned();
            let tone = tone_of(condition);
            let status = catalog.text(kd_api::catalog::condition_state_key(&condition.status));
            let reason = condition
                .reason
                .as_deref()
                .map_or_else(String::new, |reason| display_safe(reason).into_owned());
            let message = condition
                .message
                .as_deref()
                .map(|message| display_safe(message).into_owned());
            let whole = condition_title(&kind, message.as_deref());
            let shown_message = message.filter(|_| tone != StatusTone::Good);
            let tone = tone.code();
            let at = condition
                .last_transition_at
                .map_or_else(String::new, |at| catalog.date_time(at, view.frame.now));
            rsx! {
                div {
                    key: "{index}",
                    class: "cond",
                    title: "{whole}",
                    span { class: "ct", i { class: "d0 {tone}", "aria-hidden": "true" } "{kind}" }
                    span { class: "cs", "{status}" }
                    span { class: "rs", "{reason}" }
                    span { class: "at", "{at}" }
                    if let Some(message) = shown_message {
                        span { class: "cmsg", "{message}" }
                    }
                }
            }
        })
        .collect();
    section(
        title,
        None,
        rsx! {
            div { class: "conds", {rows.into_iter()} }
        },
    )
}

/// The key fields of an ExternalSecret ("Sync"): its store, the Secret it writes, the
/// refresh interval and the last sync, then the keys it writes.
fn external_secret_part(view: &View, summary: &ExternalSecretSummary) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let store = match &summary.store {
        Some(store) => Field::mono(
            catalog.text(keys::DETAIL_STORE),
            format!(
                "{} {}",
                display_safe(&store.kind),
                display_safe(&store.name)
            ),
        ),
        None => Field::plain(
            catalog.text(keys::DETAIL_STORE),
            catalog.text(keys::DETAIL_NO_MAIN_STORE),
        ),
    };
    let interval = match summary.refresh_interval_ms {
        Some(millis) => catalog.text_with(
            keys::DETAIL_REFRESH_EVERY,
            &[("duration", &format::chosen_duration(millis))],
        ),
        None => catalog.text(keys::DETAIL_NO_PERIODIC_REFRESH),
    };
    let last_sync = summary.refresh_time.map_or_else(
        || catalog.text(keys::TABLE_NEVER),
        |at| format!("{} · {}", catalog.date_time(at, now), catalog.age(at, now)),
    );
    let mut notes = Vec::new();
    if summary.has_data_from {
        notes.push(catalog.text(keys::DETAIL_DATA_FROM));
    }
    if summary.has_template {
        notes.push(catalog.text(keys::DETAIL_TEMPLATE));
    }
    let data_keys: Vec<String> = summary
        .data_keys
        .iter()
        .map(|key| display_safe(key).into_owned())
        .collect();
    rsx! {
        {
            section(
                catalog.text(dkeys::SYNC),
                None,
                fields(
                    vec![
                        store,
                        Field::mono(
                            catalog.text(keys::DETAIL_TARGET_SECRET),
                            display_safe(&summary.target_secret).into_owned(),
                        ),
                        Field::plain(catalog.text(keys::DETAIL_REFRESH_INTERVAL), interval),
                        Field::plain(catalog.text(keys::DETAIL_LAST_SYNC), last_sync),
                    ],
                ),
            )
        }
        {
            section(
                catalog.text(keys::DETAIL_DATA_KEYS),
                None,
                rsx! {
                    {chips(data_keys, catalog.text(keys::DETAIL_KEYS_NONE))}
                    for (index , note) in notes.into_iter().enumerate() {
                        p { key: "{index}", class: "muted", "{note}" }
                    }
                },
            )
        }
    }
}

/// The key fields of a store: its provider.
fn store_part(view: &View, summary: &StoreSummary) -> Element {
    let catalog = view.catalog();
    let provider = summary.provider.as_deref().map_or_else(
        || catalog.text(keys::TABLE_CELL_EMPTY),
        |provider| display_safe(provider).into_owned(),
    );
    section(
        catalog.text(dkeys::SYNC),
        None,
        fields(vec![Field::mono(
            catalog.text(keys::DETAIL_PROVIDER),
            provider,
        )]),
    )
}

/// The keys of a Secret or a ConfigMap. A Secret has "Afficher les valeurs" in the
/// heading, whether its keys are known or not ([`super::secret_values::values_part`]);
/// a ConfigMap shows its key names only.
fn keys_part(view: &View, object: &ObjectKey, summary: &KeysSummary) -> Element {
    if object.kind == Kind::Secret {
        return super::secret_values::values_part(view, object, &summary.keys);
    }
    let catalog = view.catalog();
    let body = match &summary.keys {
        KeyList::Known(names) => chips(
            names
                .iter()
                .map(|name| display_safe(name).into_owned())
                .collect(),
            catalog.text(keys::DETAIL_KEYS_NONE),
        ),
        KeyList::Unknown => {
            let text = catalog.text(keys::DETAIL_KEYS_UNKNOWN);
            rsx! {
                p { class: "muted", "{text}" }
            }
        }
    };
    section(catalog.text(keys::DETAIL_KEYS), None, body)
}

/// Names drawn as mono chips, or `empty` without any.
fn chips(names: Vec<String>, empty: String) -> Element {
    if names.is_empty() {
        return rsx! {
            p { class: "muted", "{empty}" }
        };
    }
    rsx! {
        ul { class: "lbls",
            for (index , name) in names.into_iter().enumerate() {
                li { key: "{index}", class: "lbl", title: "{name}", "{name}" }
            }
        }
    }
}

/// "Latest events": the three newest, "All n" opening the Events tab.
fn latest_events(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    if detail.events.is_empty() {
        return rsx! {};
    }
    let total = detail.events.len();
    let all = catalog.text_with(
        dkeys::ALL_EVENTS,
        &[("count", &catalog.count(total as u64))],
    );
    let all_view = view.clone();
    let link = rsx! {
        button {
            class: "lnk",
            r#type: "button",
            onclick: move |_| {
                all_view
                    .update(|ui| {
                        let table = ui.active_table();
                        let mut effects = select_tab(ui, table, DetailTab::Events);
                        effects.push(Effect::Focus(FocusTarget::Detail));
                        effects
                    })
            },
            "{all}"
        }
    };
    let shown = &detail.events[..detail.events.len().min(LATEST_EVENTS)];
    let count_width = event_count_width(view, shown);
    let rows: Vec<Element> = shown
        .iter()
        .enumerate()
        .map(|(index, event)| event_row(view, &detail.key, index, event, count_width))
        .collect();
    section(
        catalog.text(dkeys::LATEST_EVENTS),
        Some(link),
        rsx! {
            div { class: "evs", {rows.into_iter()} }
        },
    )
}

/// "×12" of an Event that happened more than once ("12 fois", "12-mal"), else nothing.
fn event_count(view: &View, event: &DetailEvent) -> String {
    if event.count > 1 {
        view.catalog()
            .text_count(keys::DETAIL_EVENT_COUNT, u64::from(event.count), &[])
    } else {
        String::new()
    }
}

/// The width of the count column of a list of Events, in px: its widest count in the
/// language shown (12.5 px), at least 40 px, so that every row of the list keeps the
/// same columns.
fn event_count_width(view: &View, events: &[DetailEvent]) -> f64 {
    events
        .iter()
        .map(|event| ui_text_width(&event_count(view, event), 12.5, Weight::Regular) + 2.0)
        .fold(40.0, f64::max)
        .ceil()
}

/// One Event: a warning icon for a Warning, the reason, the message with the names of
/// the objects the app holds as links, ×count, the age.
fn event_row(
    view: &View,
    owner: &ObjectKey,
    index: usize,
    event: &DetailEvent,
    count_width: f64,
) -> Element {
    let catalog = view.catalog();
    let warning = event.event_type == DetailEventType::Warning;
    let kind = match kd_api::catalog::event_type_key(&event.event_type) {
        Some(key) => catalog.text(key),
        None => match &event.event_type {
            DetailEventType::Other(other) => display_safe(other).into_owned(),
            _ => String::new(),
        },
    };
    let reason = event
        .reason
        .as_deref()
        .map_or_else(String::new, |reason| display_safe(reason).into_owned());
    let message = event
        .message
        .as_deref()
        .map(|message| display_safe(message).into_owned());
    let message_title = message.clone();
    let count = event_count(view, event);
    let at = event.last_at.or(event.first_at);
    let age = at.map_or_else(String::new, |at| catalog.age(at, view.frame.now));
    let when = at.map_or_else(String::new, |at| catalog.date_time(at, view.frame.now));
    rsx! {
        div { key: "{index}", class: if warning { "ev warning" } else { "ev" },
            span { class: "ic", title: "{kind}", "aria-label": "{kind}",
                if warning {
                    {icons::alert_triangle(14)}
                } else {
                    {icons::check_circle(14)}
                }
            }
            span { class: "rsn", title: "{reason}", "{reason}" }
            // The whole message in its tooltip (Latest events keeps one line; the Events
            // tab wraps it).
            span { class: "em", title: message_title,
                if let Some(message) = message {
                    {super::badges::linked_message(view, owner, &message)}
                }
            }
            span { class: "cnt", width: "{count_width}px", "{count}" }
            span { class: "age", title: "{when}", "{age}" }
        }
    }
}

/// One related object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedLine {
    /// The kind, as the cluster writes it.
    pub kind: String,
    /// The name (`ns/name` for an object of another namespace).
    pub name: String,
    /// The key that opens its detail, when the app knows its kind.
    pub key: Option<ObjectKey>,
    /// How a relation of a generic kind is related ("Propriétaire", "Enfant", or the
    /// finer label of its group), in the tooltip of its kind.
    pub relation: Option<String>,
}

/// The kind of the name `kind_name` (`Pod`, `ReplicaSet`): a kind of the core, or a kind
/// of the generic browser the cluster serves.
fn kind_named(view: &View, kind_name: &str) -> Option<(Kind, bool)> {
    [
        Kind::Pod,
        Kind::Secret,
        Kind::ConfigMap,
        Kind::ExternalSecret,
        Kind::SecretStore,
        Kind::ClusterSecretStore,
    ]
    .into_iter()
    .find(|kind| kind.as_str() == kind_name)
    .map(|kind| (kind, kind != Kind::ClusterSecretStore))
    .or_else(|| {
        view.frame
            .kinds
            .kinds
            .iter()
            .find(|kind| kind.name == kind_name)
            .map(|kind| (kind.kind, kind.namespaced))
    })
}

/// A related line of `kind_name` named `name` in `namespace` (dropped for a
/// cluster-scoped kind); its key when the app knows its kind.
fn related(view: &View, kind_name: &str, namespace: Option<&str>, name: &str) -> RelatedLine {
    let key = kind_named(view, kind_name).map(|(kind, namespaced)| match namespace {
        Some(namespace) if namespaced => ObjectKey::namespaced(kind, namespace, name),
        _ => ObjectKey::cluster(kind, name),
    });
    RelatedLine {
        kind: display_safe(kind_name).into_owned(),
        name: display_safe(name).into_owned(),
        key,
        relation: None,
    }
}

/// The related objects of a detail, from what the detail already holds: for a Pod its
/// owner (and the Deployment above a ReplicaSet when the index holds it), the Secrets
/// and ConfigMaps it references with the ExternalSecret that writes such a Secret, its
/// ServiceAccount and its Node; for an ExternalSecret its store, its Secret and the Pods
/// that use that Secret; for a store the ExternalSecrets that read from it; for a kind of the
/// generic browser its relations; for any other kind its owner. The second value counts the
/// objects left out.
pub fn related_lines(view: &View, detail: &DetailView) -> (Vec<RelatedLine>, u64) {
    let namespace = detail.key.namespace.as_deref();
    let mut lines = Vec::new();
    let mut more = 0;
    let owner = detail.metadata.owner.as_ref();
    match &detail.summary {
        DetailSummary::Pod(pod) => {
            if let Some(owner) = owner {
                lines.push(related(view, &owner.kind, namespace, &owner.name));
                if owner.kind == "ReplicaSet"
                    && let Some(deployment) = deployment_of(view, detail, &owner.name)
                {
                    lines.push(deployment);
                }
            }
            for reference in &pod.references {
                lines.push(related(
                    view,
                    reference.kind.as_str(),
                    namespace,
                    &reference.name,
                ));
                if let Some(producer) = &reference.produced_by {
                    lines.push(related(
                        view,
                        Kind::ExternalSecret.as_str(),
                        namespace,
                        producer,
                    ));
                }
            }
            if let Some(account) = &pod.service_account {
                lines.push(related(view, "ServiceAccount", namespace, account));
            }
            if let Some(node) = &pod.node {
                lines.push(related(view, "Node", None, node));
            }
        }
        DetailSummary::ExternalSecret(summary) => {
            if let Some(store) = &summary.store {
                lines.push(related(view, &store.kind, namespace, &store.name));
            }
            if !summary.target_secret.is_empty() {
                lines.push(related(
                    view,
                    Kind::Secret.as_str(),
                    namespace,
                    &summary.target_secret,
                ));
            }
            for pod in &summary.consumers {
                lines.push(related(view, Kind::Pod.as_str(), namespace, pod));
            }
            more +=
                u64::from(summary.consumer_count).saturating_sub(summary.consumers.len() as u64);
        }
        DetailSummary::Resource(summary) => {
            // Owners, children and the relations of its group, as the core lists them.
            for object in &summary.relations {
                let name = match &object.namespace {
                    Some(other) if Some(other.as_str()) != namespace => {
                        format!("{}/{}", display_safe(other), display_safe(&object.name))
                    }
                    _ => display_safe(&object.name).into_owned(),
                };
                let relation = match &object.label {
                    Some(label) => view.catalog().text(label),
                    None => view.catalog().text(match object.relation {
                        RelationKind::Owner => kind_keys::RELATION_OWNER,
                        RelationKind::Child => kind_keys::RELATION_CHILD,
                        RelationKind::Related => kind_keys::RELATION_RELATED,
                    }),
                };
                lines.push(RelatedLine {
                    kind: display_safe(&object.kind_name).into_owned(),
                    name,
                    key: object.key.clone(),
                    relation: Some(relation),
                });
            }
        }
        summary => {
            if let Some(owner) = owner {
                lines.push(related(view, &owner.kind, namespace, &owner.name));
            }
            if let DetailSummary::Store(store) = summary {
                lines.extend(
                    store
                        .readers
                        .iter()
                        .map(|reader| reader_line(reader, namespace)),
                );
                more += u64::from(store.reader_count).saturating_sub(store.readers.len() as u64);
            }
        }
    }
    if lines.len() > RELATED_SHOWN {
        more += (lines.len() - RELATED_SHOWN) as u64;
        lines.truncate(RELATED_SHOWN);
    }
    (lines, more)
}

/// The line of the ExternalSecret `reader` of a store, which is in `namespace`.
fn reader_line(reader: &ObjectKey, namespace: Option<&str>) -> RelatedLine {
    let name = match reader.namespace.as_deref() {
        Some(other) if Some(other) != namespace => format!("{other}/{}", reader.name),
        _ => reader.name.clone(),
    };
    RelatedLine {
        kind: reader.kind.as_str().to_string(),
        name: display_safe(&name).into_owned(),
        key: Some(reader.clone()),
        relation: None,
    }
}

/// The Deployment above the ReplicaSet `replica_set` of a Pod, when the index of what
/// the host holds has it: the name of a ReplicaSet of a Deployment is the name of the
/// Deployment and the `pod-template-hash` of its Pods.
fn deployment_of(view: &View, detail: &DetailView, replica_set: &str) -> Option<RelatedLine> {
    let hash = detail
        .metadata
        .labels
        .iter()
        .find(|(key, _)| key == "pod-template-hash")
        .map(|(_, value)| value.as_str())?;
    let name = replica_set.strip_suffix(hash)?.strip_suffix('-')?;
    let line = related(view, "Deployment", detail.key.namespace.as_deref(), name);
    let key = line.key.as_ref()?;
    let index = view.app.source.palette();
    index
        .entries
        .iter()
        .any(|entry| &entry.key == key)
        .then_some(line)
}

/// The state of each related object, from what the app holds: its node in the chain the
/// app holds for the detail (its label and tone), else its entry in the index of the
/// host (its state and the tone of its severity). One walk of the index for all of
/// them.
fn related_states(view: &View, lines: &[RelatedLine]) -> Vec<Option<(String, StatusTone)>> {
    let catalog = view.catalog();
    let now = view.frame.now;
    let chain = known_detail_chain(view);
    let mut states: Vec<Option<(String, StatusTone)>> = lines
        .iter()
        .map(|line| {
            let key = line.key.as_ref()?;
            let document = chain?;
            let found = document.nodes.iter().find(|node| &node.object == key)?;
            let tone = match crate::chain::node_tone(document, found) {
                crate::chain::Tone::Critical => StatusTone::Critical,
                crate::chain::Tone::Warning | crate::chain::Tone::Probable => StatusTone::Warning,
                crate::chain::Tone::Good => StatusTone::Good,
                crate::chain::Tone::Neutral => StatusTone::Done,
            };
            let label = display_safe(&catalog.node_label(found, now)).into_owned();
            (!label.is_empty()).then_some((label, tone))
        })
        .collect();
    if states.iter().all(Option::is_some) {
        return states;
    }
    let index = view.app.source.palette();
    let mut left = states.iter().filter(|state| state.is_none()).count();
    for entry in &index.entries {
        if left == 0 {
            break;
        }
        for (line, state) in lines.iter().zip(states.iter_mut()) {
            if state.is_none() && line.key.as_ref() == Some(&entry.key) {
                left -= 1;
                if !entry.state.is_empty() {
                    let tone = match entry.severity {
                        Severity::Failing => StatusTone::Critical,
                        Severity::Warning => StatusTone::Warning,
                        Severity::Progressing => StatusTone::Progress,
                        Severity::Healthy => StatusTone::Good,
                        Severity::Unknown => StatusTone::Done,
                    };
                    *state = Some((super::why::state_word(catalog, &entry.state), tone));
                }
            }
        }
    }
    states
}

/// How a related line is drawn: its name (cut in its middle when it must be) and
/// whether its state goes under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedFit {
    /// The name as drawn.
    pub name: String,
    /// The state is drawn on a second line, under the name, at the right.
    pub state_below: bool,
}

/// Fits a related line in `room` pixels (the column less its kind and the gap after
/// it): the name and the state stay on one line when they fit; else the name is cut in its
/// middle (in `ns/name` the name first, and the `/` stays) down to [`RELATED_NAME_FLOOR`]; else
/// the state goes under the name, whole, and the name keeps the line.
pub fn fit_related(room: f64, name: &str, state: Option<&str>) -> RelatedFit {
    let name_width = crate::table::name_width(name) + 1.0;
    let cut = |width: f64| {
        crate::issues::cut_object(
            name,
            width - 1.0,
            // The pixel that a width has more is counted once for the two parts.
            |text| crate::table::name_width(text) - 1.0,
            |text, room| {
                middle_fit(text, room, crate::table::CELL_FONT_SIZE, Face::Strong).into_owned()
            },
        )
    };
    let Some(state) = state else {
        return RelatedFit {
            name: if name_width <= room {
                name.to_string()
            } else {
                cut(room)
            },
            state_below: false,
        };
    };
    let state_width = crate::table::status_width(state) + 1.0;
    let left = room - RELATED_GAP - state_width;
    if name_width <= left {
        return RelatedFit {
            name: name.to_string(),
            state_below: false,
        };
    }
    if left >= RELATED_NAME_FLOOR.min(name_width) {
        return RelatedFit {
            name: cut(left),
            state_below: false,
        };
    }
    RelatedFit {
        name: if name_width <= room {
            name.to_string()
        } else {
            cut(room)
        },
        state_below: true,
    }
}

/// Whether the Overview has two columns: from [`TWO_COLUMNS_FROM`], one below.
pub(super) fn two_columns(view: &View) -> bool {
    page_width(view) >= TWO_COLUMNS_FROM
}

/// The narrowest page with two columns: the left one keeps about 500 px.
const TWO_COLUMNS_FROM: f64 = 900.0;

/// The width of the main panel, which a detail fills.
pub(super) fn page_width(view: &View) -> f64 {
    f64::from(layout::main_panel_width(
        view.ui.window.width as f32,
        crate::frame::sidebar_width(&view.ui),
    ))
}

/// The width of the column of Related: the right column of the Overview, or in one column
/// the whole page less the paddings of its body (`.detail-body`, app.css).
fn related_column_width(view: &View) -> f64 {
    if two_columns(view) {
        f64::from(layout::DETAIL_SIDE_WIDTH)
    } else {
        page_width(view) - 52.0
    }
}

/// "Related": one line per object, its kind, its name as a link that opens its detail
/// (the history of ⌘[ comes back here), its state at the right in its tone (under the
/// name when both do not fit on one line). The kind column is as wide as the longest
/// kind shown.
fn related_part(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    let (lines, more) = related_lines(view, detail);
    let states = related_states(view, &lines);
    // Who may talk to it closes the list (rule E10).
    let network = super::talk::related_kind(view, &detail.key);
    let none = lines.is_empty().then(|| catalog.text(dkeys::RELATED_NONE));
    let body = if lines.is_empty() && network.is_none() {
        rsx! {}
    } else {
        let more = (more > 0).then(|| catalog.text_count(dkeys::RELATED_MORE, more, &[]));
        let kind_width = lines
            .iter()
            .map(|line| line.kind.as_str())
            .chain(network.as_deref())
            .map(|kind| crate::table::cell_width(kind) + 1.0)
            .fold(0.0, f64::max)
            .min(RELATED_KIND_MAX)
            .ceil();
        let room = related_column_width(view) - kind_width - RELATED_GAP;
        let rows: Vec<Element> = lines
            .into_iter()
            .zip(states)
            .enumerate()
            .map(|(index, (line, state))| related_row(view, index, line, state, kind_width, room))
            .collect();
        rsx! {
            div { class: "rels",
                {rows.into_iter()}
                if let Some(more) = more {
                    p { class: "rel-more", "{more}" }
                }
                if let Some(network) = network {
                    {super::talk::related_link(view, &detail.key, &network, kind_width)}
                }
            }
        }
    };
    let body = rsx! {
        if let Some(none) = none {
            p { class: "muted", "{none}" }
        }
        {body}
    };
    section(catalog.text(dkeys::RELATED), None, body)
}

/// One related line, fitted in `room` pixels ([`fit_related`]).
fn related_row(
    view: &View,
    index: usize,
    line: RelatedLine,
    state: Option<(String, StatusTone)>,
    kind_width: f64,
    room: f64,
) -> Element {
    let catalog = view.catalog();
    let id = format!("{index}-{}-{}", line.kind, line.name);
    let open_view = view.clone();
    let title = catalog.text_with(
        dkeys::LINK_TITLE,
        &[("object", &format!("{} {}", line.kind, line.name))],
    );
    let (state_text, tone) = match state {
        Some((text, tone)) => (Some(text), tone.css_class()),
        None => (None, ""),
    };
    // The name is the link: its distinctive end is kept when it is cut, and the state
    // goes under it rather than being cut.
    // What a ServiceAccount can do is one click away, in the place of a state it never has.
    let (rights_text, rights) = match &line.key {
        Some(key) if state_text.is_none() => super::access::related_rights(view, key).unzip(),
        _ => (None, None),
    };
    let fit = fit_related(
        room,
        &line.name,
        state_text.as_deref().or(rights_text.as_deref()),
    );
    let shown = fit.name;
    let class = if fit.state_below { "rel two" } else { "rel" };
    // The kind is whole in its tooltip, with how it is related (a generic kind).
    let kind_title = match &line.relation {
        Some(relation) => format!("{} · {relation}", line.kind),
        None => line.kind.clone(),
    };
    // The name starts after the kind, and so does the state when it goes under it.
    let start = kind_width + RELATED_GAP;
    let state_start = if fit.state_below { start } else { 0.0 };
    rsx! {
        div { key: "{id}", class: class,
            span { class: "kd", width: "{kind_width}px", title: "{kind_title}", "{line.kind}" }
            if let Some(key) = line.key {
                a {
                    class: "rlink",
                    max_width: "calc(100% - {start}px)",
                    href: "#",
                    title: "{title}",
                    onclick: move |event: MouseEvent| {
                        event.prevent_default();
                        super::badges::open_in_drawer(&open_view, key.clone());
                    },
                    "{shown}"
                }
            } else {
                span {
                    class: "rname",
                    max_width: "calc(100% - {start}px)",
                    title: "{line.name}",
                    "{shown}"
                }
            }
            if let Some(text) = state_text {
                span {
                    class: "{tone} rst",
                    padding_left: "{state_start}px",
                    title: "{text}",
                    span { "{text}" }
                }
            }
            if let Some(rights) = rights {
                {rights}
            }
        }
    }
}

/// "Properties": the fields of the summary not shown elsewhere (the phase of a Pod, a
/// Pod not scheduled, a deletion asked); the creation is in the meta line. Nothing is
/// drawn when none is left.
fn properties_part(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let mut list = Vec::new();
    if let DetailSummary::Pod(pod) = &detail.summary {
        let empty = catalog.text(keys::TABLE_CELL_EMPTY);
        let mut phase = pod
            .phase
            .as_deref()
            .map_or_else(|| empty.clone(), |phase| display_safe(phase).into_owned());
        if let Some(reason) = &pod.reason {
            phase = format!("{phase} ({})", display_safe(reason));
        }
        list.push(Field::plain(catalog.text(keys::DETAIL_PHASE), phase));
        if pod.node.is_none() {
            list.push(Field::plain(
                catalog.text(keys::DETAIL_NODE),
                catalog.text(keys::DETAIL_NOT_SCHEDULED),
            ));
        }
    }
    let own = super::argo_rollout::properties(view, detail);
    let own = own
        .into_iter()
        .chain(super::application_set::properties(view, detail));
    list.extend(own.map(|(label, value, mono)| Field { label, value, mono }));
    if let DetailSummary::Resource(summary) = &detail.summary
        && super::kinds::has_own_page(summary)
    {
        list.push(Field::mono(
            catalog.text(kind_keys::SUMMARY_API_VERSION),
            display_safe(&summary.api_version).into_owned(),
        ));
    }
    let metadata = &detail.metadata;
    if let Some(at) = metadata.deleting_at {
        list.push(Field::plain(
            String::new(),
            catalog.text_with(
                keys::DETAIL_DELETING,
                &[("time", &catalog.date_time(at, now))],
            ),
        ));
    }
    if list.is_empty() {
        return rsx! {};
    }
    section(catalog.text(dkeys::PROPERTIES), None, fields(list))
}

/// "Labels" (chips, mono) and the annotations, each when there are some.
pub(super) fn labels_part(view: &View, metadata: &MetadataView) -> Element {
    let catalog = view.catalog();
    let pairs = |pairs: &[(String, String)]| -> Vec<String> {
        pairs
            .iter()
            .map(|(key, value)| format!("{}={}", display_safe(key), display_safe(value)))
            .collect()
    };
    let none = catalog.text(keys::TABLE_CELL_EMPTY);
    let annotations = (!metadata.annotations.is_empty()).then(|| {
        section(
            catalog.text(keys::DETAIL_ANNOTATIONS),
            None,
            chips(pairs(&metadata.annotations), none.clone()),
        )
    });
    let labels = (!metadata.labels.is_empty()).then(|| {
        section(
            catalog.text(keys::DETAIL_LABELS),
            None,
            chips(pairs(&metadata.labels), none),
        )
    });
    rsx! {
        if let Some(labels) = labels {
            {labels}
        }
        if let Some(annotations) = annotations {
            {annotations}
        }
    }
}

// ------------------------------------------------------------------ Events

/// The "Events" tab: every event, newest first, in the rows of "Latest events", after what kept
/// the app from reading them all, with "Réessayer"; without one, whether they were read.
fn events_tab(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    let failure = match detail.events_read {
        EventsRead::Failed {
            code: Code::RbacForbidden,
        } => Some(crate::issues::events_unread(catalog, true)),
        EventsRead::Failed { code } => {
            Some(catalog.text_with(keys::DETAIL_EVENTS_FAILED, &[("code", code.as_str())]))
        }
        EventsRead::NotYet | EventsRead::Done => None,
    };
    let retry = matches!(detail.events_read, EventsRead::Failed { code } if super::may_come(code))
        .then(|| super::ask_button(view, keys::ACTION_RETRY, crate::keys::retry_events));
    if detail.events.is_empty() {
        let text = failure.unwrap_or_else(|| {
            catalog.text(match detail.events_read {
                EventsRead::NotYet => keys::DETAIL_EVENTS_UNREAD,
                _ => keys::DETAIL_NO_EVENTS,
            })
        });
        return rsx! {
            div { class: "detail-state", role: "status",
                p { "{text}" }
                {retry}
            }
        };
    }
    let count_width = event_count_width(view, &detail.events);
    let rows: Vec<Element> = detail
        .events
        .iter()
        .enumerate()
        .map(|(index, event)| event_row(view, &detail.key, index, event, count_width))
        .collect();
    rsx! {
        if let Some(failure) = failure {
            p { class: "why-note check-line", role: "status",
                span { "{failure}" }
                {retry}
            }
        }
        div { class: "evs all", {rows.into_iter()} }
    }
}

// ------------------------------------------------------------------ YAML

/// The element of the command of a refused read of the YAML.
const YAML_COMMAND_ID: &str = "kd-yaml-command";

/// The "YAML" tab: loading, the text (read only, mono, line numbers, "Copier"), or why
/// it failed.
fn yaml_tab(view: &View, state: &DetailUi) -> Element {
    let catalog = view.catalog();
    let answer = view
        .data
        .yaml
        .as_deref()
        .filter(|answer| answer.key() == &state.key);
    let read_only = catalog.text(keys::YAML_READ_ONLY);
    match answer {
        None => {
            let text = catalog.text(keys::YAML_LOADING);
            rsx! {
                div { class: "detail-state", role: "status", "{text}" }
            }
        }
        Some(YamlAnswer::Failed { code, params, .. }) => {
            let message =
                display_safe(&catalog.message(*code, params, view.frame.now)).into_owned();
            // The command that checks a refused read says what to do on its own.
            let command = params
                .get(param::COMMAND)
                .map(|command| display_safe(command).into_owned());
            let action = catalog
                .action_once(*code, params, view.frame.now)
                .filter(|_| command.is_none())
                .map(|action| display_safe(&action).into_owned());
            let code_text = code.as_str();
            // Nothing else asks for it again.
            let retry = super::may_come(*code)
                .then(|| super::ask_button(view, keys::ACTION_RETRY, crate::keys::retry_yaml));
            rsx! {
                div { class: "detail-state failed", role: "status",
                    p { class: "fail-title", "{message}" }
                    if let Some(action) = action {
                        p { class: "selectable", "{action}" }
                    }
                    if let Some(retry) = retry {
                        p { class: "check-line", {retry} }
                    }
                    if let Some(command) = command {
                        p { class: "check-line", {super::banner::can_i(view, YAML_COMMAND_ID, command)} }
                    }
                    p { class: "fail-code mono", "{code_text}" }
                }
            }
        }
        Some(YamlAnswer::Ready {
            text,
            metadata_only,
            ..
        }) => {
            // Edit mode: the editor starts from this text ([`crate::edit::reconcile`]).
            if let Some(edit) = state.edit.as_ref().filter(|_| !metadata_only) {
                return super::edit::editor(view, state, edit, text);
            }
            let copy = catalog.text(keys::ACTION_COPY);
            let note = metadata_only.then(|| catalog.text(keys::YAML_VALUES_FORBIDDEN));
            let copy_view = view.clone();
            let lines = yaml_lines(text.as_str());
            let edit = crate::actions::has(&state.key, crate::actions::ObjectAction::Edit)
                .then(|| super::edit::edit_button(view, &state.key, *metadata_only));
            rsx! {
                div { class: "yaml-bar",
                    span { class: "tag start", "{read_only}" }
                    if let Some(note) = note {
                        span { class: "note", "{note}" }
                    }
                    div { class: "edit-actions",
                        {edit}
                        button {
                            class: "btn small copy",
                            r#type: "button",
                            onclick: move |_| copy_view.update(|_| vec![Effect::CopyYaml]),
                            "{copy}"
                        }
                    }
                }
                pre { id: YAML_ELEMENT_ID, class: "yaml selectable",
                    for (index , line) in lines.into_iter().enumerate() {
                        span { key: "{index}", class: "yl",
                            "{line.indent}"
                            if !line.key.is_empty() {
                                span { class: "yk", "{line.key}" }
                            }
                            "{line.rest}\n"
                        }
                    }
                }
            }
        }
    }
}

/// One YAML line cut for a light highlighting: indentation (with a list dash), the
/// key, and the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YamlLine {
    /// Leading spaces, and `- ` of a list item.
    pub indent: String,
    /// The key, with its `:`; empty for a line without key.
    pub key: String,
    /// The rest of the line.
    pub rest: String,
}

/// Cuts the YAML text into lines for [`yaml_tab`]. A key is the text before the first
/// `: ` (or a final `:`) when it holds no space and is not quoted; anything else is
/// left as is. The text was cleaned by the core; it goes through `display_safe` again.
pub fn yaml_lines(text: &str) -> Vec<YamlLine> {
    let text = display_safe(text);
    text.lines()
        .map(|line| {
            let trimmed = line.trim_start_matches(' ');
            let mut indent = line[..line.len() - trimmed.len()].to_string();
            let mut body = trimmed;
            if let Some(after_dash) = body.strip_prefix("- ") {
                indent.push_str("- ");
                body = after_dash;
            }
            let split = body
                .find(": ")
                .map(|at| at + 1)
                .or_else(|| body.ends_with(':').then_some(body.len()));
            match split {
                Some(at)
                    if at > 1
                        && !body[..at].contains(' ')
                        && !body.starts_with('"')
                        && !body.starts_with('\'')
                        && !body.starts_with('#') =>
                {
                    YamlLine {
                        indent,
                        key: body[..at].to_string(),
                        rest: body[at..].to_string(),
                    }
                }
                _ => YamlLine {
                    indent,
                    key: String::new(),
                    rest: body.to_string(),
                },
            }
        })
        .collect()
}

/// Copies the YAML text (the element of [`YAML_ELEMENT_ID`]: no cluster text goes into
/// the script) inside the webview, on every system.
pub fn copy_yaml(view: &View) {
    super::banner::copy_element(view, YAML_ELEMENT_ID, super::banner::say_copied);
}

#[cfg(test)]
mod tests {
    use dioxus::dioxus_core::ScopeId;
    use kd_api::detail::{LogLine, PodReference};
    use kd_catalog::Catalog;

    use super::*;
    use crate::fixture;
    use crate::source::{HostData, Source};
    use crate::state::UiState;
    use crate::ui::{App, AppContext};

    /// The app on `fixture` from `ui`, rendered once.
    fn app(fixture: crate::source::Fixture, ui: UiState) -> VirtualDom {
        let context = AppContext {
            source: Source::fixture(fixture),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: ui,
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        let _ = dom.rebuild_to_vec();
        dom
    }

    /// Changes what the events said and the UI state, then renders the window again in
    /// place (a diff, as in the webview) and returns the page.
    fn change(
        dom: &mut VirtualDom,
        data: impl FnOnce(&mut HostData),
        ui: impl FnOnce(&mut UiState),
    ) -> String {
        let mut host: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
        let mut state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        dom.in_runtime(|| {
            host.with_mut(data);
            state.with_mut(ui);
        });
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom)
    }

    /// The Pod of the fixtures with its detail changed by `edit`.
    fn pod_with(edit: impl FnOnce(&mut DetailView)) -> DetailView {
        let mut detail = fixture::pod_detail();
        edit(&mut detail);
        detail
    }

    fn set_severity(detail: &mut DetailView, wanted: Severity) {
        if let DetailStatus::Pod { severity, .. } = &mut detail.header.status {
            *severity = wanted;
        }
    }

    /// The Why dot and the Events count appear and go in the tab row, rendered in
    /// place (each tab is a keyed element; the dot and the count are its elements).
    #[test]
    fn the_why_dot_and_the_events_count_change_in_place() {
        let quiet = pod_with(|detail| {
            set_severity(detail, Severity::Healthy);
            detail.events.clear();
        });
        let mut dom = app(
            fixture::detail_fixture(quiet.clone()),
            fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview),
        );
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("class=\"wdot\""));
        assert!(html.contains(">Événements</button>"));

        let html = change(
            &mut dom,
            |data| data.detail = Some(Box::new(fixture::pod_detail())),
            |_| {},
        );
        assert!(html.contains(">Pourquoi<i class=\"wdot\""));
        assert!(html.contains(">Événements<span class=\"c\">2</span></button>"));

        // The tab shown changes too; the row keeps its order.
        let html = change(
            &mut dom,
            |_| {},
            |ui| ui.detail.as_mut().expect("a detail").tab = DetailTab::Events,
        );
        assert!(html.contains(
            "class=\"utab on\" type=\"button\" role=\"tab\" aria-selected=\"true\">Événements"
        ));

        let html = change(&mut dom, |data| data.detail = Some(Box::new(quiet)), |_| {});
        assert!(!html.contains("class=\"wdot\""));
        assert!(html.contains(">Événements</button>"));
    }

    /// The related lines follow the detail: a Secret more, the ServiceAccount gone, the
    /// owner renamed, rendered in place.
    #[test]
    fn the_related_lines_change_in_place() {
        let mut dom = app(
            fixture::detail_fixture(fixture::pod_detail()),
            fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview),
        );
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("class=\"rel\"").count(), 7, "{html}");
        let last = html.rsplit("class=\"rel\"").next().expect("a last line");
        assert!(last.contains(">Qui peut lui parler<"), "it closes the list");
        assert!(html.contains(">api-config<"));
        assert!(html.contains(">ServiceAccount<"));

        let more = pod_with(|detail| {
            if let DetailSummary::Pod(pod) = &mut detail.summary {
                pod.references.insert(
                    0,
                    PodReference {
                        kind: Kind::Secret,
                        name: "tls-client".to_string(),
                        produced_by: None,
                    },
                );
                pod.service_account = None;
            }
            if let Some(owner) = detail.metadata.owner.as_mut() {
                owner.name = "api-5c8d7f9b4".to_string();
            }
        });
        let html = change(&mut dom, |data| data.detail = Some(Box::new(more)), |_| {});
        assert_eq!(html.matches("class=\"rel\"").count(), 7);
        assert!(html.contains(">tls-client<"));
        assert!(html.contains(">api-5c8d7f9b4<"));
        assert!(!html.contains(">api-7d9f8c6b5<"));
        assert!(!html.contains(">ServiceAccount<"));

        let bare = pod_with(|detail| {
            if let DetailSummary::Pod(pod) = &mut detail.summary {
                pod.references.clear();
                pod.service_account = None;
                pod.node = None;
            }
            detail.metadata.owner = None;
        });
        let html = change(&mut dom, |data| data.detail = Some(Box::new(bare)), |_| {});
        assert_eq!(
            html.matches("class=\"rel\"").count(),
            1,
            "who may talk to it"
        );
        assert!(
            html.contains("Aucun objet lié connu"),
            "the empty related section says so"
        );
    }

    fn line(seq: u64, text: &str) -> LogLine {
        LogLine {
            seq,
            at: Some(fixture::NOW),
            text: text.to_string(),
            truncated: false,
            pod: None,
        }
    }

    /// The level counts follow the lines as they arrive, and "N new lines · resume"
    /// appears once the view stops following, counts the new lines, and goes when it
    /// follows again, rendered in place.
    #[test]
    fn the_level_counts_and_the_new_lines_pill_change_in_place() {
        let fixture = fixture::detail_fixture(fixture::pod_detail());
        fixture::with_logs(
            &fixture,
            kd_api::detail::LogState::Streaming,
            fixture::log_lines(10),
        );
        let logs = fixture.data.logs.clone();
        let target =
            crate::logs::target(&fixture::detail_pod(), fixture::DETAIL_APP_CONTAINER, true);
        let mut dom = app(
            fixture,
            fixture::detail_ui(fixture::detail_pod(), DetailTab::Logs),
        );
        let counts = |html: &str| {
            let at = html.find("segm levels").expect("the level control");
            html[at..at + 700].to_string()
        };
        let html = dioxus_ssr::render(&dom);
        assert!(counts(&html).contains(">Erreur<span class=\"n\">1</span>"));
        assert!(counts(&html).contains(">Avert.<span class=\"n\">0</span>"));
        assert!(!html.contains("class=\"newlines\""));

        logs.write().apply_lines(
            1,
            &target,
            vec![
                line(11, "ERROR boom"),
                line(12, "\tat x.Y.z(Y.java:1)"),
                line(13, "WARN slow"),
            ],
            0,
        );
        let html = change(&mut dom, |_| {}, |_| {});
        assert!(counts(&html).contains(">Erreur<span class=\"n\">3</span>"));
        assert!(counts(&html).contains(">Avert.<span class=\"n\">1</span>"));

        // The view stops following: the pill, then its count as lines come in.
        let html = change(
            &mut dom,
            |_| {},
            |ui| ui.detail.as_mut().expect("a detail").logs.scrolled_up_at = Some(13),
        );
        assert!(html.contains("class=\"newlines\""));
        logs.write().apply_lines(
            1,
            &target,
            (14..=25).map(|seq| line(seq, "INFO ok")).collect(),
            0,
        );
        let html = change(&mut dom, |_| {}, |_| {});
        assert!(html.contains(">12 nouvelles lignes · reprendre<"));
        assert!(counts(&html).contains(">Info<span class=\"n\">"));

        // Following again: the pill goes.
        let html = change(
            &mut dom,
            |_| {},
            |ui| ui.detail.as_mut().expect("a detail").logs.scrolled_up_at = None,
        );
        assert!(!html.contains("class=\"newlines\""));
    }

    #[test]
    fn yaml_keys_are_cut_for_the_highlight() {
        let lines = yaml_lines(
            "metadata:\n  name: api\n  - name: app\n    image: \"x: y\"\n# note: x\nplain",
        );
        assert_eq!(lines[0].key, "metadata:");
        assert_eq!(lines[0].rest, "");
        assert_eq!(lines[1].indent, "  ");
        assert_eq!(lines[1].key, "name:");
        assert_eq!(lines[1].rest, " api");
        assert_eq!(lines[2].indent, "  - ");
        assert_eq!(lines[2].key, "name:");
        assert_eq!(lines[3].key, "image:");
        assert_eq!(lines[3].rest, " \"x: y\"");
        assert_eq!(lines[4].key, "");
        assert_eq!(lines[5].rest, "plain");
    }

    /// A related name cut to its room fits it as it is drawn: one ellipsis, in its middle,
    /// its end kept; with a state too.
    #[test]
    fn a_cut_related_name_fits_its_room() {
        let name = "ip-10-0-3-17.eu-west-1.compute.internal";
        let width = crate::table::name_width;
        for room in [210.0, 200.0, 180.0, 160.0, 140.0] {
            let fit = fit_related(room, name, None);
            assert!(width(&fit.name) <= room, "{room}: {}", fit.name);
            assert_eq!(fit.name.matches('…').count(), 1, "{room}: {}", fit.name);
            assert!(fit.name.ends_with("internal"), "{}", fit.name);
            assert!(!fit.state_below);
            // With a state that pushes it under the name: the name keeps the line.
            let fit = fit_related(room, name, Some("SchedulingDisabled"));
            assert!(width(&fit.name) <= room, "{room}: {}", fit.name);
        }
        // Whole when it fits.
        let whole = fit_related(width(name) + 1.0, name, None);
        assert_eq!(whole.name, name);
        // A name in its namespace keeps its `/`, and the letters that tell two Pods apart.
        let (name, state) = ("kd-win-understand/api-7b9f8b4ddd-9qxdr", "CrashLoopBackOff");
        let fit = fit_related(298.0, name, Some(state));
        assert!(!fit.state_below);
        assert!(
            fit.name.contains('/') && fit.name.ends_with("9qxdr"),
            "{}",
            fit.name
        );
        let taken = width(&fit.name) + RELATED_GAP + crate::table::status_width(state);
        assert!(taken <= 298.0, "{taken}");
    }

    /// Counted narrower than it is drawn, the name of a detail is cut in its middle, then by the
    /// browser at its end. Its width in the font of the app: 20 px, weight 590, width 95, -0.02em.
    #[test]
    fn the_name_of_a_detail_is_counted_as_wide_as_it_is_drawn() {
        const DRAWN: f64 = 243.6;
        let name = "checkout-api-7f9c4d-x2k8q";
        let counted = face_width(name, NAME_FONT_SIZE * NAME_WIDER, Face::Strong);
        // A little more where a letter advances by whole pixels.
        let most = if cfg!(target_os = "linux") {
            1.07
        } else {
            1.05
        };
        assert!((DRAWN..DRAWN * most).contains(&counted), "{counted} px");
    }
}
