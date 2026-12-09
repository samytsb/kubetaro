//! The detail page of one object (Triage, frame A3): one layout for every kind, in the
//! place of the list.
//!
//! - **Main bar** ([`bar`]): the breadcrumb `←` (⌘[), the list of the kind (back to it,
//!   the same row selected), the namespace (that list on that namespace), then the mono
//!   name of the object (a middle ellipsis when it does not fit, whole in its tooltip);
//!   on the right "Logs l" (a Pod, off its Logs tab) and "Shell s" (a Pod; protected: the
//!   same flow, the same disabled state and reason as everywhere), "⋯" (copy the chain
//!   `y` where a chain applies, copy the name, reveal a key of a Secret through its
//!   protected flow), then the state chips of the shared bar when they apply and "Read
//!   only". In a narrow window the namespace crumb gives way first, then the name is cut
//!   in its middle; the actions keep their width.
//! - **Header**: the name in mono 20 px and the status badge ("CrashLoopBackOff · 38
//!   restarts"), the freshness badge when the source is not live, then one meta line by
//!   kind ("Pod in payments · Node kwok-node-4307 · Ready 0/1 · Created 2h 41m ago").
//! - **Tabs**, in the order of [`kd_api::detail::DetailTab::for_kind`]: Overview, Why (a
//!   red dot when the object fails or its known chain has a cause), Events with their
//!   count, Logs (Pods), YAML. Each tab is a keyed element; the dot and the count are
//!   elements of their tab.
//! - **Overview**: two columns ([`kd_tokens::layout::DETAIL_SIDE_WIDTH`] on the right;
//!   one column below the width where the peek docks). Left: the cause banner
//!   ([`super::cause`], only from a chain the app already holds), the containers of a
//!   Pod (or the key fields of the kind), the conditions, the three latest events
//!   ("All n" opens the Events tab). Right: the related objects with their states, the
//!   properties, the labels and the annotations.
//! - **Events**: every event, newest first, in the rows of "Latest events".
//! - **Why**: the shared "Why?" ([`super::why`]): the chain of a Pod or an
//!   ExternalSecret, or the "Why?" of an Application or a Certificate read from its
//!   detail; the relations of any other kind of the generic browser. Reached with the
//!   arrows, the tab asks for nothing: the chain is asked for by `w`, Enter, a click on
//!   the tab or on "See the chain" (a chain request widens the Secret/ConfigMap watches,
//!   rule V6).
//! - **YAML**: read only, mono, line numbers (CSS counters: "Copier" copies the text
//!   only).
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
use kd_api::detail::{
    ConditionState, ConditionView, ContainerRole, ContainerStateView, ContainerView, DetailEvent,
    DetailEventType, DetailPresence, DetailStatus, DetailSummary, DetailTab, DetailView,
    ExternalSecretSummary, KeyList, KeysSummary, MetadataView, PodSummary, StoreSummary,
};
use kd_api::resources::ResourceSummary;
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_catalog::detail::keys as dkeys;
use kd_catalog::lists::keys as list_keys;
use kd_catalog::{format, keys};
use kd_tokens::layout;

use super::{View, icons};
use crate::keys::{
    Effect, FocusTarget, copy_detail_chain, crumb_back, crumb_list, crumb_namespace, has_chain,
    request_why, select_tab, why_requested,
};
use crate::source::YamlAnswer;
use crate::state::{DetailUi, Region, Screen};
use crate::table::{StatusTone, pod_status_tone};
use crate::text::{
    Weight, display_safe, middle_truncate, mono_fit_chars, mono_fit_width, ui_text_width,
};

/// The id of the element that holds the YAML text ("Copier" copies it).
pub const YAML_ELEMENT_ID: &str = "detail-yaml";

/// The id of the element that holds the name of the object ("Copy name" copies it where
/// the webview copies).
pub const NAME_ELEMENT_ID: &str = "detail-name";

/// How many related objects the Related section shows before "n more".
pub const RELATED_SHOWN: usize = 12;

/// The widest the kind column of Related gets (a longer kind ends with an ellipsis,
/// whole in its tooltip); it is as wide as the longest kind of the lines shown.
const RELATED_KIND_MAX: f64 = 140.0;

/// The gap between the kind, the name and the state of a related line.
const RELATED_GAP: f64 = 10.0;

/// The fewest characters a related name is cut to before its state goes under it.
const RELATED_NAME_FLOOR: usize = 18;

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

/// The chain the app already holds for the object of the detail (the last chain the
/// core sent, when it starts there): the banner, the Why dot and `y` read only this
/// one. Nothing is asked for.
pub fn known_detail_chain(view: &View) -> Option<&ChainDocument> {
    let key = &view.ui.detail.as_ref()?.key;
    crate::peek::known_chain(view.data.chain.as_deref(), key)
}

/// Copies the chain the app holds for the object of the detail, in Markdown, then says
/// so ("Copié dans le presse-papiers" under the banner). Where the webview copies, the
/// page holds the copy sources of that chain ([`render`]).
pub fn copy_known_chain(view: &View) {
    let fresh = view.state.peek().clone();
    let Some(key) = fresh.detail.as_ref().map(|detail| detail.key.clone()) else {
        return;
    };
    let Some(document) = crate::peek::known_chain(view.data.chain.as_deref(), &key) else {
        return;
    };
    let format = crate::chain::CopyFormat::Markdown;
    let copied = if crate::clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(format.element_id());
        true
    } else {
        let text = crate::chain::copy_text(
            view.catalog(),
            document,
            format,
            view.frame.context_name(),
            view.frame.now,
        );
        crate::clipboard::copy_text(&text)
    };
    if copied {
        let mut state = view.state;
        state.with_mut(|ui| {
            if let Some(detail) = ui.detail.as_mut() {
                detail.copied = true;
            }
        });
    }
}

/// Copies the name of the object of the detail (a name, never a value), then says so.
fn copy_name(view: &View, name: &str) {
    let copied = if crate::clipboard::COPIES_IN_WEBVIEW {
        super::banner::copy_element_text(NAME_ELEMENT_ID);
        true
    } else {
        crate::clipboard::copy_text(name)
    };
    view.update(|ui| {
        if let Some(detail) = ui.detail.as_mut() {
            detail.copied = copied;
            detail.menu = false;
        }
        vec![Effect::Focus(FocusTarget::Detail)]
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

// ------------------------------------------------------------------ main bar

/// The selection the core published for the list of `screen`.
fn published_selection(view: &View, screen: Screen) -> Option<ObjectKey> {
    match screen.table() {
        kd_api::view::TableId::Pods => view.frame.pods.selected.clone(),
        kd_api::view::TableId::ExternalSecrets => view.frame.external_secrets.selected.clone(),
        kd_api::view::TableId::Resources => view.frame.kind_view.table.selected.clone(),
    }
}

/// How the breadcrumb fits the main bar: the namespace crumb gives way first (an
/// ellipsis), then the name is cut in its middle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrumbFit {
    /// The name as drawn (whole, or cut in its middle).
    pub name: String,
    /// The namespace crumb is drawn (it may still end with an ellipsis).
    pub namespace: bool,
}

/// Fits the crumbs in `room` pixels: `list` and `namespace` in the UI font (13 px),
/// `name` in mono (12 px, counted in the widest mono font). The back arrow, the separators and their gaps are counted.
pub fn fit_crumbs(room: f64, list: &str, namespace: Option<&str>, name: &str) -> CrumbFit {
    // ← (a 22 px button pulled 4 px left) and its gap, then each separator (13 px)
    // with a gap on both sides.
    const BACK: f64 = 18.0 + 6.0;
    const SEPARATOR: f64 = 13.0 + 12.0;
    // The narrowest namespace crumb: its first letters and the ellipsis.
    const NAMESPACE_MIN: f64 = 36.0;
    let list_width = ui_text_width(list, 13.0, Weight::Regular);
    let name_chars = name.chars().count();
    let name_width = mono_fit_width(name_chars, 12.0);
    let fixed = BACK + list_width + SEPARATOR;
    match namespace {
        Some(namespace) => {
            let namespace_width = ui_text_width(namespace, 13.0, Weight::Regular);
            if fixed + namespace_width + SEPARATOR + name_width <= room
                || fixed + NAMESPACE_MIN + SEPARATOR + name_width <= room
            {
                return CrumbFit {
                    name: name.to_string(),
                    namespace: true,
                };
            }
            // The namespace keeps its narrowest form while the name keeps 16 chars.
            let left = room - fixed - NAMESPACE_MIN - SEPARATOR;
            if mono_fit_chars(left, 12.0) >= 16 {
                return CrumbFit {
                    name: middle_truncate(name, mono_fit_chars(left, 12.0)).into_owned(),
                    namespace: true,
                };
            }
            CrumbFit {
                name: middle_truncate(name, mono_fit_chars(room - fixed, 12.0).max(12))
                    .into_owned(),
                namespace: false,
            }
        }
        None => CrumbFit {
            name: middle_truncate(name, mono_fit_chars(room - fixed, 12.0).max(12)).into_owned(),
            namespace: false,
        },
    }
}

/// The gap between the items of the detail bar (`.mainbar.dbar`).
const BAR_GAP: f64 = 12.0;

/// The width the right group of the detail bar takes, from the widths of its labels,
/// with the gap before each item (a little more than the webview draws: never short):
/// "Logs l", "Shell s", "⋯", then every state chip the bar draws and "Protected"
/// ([`super::mainbar::state_items_width`]).
fn right_width(view: &View, pod: bool, logs_shown: bool) -> f64 {
    let catalog = view.catalog();
    let button = |label: &str, extra: f64| ui_text_width(label, 13.0, Weight::Medium) + extra;
    // "⋯".
    let mut width = BAR_GAP + 28.0;
    if pod {
        if logs_shown {
            width += BAR_GAP + button(&catalog.detail_tab(DetailTab::Logs), 50.0);
        }
        // Its reason, when it is disabled, is in its tooltip: the button only.
        width += BAR_GAP + button(&catalog.text(keys::EXEC_ACTION), 64.0);
    }
    width + super::mainbar::state_items_width(view, false, BAR_GAP)
}

/// The main bar of the detail: the breadcrumb, then "Logs", "Shell", "⋯" and the state
/// chips.
pub fn bar(view: &View) -> Element {
    let Some(state) = view.ui.detail.clone() else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let key = state.key.clone();
    let pod = key.kind == Kind::Pod;
    let logs_shown = pod && state.tab != DetailTab::Logs;
    let screen = crate::palette::list_screen(&key, &view.frame.kinds);
    let list = match screen {
        Some(screen) => super::mainbar::screen_title(view, screen),
        None => catalog.kind_plural(key.kind).to_string(),
    };
    let namespace = key
        .namespace
        .as_deref()
        .map(|namespace| display_safe(namespace).into_owned());
    let full_name = display_safe(&key.name).into_owned();
    let panel = f64::from(layout::main_panel_width(view.ui.window.width as f32));
    // The bar padding (16 px each side); the gaps are in the right width.
    let room = panel - 32.0 - right_width(view, pod, logs_shown);
    let fit = fit_crumbs(room, &list, namespace.as_deref(), &full_name);
    let back_title = catalog.text(dkeys::BACK);
    let namespace_title = namespace.as_ref().map(|namespace| {
        catalog.text_with(
            dkeys::CRUMB_NAMESPACE,
            &[("list", &list), ("namespace", namespace)],
        )
    });
    let logs_label = catalog.detail_tab(DetailTab::Logs);
    let back_view = view.clone();
    let list_view = view.clone();
    let namespace_view = view.clone();
    let logs_view = view.clone();
    let selected = screen.and_then(|screen| published_selection(view, screen));
    let crumb_namespace_value = key.namespace.clone();
    // The reason of a disabled Shell is its tooltip and its accessible description.
    let shell = pod.then(|| super::protected::exec_button_in_bar(view, &key, keys::EXEC_ACTION));
    let menu = more_menu(view, &state, &full_name);
    let chips = super::mainbar::state_items(view, false);
    let show_namespace = fit.namespace;
    rsx! {
        header {
            class: "mainbar dbar",
            onmousedown: move |_| dioxus::desktop::window().drag(),
            nav {
                class: "crumb",
                "aria-label": "{list}",
                onmousedown: move |event| event.stop_propagation(),
                button {
                    class: "cb-back",
                    r#type: "button",
                    title: "{back_title}",
                    "aria-label": "{back_title}",
                    onclick: move |_| back_view.update(crumb_back),
                    {icons::arrow_left(15)}
                }
                if let Some(screen) = screen {
                    button {
                        class: "cb cb-kind",
                        r#type: "button",
                        title: "{list}",
                        onclick: move |_| {
                            let selected = selected.clone();
                            list_view.update(move |ui| crumb_list(ui, screen, selected.as_ref()))
                        },
                        "{list}"
                    }
                } else {
                    span { class: "cb cb-kind", "{list}" }
                }
                span { class: "cb-sep", {icons::chevron_right(13)} }
                if let (true, Some(namespace), Some(screen)) = (show_namespace, namespace.clone(), screen) {
                    button {
                        class: "cb cb-ns",
                        r#type: "button",
                        title: namespace_title.clone().unwrap_or_default(),
                        onclick: move |_| {
                            let namespace = crumb_namespace_value.clone().unwrap_or_default();
                            namespace_view
                                .update(move |ui| crumb_namespace(ui, screen, namespace))
                        },
                        "{namespace}"
                    }
                    span { class: "cb-sep", {icons::chevron_right(13)} }
                } else if let (true, Some(namespace)) = (show_namespace, namespace.clone()) {
                    span { class: "cb cb-ns", title: "{namespace}", "{namespace}" }
                    span { class: "cb-sep", {icons::chevron_right(13)} }
                }
                b { class: "cb-name mono", title: "{full_name}", "{fit.name}" }
            }
            div {
                class: "mb-right",
                onmousedown: move |event| event.stop_propagation(),
                if logs_shown {
                    button {
                        class: "btn",
                        r#type: "button",
                        onclick: move |_| {
                            logs_view
                                .update(|ui| {
                                    let table = ui.active_table();
                                    let mut effects = select_tab(ui, table, DetailTab::Logs);
                                    ui.focus = Region::Detail;
                                    effects.push(Effect::Focus(FocusTarget::Detail));
                                    effects
                                })
                        },
                        "{logs_label}"
                        span { class: "kbd", "l" }
                    }
                }
                if let Some(shell) = shell {
                    {shell}
                }
                {menu}
                {chips}
            }
        }
    }
}

/// The "⋯" menu of the detail: every other action of the object: copy the chain (where
/// a chain applies), copy the name, reveal a key of a Secret (its protected flow: the
/// key list takes the focus, nothing is revealed here), "Redirection de port…" for a
/// Pod, Service, Deployment or StatefulSet (it asks the host, which answers with its
/// dialog), and last "Supprimer…", the only one that writes to the cluster (its
/// protected flow: the dialog asks for the object's name, nothing is sent here).
fn more_menu(view: &View, state: &DetailUi, name: &str) -> Element {
    let catalog = view.catalog();
    let more = catalog.text(list_keys::PEEK_MORE);
    let open = state.menu;
    let key = state.key.clone();
    let chain = has_chain(&key);
    let known = known_detail_chain(view).is_some();
    let secret_keys = matches!(
        shown_detail(view, state).map(|detail| &detail.summary),
        Some(DetailSummary::Keys(KeysSummary {
            keys: KeyList::Known(names)
        })) if key.kind == Kind::Secret && !names.is_empty()
    );
    let reveal_block =
        crate::protected::block_reason(&view.frame, crate::protected::ActionKind::Reveal)
            .map(|(code, params)| super::protected::reason_text(view, code, &params));
    let copy_chain = catalog.text(keys::ACTION_COPY_CHAIN);
    let copy_name_label = catalog.text(dkeys::MENU_COPY_NAME);
    let reveal = catalog.text(keys::PALETTE_ACTION_REVEAL);
    // "Redirection de port…", for the kinds kubectl can forward to.
    let forwardable = crate::port_forward::offered(&key);
    let forward_label = catalog.text(keys::PORT_FORWARD_ACTION);
    let forward_block =
        crate::protected::block_reason(&view.frame, crate::protected::ActionKind::PortForward)
            .map(|(code, params)| super::protected::reason_text(view, code, &params));
    let forward_described = forward_block.as_ref().map(|_| DETAIL_FORWARD_REASON_ID);
    let forward_disabled = forward_block.is_some();
    let forward_title = forward_block.clone();
    let forward_view = view.clone();
    let forward_key = key.clone();
    // "Supprimer…", last, for every object but an owner (no API path).
    let deletable = key.kind != Kind::Owner;
    let delete_label = catalog.text(keys::DELETE_ACTION);
    let delete_block = crate::protected::delete_block(&view.frame, &view.data.protected, &key)
        .map(|(code, params)| super::protected::reason_text(view, code, &params));
    let delete_described = delete_block.as_ref().map(|_| DETAIL_DELETE_REASON_ID);
    let delete_disabled = delete_block.is_some();
    let delete_title = delete_block.clone();
    let delete_view = view.clone();
    let delete_key = key.clone();
    let toggle_view = view.clone();
    let chain_view = view.clone();
    let name_view = view.clone();
    let reveal_view = view.clone();
    let name = name.to_string();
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
                            // One menu at a time: the "⋯" of the Why tab closes.
                            if let Some(detail) = ui.detail.as_mut() {
                                detail.menu = !detail.menu;
                                detail.why_menu = false;
                            }
                            Vec::new()
                        })
                },
                {icons::more(16)}
            }
            if open {
                div { class: "pmenu", role: "menu",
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
                    button {
                        class: "pmenu-item",
                        r#type: "button",
                        role: "menuitem",
                        onclick: move |_| copy_name(&name_view, &name),
                        {icons::copy(14)}
                        "{copy_name_label}"
                    }
                    if secret_keys {
                        button {
                            class: "pmenu-item",
                            r#type: "button",
                            role: "menuitem",
                            disabled: reveal_block.is_some(),
                            title: reveal_block.clone().unwrap_or_default(),
                            onclick: move |_| {
                                reveal_view
                                    .update(|ui| {
                                        // As "Reveal a key…" of the palette: the key list
                                        // takes the focus; nothing is revealed.
                                        let table = ui.active_table();
                                        let mut effects = select_tab(ui, table, DetailTab::Overview);
                                        if let Some(detail) = ui.detail.as_mut() {
                                            detail.menu = false;
                                            detail.focus_reveal = true;
                                        }
                                        effects.push(Effect::Focus(FocusTarget::FirstReveal));
                                        effects
                                    })
                            },
                            {icons::lock(14)}
                            "{reveal}"
                        }
                    }
                    if forwardable {
                        span { class: "pmenu-exec", title: forward_title,
                            button {
                                class: "pmenu-item",
                                r#type: "button",
                                role: "menuitem",
                                disabled: forward_disabled,
                                "aria-describedby": forward_described,
                                onclick: move |_| {
                                    let object = forward_key.clone();
                                    forward_view
                                        .update(move |ui| {
                                            // It only asks: the host answers with the
                                            // dialog (nothing starts before Start).
                                            if let Some(detail) = ui.detail.as_mut() {
                                                detail.menu = false;
                                            }
                                            vec![
                                                Effect::Send {
                                                    table: ui.active_table(),
                                                    command: crate::port_forward::request(&object, None, None),
                                                },
                                            ]
                                        })
                                },
                                {icons::forward(14)}
                                "{forward_label}"
                                span { class: "kbd", "⇧F" }
                            }
                            if let Some(reason) = forward_block {
                                span { id: DETAIL_FORWARD_REASON_ID, class: "protected-reason vh", "{reason}" }
                            }
                        }
                    }
                    if deletable {
                        div { class: "pmenu-sep", role: "separator" }
                        span { class: "pmenu-exec", title: delete_title,
                            button {
                                class: "pmenu-item danger",
                                r#type: "button",
                                role: "menuitem",
                                disabled: delete_disabled,
                                "aria-describedby": delete_described,
                                onclick: move |_| {
                                    let object = delete_key.clone();
                                    delete_view
                                        .update(move |ui| {
                                            // It only asks: the host answers with the
                                            // dialog that wants the object name.
                                            if let Some(detail) = ui.detail.as_mut() {
                                                detail.menu = false;
                                            }
                                            vec![
                                                Effect::Send {
                                                    table: ui.active_table(),
                                                    command: crate::protected::delete_request(&object),
                                                },
                                            ]
                                        })
                                },
                                {icons::trash(14)}
                                "{delete_label}"
                                span { class: "kbd", "⌘⌫" }
                            }
                            if let Some(reason) = delete_block {
                                span { id: DETAIL_DELETE_REASON_ID, class: "protected-reason vh", "{reason}" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The id of the hidden reason of "Supprimer…" in the "⋯" menu of the detail (its
/// accessible description).
pub const DETAIL_DELETE_REASON_ID: &str = "detail-delete-reason";

/// The id of the hidden reason of "Redirection de port…" in the "⋯" menu of the detail
/// (its accessible description).
pub const DETAIL_FORWARD_REASON_ID: &str = "detail-forward-reason";

// ------------------------------------------------------------------ page

/// The detail page.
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
        "center detail deleted"
    } else {
        "center detail"
    };
    let body_class = if state.tab == DetailTab::Logs {
        "detail-body logs-body"
    } else {
        "detail-body"
    };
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
        main {
            class: class,
            tabindex: "0",
            role: "region",
            "aria-label": "{region}",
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
                        // A press in the page closes the "⋯" menus (of the bar and of
                        // the Why tab).
                        if let Some(detail) = ui.detail.as_mut() {
                            detail.menu = false;
                            detail.why_menu = false;
                        }
                        Vec::new()
                    })
            },
            {head(view, &state, detail)}
            if let Some(text) = deleted_text {
                p { class: "detail-deleted", role: "status", "{text}" }
            }
            {tab_bar(view, &state, detail)}
            div { class: body_class, role: "tabpanel",
                {tab_body(view, &state, detail)}
            }
            if let Some(sources) = copy_sources {
                {sources}
            }
        }
    }
}

/// The header: the name in mono, the status badge, the freshness badge when the source
/// is not live, then the meta line of the kind (the Logs tab keeps the name and the
/// badge only, as frame A6, to leave the lines their room).
fn head(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let catalog = view.catalog();
    let now = view.frame.now;
    let name = display_safe(&state.key.name).into_owned();
    let status = detail.map(|detail| status_badge(view, detail));
    let badge = detail
        .and_then(|detail| catalog.badge_if_not_live(&detail.header.freshness, now))
        .map(|badge| display_safe(&badge).into_owned());
    let compact = state.tab == DetailTab::Logs;
    let meta = (!compact).then(|| meta_line(view, state, detail));
    rsx! {
        div { class: if compact { "ohead compact" } else { "ohead" },
            div { class: "oname",
                h2 { id: NAME_ELEMENT_ID, class: "mono", title: "{name}", "{name}" }
                if let Some(status) = status {
                    {status}
                }
                if let Some(badge) = badge {
                    span { class: "pbadge done fresh", i {} "{badge}" }
                }
            }
            if let Some(meta) = meta {
                {meta}
            }
        }
    }
}

/// The status badge of the object: a Pod ("CrashLoopBackOff · 38 restarts"), an
/// ExternalSecret, a store ("Ready · non"), a kind of the generic browser (the columns
/// of its row with a tone, or its `Ready` condition).
fn status_badge(view: &View, detail: &DetailView) -> Element {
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
            super::peek::badge(tone, &text)
        }
        DetailStatus::ExternalSecret { state } => super::peek::badge(
            super::tables::eso_state_tone(*state),
            &catalog.eso_state(*state),
        ),
        DetailStatus::Store { ready } => {
            let text = catalog.text(kd_api::catalog::condition_state_key(ready));
            super::peek::badge(condition_tone(ready), &format!("Ready · {text}"))
        }
        DetailStatus::None => match &detail.summary {
            DetailSummary::Resource(summary) => generic_badge(view, detail, summary),
            _ => rsx! {},
        },
    }
}

/// The badge of an object of the generic browser: the statuses of its row when the list
/// under the detail holds it (the sync and health of an Application, the `Ready` and
/// the expiry of a Certificate), else its `Ready` condition in its tone.
fn generic_badge(view: &View, detail: &DetailView, summary: &ResourceSummary) -> Element {
    let kind_view = Arc::clone(&view.frame.kind_view);
    if let Some(row) = super::peek::find_row(&kind_view.table, &detail.key, 0.0) {
        return super::peek::generic_badges(view, &kind_view, Some(row));
    }
    let ready = summary
        .conditions
        .iter()
        .find(|condition| condition.condition_type == "Ready");
    match ready {
        Some(ready) => {
            // A Certificate reads its `Ready` as a state ("Ready", "Not ready"), as in
            // its peek.
            let word = matches!(detail.key.kind, Kind::Resource(id) if id == kd_api::resources::cert_manager::certificates())
                .then(|| {
                    let raw = match ready.status {
                        ConditionState::True => "True",
                        ConditionState::False => "False",
                        ConditionState::Unknown => "Unknown",
                    };
                    super::why::status_word(view.catalog(), "Ready", raw)
                })
                .flatten();
            if let Some(word) = word {
                let tone = match summary.severity {
                    Severity::Failing => StatusTone::Critical,
                    Severity::Warning => StatusTone::Warning,
                    _ => condition_tone(&ready.status),
                };
                return super::peek::badge(tone, &word);
            }
            let text = view
                .catalog()
                .text(kd_api::catalog::condition_state_key(&ready.status));
            let tone = match summary.severity {
                Severity::Failing => StatusTone::Critical,
                Severity::Warning => StatusTone::Warning,
                _ => condition_tone(&ready.status),
            };
            super::peek::badge(tone, &format!("Ready · {text}"))
        }
        None => rsx! {},
    }
}

/// The tone of a condition status.
fn condition_tone(state: &ConditionState) -> StatusTone {
    match state {
        ConditionState::True => StatusTone::Good,
        ConditionState::False => StatusTone::Critical,
        ConditionState::Unknown => StatusTone::Done,
    }
}

/// One item of the meta line: a label in `--text-3` and its value in `--text-2` (mono
/// for a name), and its tooltip (the date and time of an age).
struct Meta {
    label: String,
    value: String,
    mono: bool,
    title: Option<String>,
}

/// The meta line: "Pod in payments", then the fields of the kind, then "Created 2h 41m
/// ago".
fn meta_line(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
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
                        mono: true,
                        title: None,
                    });
                }
                items.push(Meta {
                    label: catalog.text(list_keys::PEEK_READY),
                    value: catalog.ready(*ready),
                    mono: false,
                    title: None,
                });
            }
            (DetailSummary::ExternalSecret(summary), _) => {
                if let Some(store) = &summary.store {
                    items.push(Meta {
                        label: catalog.text(keys::DETAIL_STORE),
                        value: display_safe(&store.name).into_owned(),
                        mono: true,
                        title: None,
                    });
                }
                if !summary.target_secret.is_empty() {
                    items.push(Meta {
                        label: Kind::Secret.as_str().to_string(),
                        value: display_safe(&summary.target_secret).into_owned(),
                        mono: true,
                        title: None,
                    });
                }
                items.push(Meta {
                    label: catalog.text(list_keys::PEEK_LAST_SYNC),
                    value: catalog.last_success(summary.refresh_time, now),
                    mono: false,
                    title: summary.refresh_time.map(|at| catalog.date_time(at, now)),
                });
            }
            (DetailSummary::Store(summary), _) => {
                if let Some(provider) = &summary.provider {
                    items.push(Meta {
                        label: catalog.text(keys::DETAIL_PROVIDER),
                        value: display_safe(provider).into_owned(),
                        mono: true,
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
                mono: false,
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
                mono: false,
                title: Some(catalog.date_time(created, now)),
            });
        }
    }
    rsx! {
        div { class: "ometa",
            span { key: "in",
                for (index , (text , value)) in first.into_iter().enumerate() {
                    if value {
                        b { key: "{index}", "{text}" }
                    } else {
                        span { key: "{index}", "{text}" }
                    }
                }
            }
            for (index , item) in items.into_iter().enumerate() {
                span { key: "{index}", title: item.title,
                    if !item.label.is_empty() {
                        "{item.label} "
                    }
                    b { class: if item.mono { "mono" } else { "" }, "{item.value}" }
                }
            }
        }
    }
}

/// Whether the Why tab gets its red dot: the object fails (a failing Pod, an
/// ExternalSecret in error, a store not ready, a kind of the generic browser whose
/// severity fails), or the chain the app already holds for it has a cause.
pub fn why_failing(view: &View, detail: Option<&DetailView>) -> bool {
    // An Application or a Certificate: its "Why?" has a cause.
    if let Some(cause) = super::why::summary_has_cause(view) {
        return cause;
    }
    let failing = detail.is_some_and(|detail| match (&detail.header.status, &detail.summary) {
        (DetailStatus::Pod { severity, .. }, _) => *severity == Severity::Failing,
        (DetailStatus::ExternalSecret { state }, _) => {
            super::tables::eso_state_tone(*state) == StatusTone::Critical
        }
        (DetailStatus::Store { ready }, _) => *ready == ConditionState::False,
        (_, DetailSummary::Resource(summary)) => summary.severity == Severity::Failing,
        _ => false,
    });
    failing
        || known_detail_chain(view)
            .and_then(crate::peek::cause)
            .is_some()
}

/// The tabs of the object: Overview, Why (its red dot), Events (their count), Logs,
/// YAML.
fn tab_bar(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let catalog = view.catalog();
    let dot = why_failing(view, detail);
    let dot_label = catalog.text(dkeys::WHY_FAILING);
    let events = detail.map_or(0, |detail| detail.events.len());
    let tabs: Vec<Element> = state
        .tabs()
        .into_iter()
        .map(|tab| {
            let label = catalog.detail_tab(tab);
            let selected = tab == state.tab;
            let count =
                (tab == DetailTab::Events && events > 0).then(|| catalog.count(events as u64));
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

/// The content of the tab shown.
fn tab_body(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    match state.tab {
        DetailTab::Overview => match detail {
            Some(detail) => overview_tab(view, detail),
            None => rsx! {},
        },
        DetailTab::Events => match detail {
            Some(detail) => events_tab(view, detail),
            None => rsx! {},
        },
        // An Application or a Certificate: the shared "Why?" from its detail (nothing
        // asked for).
        DetailTab::Why if super::why::has_summary_why(&state.key) => super::why::tab(view),
        DetailTab::Why => match detail.map(|detail| &detail.summary) {
            // Any other kind of the generic browser: its owners, children and relations.
            Some(DetailSummary::Resource(summary)) => super::kinds::relations(view, summary),
            _ if matches!(state.key.kind, Kind::Resource(_)) => rsx! {},
            _ if !why_requested(&view.ui) => why_prompt(view),
            _ => super::why::tab(view),
        },
        DetailTab::Yaml => yaml_tab(view, state),
        DetailTab::Logs => super::logs_tab::render(view, state, detail),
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
fn section(title: String, link: Option<Element>, body: Element) -> Element {
    rsx! {
        div { class: "osec",
            div { class: "sec",
                span { "{title}" }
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

/// The "Overview" tab: the cause banner and what the kind has on the left; the related
/// objects, the properties and the labels on the right.
fn overview_tab(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    if detail.presence == DetailPresence::NotFound {
        let text = catalog.text(keys::DETAIL_NOT_FOUND);
        return rsx! {
            div { class: "detail-state", role: "status", "{text}" }
        };
    }
    let key = &detail.key;
    let banner =
        has_chain(key).then(|| super::cause::banner(view, key, super::cause::Place::Detail));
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
        // The key fields of its kind, the part of its group, its conditions.
        DetailSummary::Resource(summary) => rsx! {
            div { class: "osec ogeneric", {super::kinds::summary(view, summary)} }
        },
    };
    let events = latest_events(view, detail);
    let one_column = !layout::peek_docked(view.ui.window.width as f32);
    rsx! {
        div { class: if one_column { "ov one" } else { "ov" },
            div { class: "ov-main",
                if let Some(banner) = banner {
                    {banner}
                }
                {main}
                {events}
            }
            div { class: "ov-side",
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
            tone: if container.ready {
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
            tone: if *exit_code == 0 {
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
/// its tone, its last termination, and the raw message of its state with the names of
/// the objects the app holds as links.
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
    let tone = tone.css_class();
    rsx! {
        div { key: "{name}", class: "ctr",
            div { class: "top",
                span { class: "mono nm", "{name}" }
                if let Some(role) = role {
                    span { class: "tag start", "{role}" }
                }
                if let Some(image) = image {
                    span { class: "mono img", title: "{image}", "{image}" }
                }
                span { class: "{tone} cst",
                    i {}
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
            if let Some(message) = message {
                {super::peek::linked_message(view, pod, &message)}
            }
        }
    }
}

/// "Conditions": type in mono, a status dot, the reason, the time; the message of a
/// condition that is not true under it (its tooltip otherwise).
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
            let tone = condition_tone(&condition.status).css_class();
            let status = catalog.text(kd_api::catalog::condition_state_key(&condition.status));
            let reason = condition
                .reason
                .as_deref()
                .map_or_else(String::new, |reason| display_safe(reason).into_owned());
            let message = condition
                .message
                .as_deref()
                .map(|message| display_safe(message).into_owned());
            let shown_message = message
                .clone()
                .filter(|_| condition.status != ConditionState::True);
            let at = condition
                .last_transition_at
                .map_or_else(String::new, |at| catalog.date_time(at, view.frame.now));
            rsx! {
                div {
                    key: "{index}",
                    class: "cond",
                    title: message.clone().unwrap_or_default(),
                    span { class: "mono ct", "{kind}" }
                    span { class: "{tone}", i {} span { "{status}" } }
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
            &[("duration", &format::human_duration(millis))],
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

/// The keys of a Secret or a ConfigMap (names only, never a value). The keys of a
/// Secret each have "Révéler…" (only there, with its protected flow).
fn keys_part(view: &View, object: &ObjectKey, summary: &KeysSummary) -> Element {
    let catalog = view.catalog();
    let body = match &summary.keys {
        KeyList::Known(names) if object.kind == Kind::Secret && !names.is_empty() => {
            super::protected::secret_keys(view, object, names)
        }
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
    let style = event_count_style(view, shown);
    let rows: Vec<Element> = shown
        .iter()
        .enumerate()
        .map(|(index, event)| event_row(view, &detail.key, index, event))
        .collect();
    section(
        catalog.text(dkeys::LATEST_EVENTS),
        Some(link),
        rsx! {
            div { class: "evs", style: "{style}", {rows.into_iter()} }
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

/// The width of the count column of a list of Events (`--ev-cnt-w`): its widest count
/// in the language shown (12.5 px), at least 40 px, so that every row of the list keeps
/// the same columns.
fn event_count_style(view: &View, events: &[DetailEvent]) -> String {
    let widest = events
        .iter()
        .map(|event| ui_text_width(&event_count(view, event), 12.5, Weight::Regular) + 2.0)
        .fold(40.0, f64::max)
        .ceil();
    format!("--ev-cnt-w: {widest}px")
}

/// One Event: a warning icon for a Warning, the reason, the message with the names of
/// the objects the app holds as links, ×count, the age.
fn event_row(view: &View, owner: &ObjectKey, index: usize, event: &DetailEvent) -> Element {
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
                    {super::peek::linked_message(view, owner, &message)}
                }
            }
            span { class: "cnt", "{count}" }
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
    }
}

/// The related objects of a detail, from what the detail already holds: for a Pod its
/// owner (and the Deployment above a ReplicaSet when the index holds it), the Secrets
/// and ConfigMaps it references with the ExternalSecret that writes such a Secret, its
/// ServiceAccount and its Node; for an ExternalSecret its store, its Secret and the Pods
/// that use that Secret; for a kind of the generic browser its relations; for any other
/// kind its owner. The second value counts the objects left out.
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
                lines.push(RelatedLine {
                    kind: display_safe(&object.kind_name).into_owned(),
                    name,
                    key: object.key.clone(),
                });
            }
        }
        _ => {
            if let Some(owner) = owner {
                lines.push(related(view, &owner.kind, namespace, &owner.name));
            }
        }
    }
    if lines.len() > RELATED_SHOWN {
        more += (lines.len() - RELATED_SHOWN) as u64;
        lines.truncate(RELATED_SHOWN);
    }
    (lines, more)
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
                    *state = Some((display_safe(&entry.state).into_owned(), tone));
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
/// it): the name in mono 12 px (counted in the widest mono font, so that a cut name
/// never overflows its box) and the state in the UI font 12 px stay on one line when
/// they fit; else the name is cut in its middle down to [`RELATED_NAME_FLOOR`]
/// characters; else the state goes under the name, whole, and the name keeps the line.
pub fn fit_related(room: f64, name: &str, state: Option<&str>) -> RelatedFit {
    let chars = name.chars().count();
    let name_width = mono_fit_width(chars, 12.0);
    let cut = |width: f64| middle_truncate(name, mono_fit_chars(width, 12.0).max(8)).into_owned();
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
    let state_width = ui_text_width(state, 12.0, Weight::Regular) + 1.0;
    let left = room - RELATED_GAP - state_width;
    if name_width <= left {
        return RelatedFit {
            name: name.to_string(),
            state_below: false,
        };
    }
    if mono_fit_chars(left, 12.0) >= RELATED_NAME_FLOOR.min(chars) {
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

/// The width of the column of Related: the right column of the Overview, or the whole
/// page in one column (below the width where the peek docks) less its paddings.
fn related_column_width(view: &View) -> f64 {
    let window = view.ui.window.width as f32;
    if layout::peek_docked(window) {
        f64::from(layout::DETAIL_SIDE_WIDTH)
    } else {
        // The page paddings (24 px each side).
        f64::from(layout::main_panel_width(window)) - 48.0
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
    let body = if lines.is_empty() {
        let text = catalog.text(dkeys::RELATED_NONE);
        rsx! {
            p { class: "muted", "{text}" }
        }
    } else {
        let more = (more > 0).then(|| catalog.text_count(dkeys::RELATED_MORE, more, &[]));
        let kind_width = lines
            .iter()
            .map(|line| ui_text_width(&line.kind, 12.5, Weight::Regular) + 1.0)
            .fold(0.0, f64::max)
            .min(RELATED_KIND_MAX)
            .ceil();
        let room = related_column_width(view) - kind_width - RELATED_GAP;
        let style = format!("--rel-kind-w: {kind_width}px");
        let rows: Vec<Element> = lines
            .into_iter()
            .zip(states)
            .enumerate()
            .map(|(index, (line, state))| related_row(view, index, line, state, room))
            .collect();
        rsx! {
            div { class: "rels", style: "{style}",
                {rows.into_iter()}
                if let Some(more) = more {
                    p { class: "rel-more", "{more}" }
                }
            }
        }
    };
    section(catalog.text(dkeys::RELATED), None, body)
}

/// One related line, fitted in `room` pixels ([`fit_related`]).
fn related_row(
    view: &View,
    index: usize,
    line: RelatedLine,
    state: Option<(String, StatusTone)>,
    room: f64,
) -> Element {
    let catalog = view.catalog();
    let id = format!("{index}-{}-{}", line.kind, line.name);
    let open_view = view.clone();
    let title = catalog.text_with(
        list_keys::PEEK_LINK_TITLE,
        &[("object", &format!("{} {}", line.kind, line.name))],
    );
    let (state_text, tone) = match state {
        Some((text, tone)) => (Some(text), tone.css_class()),
        None => (None, ""),
    };
    // The name is the link: its distinctive end is kept when it is cut, and the state
    // goes under it rather than being cut.
    let fit = fit_related(room, &line.name, state_text.as_deref());
    let shown = fit.name;
    let class = if fit.state_below { "rel two" } else { "rel" };
    rsx! {
        div { key: "{id}", class: class,
            span { class: "kd", title: "{line.kind}", "{line.kind}" }
            if let Some(key) = line.key {
                a {
                    class: "rlink mono",
                    href: "#",
                    title: "{title}",
                    onclick: move |event: MouseEvent| {
                        event.prevent_default();
                        let key = key.clone();
                        open_view
                            .update(move |ui| {
                                let table = ui.active_table();
                                crate::keys::open_detail(ui, table, key, DetailTab::Overview)
                            })
                    },
                    "{shown}"
                }
            } else {
                span { class: "rname mono", title: "{line.name}", "{shown}" }
            }
            if let Some(text) = state_text {
                span { class: "{tone} rst", title: "{text}", span { "{text}" } }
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
    section(catalog.text(list_keys::PEEK_PROPERTIES), None, fields(list))
}

/// "Labels" (chips, mono) and the annotations, each when there are some.
fn labels_part(view: &View, metadata: &MetadataView) -> Element {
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

/// The "Events" tab: every event, newest first, in the rows of "Latest events".
fn events_tab(view: &View, detail: &DetailView) -> Element {
    let catalog = view.catalog();
    if detail.events.is_empty() {
        let text = catalog.text(keys::DETAIL_NO_EVENTS);
        return rsx! {
            div { class: "detail-state", role: "status", "{text}" }
        };
    }
    let style = event_count_style(view, &detail.events);
    let rows: Vec<Element> = detail
        .events
        .iter()
        .enumerate()
        .map(|(index, event)| event_row(view, &detail.key, index, event))
        .collect();
    rsx! {
        div { class: "evs all", style: "{style}", {rows.into_iter()} }
    }
}

// ------------------------------------------------------------------ YAML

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
            let action = catalog
                .action(*code, params, view.frame.now)
                .map(|action| display_safe(&action).into_owned());
            let code_text = code.as_str();
            rsx! {
                div { class: "detail-state failed", role: "status",
                    p { class: "fail-title", "{message}" }
                    if let Some(action) = action {
                        p { class: "selectable", "{action}" }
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
            let copy = catalog.text(keys::ACTION_COPY);
            let note = metadata_only.then(|| catalog.text(keys::YAML_METADATA_ONLY));
            let copy_view = view.clone();
            let lines = yaml_lines(text.as_str());
            rsx! {
                div { class: "yaml-bar",
                    span { class: "tag start", "{read_only}" }
                    if let Some(note) = note {
                        span { class: "note", "{note}" }
                    }
                    button {
                        class: "btn small copy",
                        r#type: "button",
                        onclick: move |_| copy_view.update(|_| vec![Effect::CopyYaml]),
                        "{copy}"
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
/// the script) inside the webview. Best effort: a webview that refuses leaves the text
/// selectable on screen.
pub fn copy_yaml() {
    super::banner::copy_element_text(YAML_ELEMENT_ID);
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
        assert_eq!(html.matches("class=\"rel\"").count(), 6, "{html}");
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
        assert_eq!(html.matches("class=\"rel\"").count(), 6);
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
        assert_eq!(html.matches("class=\"rel\"").count(), 0);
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

    #[test]
    fn the_namespace_crumb_gives_way_before_the_name_is_cut() {
        let name = "api-7d9f8c6b5-4xk2p";
        // Room for everything.
        let fit = fit_crumbs(900.0, "Pods", Some("payments"), name);
        assert_eq!(fit.name, name);
        assert!(fit.namespace);
        // A long name: the namespace shrinks first, the name stays whole.
        let long = "checkout-api-canary-7f9c4d8b6c-x2k8q-with-a-very-long-suffix";
        let width = 21.0 + 40.0 + 25.0 + 36.0 + 25.0 + mono_fit_width(long.chars().count(), 12.0);
        let fit = fit_crumbs(
            width + 1.0,
            "Pods",
            Some("payments-production-eu-west"),
            long,
        );
        assert_eq!(fit.name, long);
        assert!(fit.namespace);
        // Narrower: the name is cut in its middle, its end kept.
        let fit = fit_crumbs(320.0, "Pods", Some("payments"), long);
        assert!(fit.name.contains('…'), "{}", fit.name);
        assert!(fit.name.ends_with("suffix"), "{}", fit.name);
        assert!(fit.name.chars().count() < long.chars().count());
    }

    /// A related name cut to its room fits it as WebKit draws SF Mono (7.42 px at
    /// 12 px): one ellipsis, in its middle, its end kept; with a state too.
    #[test]
    fn a_cut_related_name_fits_its_box_in_the_widest_mono_font() {
        let name = "ip-10-0-3-17.eu-west-1.compute.internal";
        let sf_mono = |text: &str| text.chars().count() as f64 * 7.42;
        // The Node line of a 330 px column (kind "Node" and its gap), at 1 280 and
        // 1 440 px, and narrower rooms.
        for room in [225.0, 230.0, 260.0, 200.0, 160.0] {
            let fit = fit_related(room, name, None);
            assert!(sf_mono(&fit.name) <= room, "{room}: {}", fit.name);
            assert_eq!(fit.name.matches('…').count(), 1, "{}", fit.name);
            assert!(fit.name.ends_with("internal"), "{}", fit.name);
            assert!(!fit.state_below);
            // With a state that pushes it under the name: the name keeps the line.
            let fit = fit_related(room, name, Some("SchedulingDisabled"));
            assert!(sf_mono(&fit.name) <= room, "{room}: {}", fit.name);
        }
        // Whole when it fits in SF Mono.
        let whole = fit_related(sf_mono(name) + 1.0, name, None);
        assert_eq!(whole.name, name);
    }

    /// The name drawn in the breadcrumb of a rendered page.
    fn crumb_name(html: &str) -> String {
        let at = html.find("class=\"cb-name mono\"").expect("the name crumb");
        let start = at + html[at..].find('>').expect("its tag") + 1;
        let end = start + html[start..].find("</b>").expect("its end");
        html[start..end].to_string()
    }

    /// The breadcrumb counts every item of the right of the bar: with the chips of the
    /// stale watches and of the resync, the name is cut (in its middle, its end kept)
    /// where it is whole without them, and the crumbs never overlap the actions.
    #[test]
    fn the_crumbs_leave_room_for_every_chip_of_the_bar() {
        let long = "checkout-api-canary-7f9c4d8b6c-x2k8q-with-a-very-long-suffix";
        let detail = pod_with(|detail| {
            detail.key = ObjectKey::namespaced(Kind::Pod, "payments", long);
        });
        let key = detail.key.clone();
        let page = |fixture: crate::source::Fixture, width: f64| {
            let mut ui = fixture::detail_ui(key.clone(), DetailTab::Logs);
            ui.window.width = width;
            let mut dom = app(fixture, ui);
            let _ = dom.render_immediate_to_vec();
            dioxus_ssr::render(&dom)
        };
        let with_chips = fixture::detail_fixture(detail.clone());
        let html = page(with_chips, 1100.0);
        assert!(
            html.contains("chip-warn watches"),
            "the fixture has the chip"
        );
        let shown = crumb_name(&html);
        assert!(shown.contains('…'), "{shown}");
        assert!(shown.ends_with("suffix"), "{shown}");
        // Without the chips the same window has room for more of the name.
        let mut quiet = fixture::detail_fixture(detail);
        let mut pods = (*quiet.pods).clone();
        pods.sections.clear();
        quiet.pods = Arc::new(pods);
        let mut external_secrets = (*quiet.external_secrets).clone();
        external_secrets.sections.clear();
        quiet.external_secrets = Arc::new(external_secrets);
        quiet.status.lists.clear();
        let html = page(quiet, 1100.0);
        assert!(!html.contains("chip-warn watches"));
        assert!(!html.contains("class=\"resync\""));
        assert!(crumb_name(&html).chars().count() > shown.chars().count());
    }
}
