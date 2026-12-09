//! The bars of a list (Triage, frame A2): the saved-view tabs of the main bar (with
//! their counts) and the filter row under it (the tokens, the filter field with its
//! `/` keycap, the frozen-order pill and the sort label). The rules are in
//! [`crate::lists`].

use dioxus::prelude::*;
use kd_api::view::{ListView, SortSpec, TableId, ViewCounts};
use kd_api::{Command, Kind};
use kd_catalog::keys;
use kd_catalog::lists::{keys as list_keys, view_key};

use super::{View, icons};
use crate::keys::Effect;
use crate::lists::{has_tabs, set_view, shown_views};
use crate::state::{Region, Screen};

/// The counts of the views of the list shown, and the view the core applied: from the
/// view of its table (the generic table only while it shows the kind of the screen).
fn counts(view: &View) -> Option<ViewCounts> {
    match view.ui.screen {
        Screen::Issues | Screen::Overview => None,
        Screen::Pods => Some(view.frame.pods.view_counts),
        Screen::ExternalSecrets => Some(view.frame.external_secrets.view_counts),
        Screen::Argo | Screen::CertManager | Screen::Kind(_) => {
            let kind_view = &view.frame.kind_view;
            (kind_view.kind.is_some() && kind_view.kind == view.ui.screen.kind())
                .then_some(kind_view.table.view_counts)
        }
    }
}

/// The saved-view tabs of the list shown, for its main bar: "All", then each view with
/// its count (`--text-3`, 12 px); the active one on the white 5 % wash with a `--line`
/// ring. None on the dashboard, under a detail, or for a list with only "All".
pub fn view_tabs(view: &View) -> Option<Element> {
    if view.ui.detail.is_some() {
        return None;
    }
    let views = shown_views(&view.ui, &view.frame.kind_view);
    if !has_tabs(&views) {
        return None;
    }
    let counts = counts(view).unwrap_or_default();
    let catalog = view.catalog();
    let table = view.ui.active_table();
    let active = view.ui.table(table).view;
    let label = catalog.text(list_keys::VIEWS);
    let tabs: Vec<Element> = views
        .iter()
        .enumerate()
        .map(|(index, list_view)| {
            let list_view = *list_view;
            let name = catalog.text(view_key(list_view));
            let digit = (index < 4).then(|| (index + 1).to_string());
            let title = digit.map(|digit| {
                catalog.text_with(list_keys::VIEW_TITLE, &[("view", &name), ("key", &digit)])
            });
            let count = (list_view != ListView::All)
                .then(|| catalog.count(u64::from(counts.get(list_view))));
            let on = list_view == active;
            let class = if on { "vtab on" } else { "vtab" };
            let click_view = view.clone();
            rsx! {
                button {
                    key: "{list_view:?}",
                    class: class,
                    r#type: "button",
                    role: "tab",
                    title: title,
                    "aria-selected": if on { "true" } else { "false" },
                    onclick: move |_| click_view.update(move |ui| set_view(ui, table, list_view)),
                    span { class: "n", "{name}" }
                    if let Some(count) = count {
                        span { class: "c", "{count}" }
                    }
                }
            }
        })
        .collect();
    Some(rsx! {
        div {
            class: "vtabs",
            role: "tablist",
            "aria-label": "{label}",
            // A press on a tab must not start a window drag.
            onmousedown: move |event| event.stop_propagation(),
            {tabs.into_iter()}
        }
    })
}

/// What the filter row of a list needs to know.
pub struct FilterRow {
    /// The table.
    pub table: TableId,
    /// The kind has namespaces (the namespace token).
    pub namespaced: bool,
    /// The namespace picked, `None` for every namespace.
    pub namespace: Option<String>,
    /// The namespaces offered (sorted).
    pub namespaces: Vec<String>,
    /// The view the core applied (its "Status" token when it is not "All").
    pub view: ListView,
    /// "Sorted by severity", or the sort of a column.
    pub sort_label: String,
    /// Its tooltip: the whole order ("Sorted by severity, namespace, name").
    pub sort_title: String,
    /// The sort is the default one (a click on the label does nothing then).
    pub sort: SortSpec,
    /// "n updates · R to reorder" while the order is frozen with updates pending.
    pub pending: Option<String>,
    /// Another control after the filter field (the column toggle of a generic table).
    pub extra: Option<Element>,
}

/// The command that picks `namespace` in the namespace selector of `table`.
fn namespace_command(table: TableId, namespace: Option<String>) -> Command {
    match table {
        TableId::Resources => Command::SetKindNamespace { namespace },
        _ => Command::SetNamespace { table, namespace },
    }
}

/// The filter row (mockup `.fbar`, 44 px): the namespace token ("Namespace any ▾", its
/// native choice over it, × once a namespace is picked), the "Status" token of a saved
/// view (× goes back to "All"), the filter field ("Filter by name, namespace, status…"
/// and its `/` keycap), then on the right the frozen-order pill and the sort label (a
/// click goes back to the default sort). Nothing filters the list without a token or
/// the field showing it.
pub fn filter_row(view: &View, row: FilterRow) -> Element {
    let catalog = view.catalog();
    let table = row.table;
    let table_ui = view.ui.table(table);
    let focused = view.ui.focus == Region::Table && table_ui.filter_focused;
    let filter_class = if focused { "finput focus" } else { "finput" };
    let placeholder = catalog.text(keys::TABLE_FILTER_PLACEHOLDER);
    let draft = table_ui.filter_draft.clone();
    let namespace_word = catalog.text(list_keys::TOKEN_NAMESPACE);
    let any = catalog.text(list_keys::TOKEN_ANY);
    let all_namespaces = catalog.text(kd_catalog::kinds::keys::ALL_NAMESPACES);
    let choose = catalog.text(list_keys::TOKEN_CHOOSE_NAMESPACE);
    let current_namespace = row.namespace.clone().unwrap_or_default();
    let namespace_value = row
        .namespace
        .as_deref()
        .map(|namespace| crate::text::display_safe(namespace).into_owned())
        .unwrap_or_else(|| any.clone());
    let mut namespaces = row.namespaces.clone();
    // The namespace picked stays a choice when its last row went away.
    if !current_namespace.is_empty() && !namespaces.contains(&current_namespace) {
        namespaces.push(current_namespace.clone());
        namespaces.sort();
    }
    let remove = |filter: &str| catalog.text_with(list_keys::TOKEN_REMOVE, &[("filter", filter)]);
    let namespace_remove = remove(&format!("{namespace_word} {namespace_value}"));
    let status_word = catalog.text(list_keys::TOKEN_STATUS);
    let status = (row.view != ListView::All).then(|| {
        let name = catalog.text(view_key(row.view));
        let title = remove(&format!("{status_word} {name}"));
        (name, title)
    });
    let mut filter_handle = view.handles.filter;
    let input_view = view.clone();
    let focus_view = view.clone();
    let blur_view = view.clone();
    let sort_view = view.clone();
    let reorder_view = view.clone();
    let namespace_view = view.clone();
    let clear_namespace_view = view.clone();
    let clear_view_view = view.clone();
    let sort = row.sort;
    rsx! {
        div { class: "fbar",
            if row.namespaced {
                span {
                    class: if row.namespace.is_some() { "tok ns set" } else { "tok ns" },
                    title: "{choose}",
                    span { class: "k", "{namespace_word}" }
                    span { class: "v", "{namespace_value}" }
                    span { class: "x", {icons::chevron(12)} }
                    // The same choice as the selector it replaces, drawn as the token.
                    select {
                        class: "tok-select",
                        "aria-label": "{namespace_word}",
                        value: "{current_namespace}",
                        onchange: move |event| {
                            let value = event.value();
                            let namespace = (!value.is_empty()).then_some(value);
                            namespace_view
                                .update(move |_| {
                                    vec![Effect::Send {
                                        table,
                                        command: namespace_command(table, namespace),
                                    }]
                                })
                        },
                        option { value: "", selected: current_namespace.is_empty(), "{all_namespaces}" }
                        for namespace in namespaces {
                            option {
                                key: "{namespace}",
                                value: "{namespace}",
                                selected: namespace == current_namespace,
                                "{namespace}"
                            }
                        }
                    }
                    if row.namespace.is_some() {
                        button {
                            class: "x clear",
                            r#type: "button",
                            title: "{namespace_remove}",
                            "aria-label": "{namespace_remove}",
                            onclick: move |_| {
                                clear_namespace_view
                                    .update(move |_| {
                                        vec![Effect::Send {
                                            table,
                                            command: namespace_command(table, None),
                                        }]
                                    })
                            },
                            {icons::close(11)}
                        }
                    }
                }
            }
            if let Some((name, title)) = status {
                span { class: "tok status",
                    span { class: "k", "{status_word}" }
                    span { class: "v", "{name}" }
                    button {
                        class: "x clear",
                        r#type: "button",
                        title: "{title}",
                        "aria-label": "{title}",
                        onclick: move |_| {
                            clear_view_view.update(move |ui| set_view(ui, table, ListView::All))
                        },
                        {icons::close(11)}
                    }
                }
            }
            label { class: filter_class,
                {icons::search(14)}
                // The field is as wide as its placeholder (the sizer under it), so the
                // `/` keycap follows the text; it gives up width with an ellipsis.
                span { class: "fsize",
                    span { class: "sizer", "aria-hidden": "true", "{placeholder}" }
                    input {
                    r#type: "text",
                    value: "{draft}",
                    placeholder: "{placeholder}",
                    spellcheck: "false",
                    autocomplete: "off",
                    onmounted: move |event| filter_handle.set(Some(event.data())),
                    oninput: move |event| {
                        let text = event.value();
                        input_view
                            .update(move |ui| {
                                ui.table_mut(table).filter_draft = text.clone();
                                vec![Effect::Send {
                                    table,
                                    command: Command::SetFilter { table, text },
                                }]
                            })
                    },
                    onfocus: move |_| {
                        focus_view
                            .update(|ui| {
                                ui.focus = Region::Table;
                                ui.table_mut(table).filter_focused = true;
                                Vec::new()
                            })
                    },
                    onblur: move |_| {
                        blur_view
                            .update(|ui| {
                                ui.table_mut(table).filter_focused = false;
                                Vec::new()
                            })
                    },
                    }
                }
                span { class: "kbd", "/" }
            }
            {row.extra}
            div { class: "fbar-right",
                if let Some(pending) = row.pending {
                    span {
                        class: "frozen",
                        role: "status",
                        onclick: move |_| {
                            reorder_view
                                .update(|_| {
                                    vec![Effect::Send {
                                        table,
                                        command: Command::Reorder { table },
                                    }]
                                })
                        },
                        i {}
                        "{pending}"
                    }
                }
                button {
                    class: "sortlbl",
                    r#type: "button",
                    title: "{row.sort_title}",
                    onclick: move |_| {
                        sort_view
                            .update(move |_| {
                                if sort == SortSpec::default() {
                                    return Vec::new();
                                }
                                vec![Effect::Send {
                                    table,
                                    command: Command::SetSort {
                                        table,
                                        sort: SortSpec::default(),
                                    },
                                }]
                            })
                    },
                    "{row.sort_label}"
                }
            }
        }
    }
}

/// The empty state of a list whose saved view holds no row: "Nothing in “Failing”".
pub fn empty_view_text(view: &View, list_view: ListView) -> Option<String> {
    (list_view != ListView::All).then(|| {
        let catalog = view.catalog();
        catalog.text_with(
            list_keys::VIEW_EMPTY,
            &[("view", &catalog.text(view_key(list_view)))],
        )
    })
}

/// Whether a kind has namespaces (a Pod and an ExternalSecret do; a generic kind
/// says so in the kind list).
pub fn namespaced(view: &View, kind: Kind) -> bool {
    match kind {
        Kind::Resource(id) => view.frame.kinds.get(id).is_some_and(|kind| kind.namespaced),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dioxus::dioxus_core::ScopeId;
    use kd_api::chain::ChainDocument;
    use kd_api::resources::{KindCategory, KindList, KindView, ResourceId, ResourceKind};
    use kd_api::rows::PodRow;
    use kd_api::view::{TableSnapshot, ViewMarks};
    use kd_api::{DetailView, ObjectKey};
    use kd_catalog::Catalog;

    use super::*;
    use crate::fixture;
    use crate::source::Source;
    use crate::state::UiState;
    use crate::ui::{AppContext, Handles, WashTracker};

    /// What the test changes between two renders: the published views, the chain and
    /// the detail the host sent.
    #[derive(Clone)]
    struct Shown {
        pods: Rc<RefCell<TableSnapshot<PodRow>>>,
        kinds: Rc<RefCell<KindList>>,
        kind_view: Rc<RefCell<KindView>>,
        chain: Rc<RefCell<Option<ChainDocument>>>,
        detail: Rc<RefCell<Option<DetailView>>>,
    }

    /// A change of the UI state.
    type StateChange = Box<dyn Fn(&mut UiState)>;

    /// What the test changes in the UI state between two renders.
    #[derive(Clone)]
    struct Change(Rc<RefCell<Option<StateChange>>>);

    /// Draws a list as the window does: its view tabs, its page (filter row and
    /// table) and its peek, on what [`Shown`] holds, after the change in [`Change`].
    #[component]
    fn Harness() -> Element {
        let app = use_context::<AppContext>();
        let shown = use_context::<Shown>();
        let change = use_context::<Change>();
        let mut state = use_signal(|| app.initial.clone());
        if let Some(change) = change.0.borrow_mut().take() {
            state.with_mut(|ui| change(ui));
        }
        let handles = use_hook(Handles::new);
        let wash = use_hook(|| Rc::new(RefCell::new(WashTracker::default())));
        let mut data = app.source.initial_data();
        data.chain = shown.chain.borrow().clone().map(Box::new);
        data.detail = shown.detail.borrow().clone().map(Box::new);
        let host_data = use_signal(|| data.clone());
        let mut frame = app.source.frame();
        frame.pods = Arc::new(shown.pods.borrow().clone());
        frame.kinds = Arc::new(shown.kinds.borrow().clone());
        frame.kind_view = Arc::new(shown.kind_view.borrow().clone());
        let view = View {
            frame,
            ui: state(),
            data,
            host_data,
            app,
            state,
            handles,
            wash,
        };
        let page = match view.ui.screen {
            Screen::Kind(kind) => crate::ui::kinds::table::list_page(&view, kind),
            _ => crate::ui::tables::pods_screen(&view),
        };
        let peek = view
            .ui
            .peek_visible()
            .then(|| crate::ui::peek::render(&view, false));
        rsx! {
            div {
                {view_tabs(&view)}
                {page}
                {peek}
            }
        }
    }

    fn deployments() -> ResourceKind {
        let id = ResourceId::of("apps", "deployments");
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "Deployment".to_string(),
            group: "apps".to_string(),
            version: "v1".to_string(),
            plural: "deployments".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Workloads,
            dedicated_page: false,
        }
    }

    /// A harness on the Pods of screen 2 (nothing selected), in `ui`.
    fn harness(ui: UiState) -> (VirtualDom, Shown, Change) {
        let mut pods = fixture::screen_two_pods();
        pods.selected = None;
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: ui,
            downloads: None,
        };
        let shown = Shown {
            pods: Rc::new(RefCell::new(pods)),
            kinds: Rc::new(RefCell::new(KindList::default())),
            kind_view: Rc::new(RefCell::new(KindView::closed())),
            chain: Rc::new(RefCell::new(None)),
            detail: Rc::new(RefCell::new(None)),
        };
        let change = Change(Rc::new(RefCell::new(None)));
        let mut dom = VirtualDom::new(Harness)
            .with_root_context(context)
            .with_root_context(shown.clone())
            .with_root_context(change.clone());
        let _ = dom.rebuild_to_vec();
        (dom, shown, change)
    }

    /// Renders the harness again in place (a diff, as in the webview).
    fn rerender(dom: &mut VirtualDom) -> String {
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom)
    }

    fn set(change: &Change, apply: impl Fn(&mut UiState) + 'static) {
        *change.0.borrow_mut() = Some(Box::new(apply));
    }

    /// The tabs follow the counts the core publishes, and the active one the view
    /// picked, diffed in place; the tabs of a generic table appear with the views its
    /// kind announces (none before: a list with only "All" has no tabs).
    #[test]
    fn the_view_tabs_follow_their_counts_and_appear_in_place() {
        let (mut dom, shown, change) = harness(UiState::default());
        let first = rerender(&mut dom);
        assert!(first.contains("<span class=\"n\">En échec</span><span class=\"c\">0</span>"));
        let mut counts = ViewCounts::default();
        for marks in [
            ViewMarks::of(&[ListView::Failing, ListView::Restarting]),
            ViewMarks::of(&[ListView::Failing]),
            ViewMarks::of(&[ListView::Pending]),
        ] {
            counts.add(marks);
        }
        shown.pods.borrow_mut().view_counts = counts;
        set(&change, |ui| ui.pods.view = ListView::Failing);
        let counted = rerender(&mut dom);
        assert!(counted.contains("<span class=\"n\">En échec</span><span class=\"c\">2</span>"));
        assert!(counted.contains("<span class=\"n\">En attente</span><span class=\"c\">1</span>"));
        assert!(counted.contains("<span class=\"n\">Redémarrés</span><span class=\"c\">1</span>"));
        let active = counted.find("class=\"vtab on\"").expect("an active tab");
        assert!(counted[active..active + 300].contains(">En échec<"));

        // A generic kind: no tab while its kind announces no view, then its views.
        let kind = deployments();
        let id = kind.id;
        *shown.kinds.borrow_mut() = KindList {
            kinds: vec![kind],
            ..KindList::default()
        };
        {
            let mut kind_view = shown.kind_view.borrow_mut();
            kind_view.kind = Some(id);
        }
        set(&change, move |ui| ui.show_screen(Screen::Kind(id)));
        let none = rerender(&mut dom);
        assert!(!none.contains("class=\"vtabs\""), "only All: no tabs");
        {
            let mut kind_view = shown.kind_view.borrow_mut();
            kind_view.views = vec![ListView::Unavailable, ListView::Progressing];
            kind_view
                .table
                .view_counts
                .add(ViewMarks::of(&[ListView::Unavailable]));
        }
        let appeared = rerender(&mut dom);
        assert!(appeared.contains("class=\"vtabs\""));
        assert!(
            appeared.contains("<span class=\"n\">Indisponibles</span><span class=\"c\">1</span>")
        );
        assert!(appeared.contains("<span class=\"n\">En cours</span><span class=\"c\">0</span>"));
        // And it goes away again, in place.
        shown.kind_view.borrow_mut().views.clear();
        assert!(!rerender(&mut dom).contains("class=\"vtabs\""));
    }

    /// The token row: the namespace token is always there; a namespace picked adds its
    /// ×, a saved view adds its "Statut" token, and both go away, diffed in place.
    #[test]
    fn the_token_row_adds_and_removes_tokens_in_place() {
        let (mut dom, shown, _) = harness(UiState::default());
        let plain = rerender(&mut dom);
        assert_eq!(
            plain.matches("class=\"tok ").count(),
            1,
            "the namespace token"
        );
        assert!(!plain.contains("class=\"x clear\""));
        {
            let mut pods = shown.pods.borrow_mut();
            pods.namespace = Some("checkout".to_string());
            pods.view = ListView::Failing;
        }
        let filtered = rerender(&mut dom);
        assert!(filtered.contains("class=\"tok ns set\""));
        assert!(
            filtered.contains("<span class=\"k\">Statut</span><span class=\"v\">En échec</span>")
        );
        assert_eq!(filtered.matches("class=\"x clear\"").count(), 2);
        {
            let mut pods = shown.pods.borrow_mut();
            pods.view = ListView::All;
        }
        let one = rerender(&mut dom);
        assert!(!one.contains("class=\"tok status\""));
        assert_eq!(one.matches("class=\"x clear\"").count(), 1);
        shown.pods.borrow_mut().namespace = None;
        let back = rerender(&mut dom);
        assert!(!back.contains("class=\"x clear\""));
        assert!(back.contains("class=\"tok ns\""));
    }

    /// The peek moves from one object to another and swaps its content for the chain
    /// and back, diffed in place (its containers, its banner and its chain are keyed
    /// lists).
    #[test]
    fn the_peek_switches_objects_and_its_chain_view_in_place() {
        let mut ui = UiState::default();
        let pod = ObjectKey::namespaced(Kind::Pod, "checkout", fixture::SELECTED_POD);
        ui.peek.open = true;
        ui.peek.key = Some(pod.clone());
        let (mut dom, shown, change) = harness(ui);
        let content = rerender(&mut dom);
        assert!(content.contains("class=\"peek docked\""));
        assert!(content.contains(&format!("class=\"pname\" title=\"{}\"", pod.name)));
        assert!(
            !content.contains("class=\"pbanner\""),
            "no chain known: no banner"
        );

        // The chain of this Pod arrives (the user pressed `w` once): the banner reads it.
        let mut chain = fixture::s1_pod_chain();
        chain.start = pod.clone();
        *shown.chain.borrow_mut() = Some(chain);
        set(&change, |ui| ui.chain.start = ui.peek.key.clone());
        let banner = rerender(&mut dom);
        assert!(banner.contains("class=\"pbanner\""));
        assert!(banner.contains(">Bloqué par "));

        // Its detail arrives: its containers and their messages.
        let mut detail = fixture::pod_detail();
        detail.key = pod.clone();
        *shown.detail.borrow_mut() = Some(detail);
        let containers = rerender(&mut dom);
        assert!(containers.contains("class=\"pctrs\""));

        // `w`: the chain view, then back.
        set(&change, |ui| ui.chain.open = true);
        let chain_view = rerender(&mut dom);
        assert!(chain_view.contains("class=\"chain inpeek\""));
        assert!(!chain_view.contains("class=\"pctrs\""));
        set(&change, |ui| ui.chain.open = false);
        let back = rerender(&mut dom);
        assert!(back.contains("class=\"pctrs\"") && !back.contains("chain inpeek"));

        // Another object: its own name, no banner, no containers of the other one.
        let other = ObjectKey::namespaced(Kind::Pod, "batch", "report-29384710-abcde");
        let other_key = other.clone();
        set(&change, move |ui| crate::peek::follow(ui, &other_key));
        let moved = rerender(&mut dom);
        assert!(moved.contains(&format!("title=\"{}\"", other.name)));
        assert!(!moved.contains("class=\"pbanner\"") && !moved.contains("class=\"pctrs\""));
        // And back to the first, with its chain view.
        let first = pod.clone();
        set(&change, move |ui| {
            crate::peek::follow(ui, &first);
            ui.chain.open = true;
        });
        assert!(rerender(&mut dom).contains("class=\"chain inpeek\""));
    }
}
