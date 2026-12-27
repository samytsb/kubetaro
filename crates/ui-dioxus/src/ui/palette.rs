//! The command palette (⌘K), drawn: a slab at the top left of the page, without a scrim, so
//! that the page stays in sight beside it. A clear sheet under it takes the click outside;
//! the context switcher, the language button and the pill of the top bar stay above, as for
//! the dialogs.
//!
//! The field with the search icon, the context and the namespace scope as two chips on
//! its right; the groups of rows ([`crate::palette::rows`]); the footer of its keys.
//! A row: its icon (the one its kind has in the sidebar), its name (the chars the query
//! matched underlined), "Kind · namespace" in secondary text, the state in the color of its
//! status at the right, its own keys, and the ↵ keycap on the highlighted row (only
//! there: Enter runs the highlighted row; a disabled row has none). Every item of the
//! list is a keyed element (group headings included).
//!
//! The objects come from the index the host builds from what it already holds
//! ([`kd_shell::palette`], read through [`crate::source::Source::palette`]); matching
//! runs here, on the UI thread, cached per index and query.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use dioxus::prelude::*;
use kd_api::resources::{ResourceKind, argo, cert_manager};
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_catalog::keys;
use kd_catalog::overview::keys as ov_keys;
use kd_shell::palette::{PaletteEntry, PaletteIndex};
use kd_tokens::room::Light;

use super::icons::frame::FrameIcon;
use super::sidebar::{Count, entry_label, screen_count};
use super::{View, icons};
use crate::matcher::{self, Found};
use crate::palette::{
    ActionItem, ContextItem, GoToItem, Group, NamespaceTarget, PaletteMode, PaletteRow,
    RESOURCE_LIMIT, RowAction, RowSources, close_palette, cursor, highlight, list_screen,
    open_sheet_from_palette, run_row, set_query,
};
use crate::shortcuts::Stroke;
use crate::state::Screen;
use crate::text::display_safe;

/// The id of the list (the field names its highlighted row).
const LIST_ID: &str = "palette-list";

/// A screen of "Aller à" as drawn.
struct GoToView {
    item: GoToItem,
    icon: FrameIcon,
    count: Option<Count>,
    keys: &'static [Stroke],
}

/// An action of "Actions" as drawn.
struct ActionView {
    item: ActionItem,
    icon: fn(u32) -> Element,
    sub: Option<String>,
    keys: &'static [Stroke],
}

/// Everything the palette shows in one render, and its rows for the keys.
pub struct Model {
    /// The host index.
    pub index: Arc<PaletteIndex>,
    /// The objects found for the query.
    pub found: Vec<Found>,
    /// The rows, in order.
    pub rows: Vec<PaletteRow>,
    go_to: Vec<GoToView>,
    actions: Vec<ActionView>,
    namespaces: NamespaceTarget,
}

/// The last match: the index it ran on (held weakly: a live index is never mistaken
/// for another), the query, what it found.
struct LastMatch {
    index: Weak<PaletteIndex>,
    query: String,
    found: Vec<Found>,
}

thread_local! {
    static FOUND: RefCell<Option<LastMatch>> = const { RefCell::new(None) };
}

/// The best objects of `index` for `query` (normalized), from the cache when the index
/// and the query did not change since the last render.
pub fn found_for(index: &Arc<PaletteIndex>, query: &str) -> Vec<Found> {
    let cached = FOUND.with(|cache| {
        cache.borrow().as_ref().and_then(|last| {
            let same = last
                .index
                .upgrade()
                .is_some_and(|held| Arc::ptr_eq(&held, index));
            (same && last.query == query).then(|| last.found.clone())
        })
    });
    if let Some(found) = cached {
        return found;
    }
    let found = matcher::best(&index.entries, query, RESOURCE_LIMIT);
    FOUND.with(|cache| {
        *cache.borrow_mut() = Some(LastMatch {
            index: Arc::downgrade(index),
            query: query.to_string(),
            found: found.clone(),
        });
    });
    found
}

/// The model of the palette in `view`.
pub fn model(view: &View) -> Model {
    let index = view.app.source.palette();
    let query = matcher::normalize(&view.ui.palette.query);
    let found = if view.ui.palette.mode == PaletteMode::Search {
        found_for(&index, &query)
    } else {
        Vec::new()
    };
    let go_to = go_to_items(view);
    let actions = action_items(view);
    let namespaces = namespace_target(view);
    let go_to_items: Vec<GoToItem> = go_to.iter().map(|item| item.item.clone()).collect();
    let action_items: Vec<ActionItem> = actions.iter().map(|item| item.item.clone()).collect();
    let kinds = Arc::clone(&view.frame.kinds);
    let frame = view.frame.clone();
    let protected = view.data.protected.clone();
    let list_of = move |key: &ObjectKey| list_screen(key, &kinds);
    // The gate of the action bar of the drawer: the palette cannot drift from it.
    let block = move |key: &ObjectKey, action: crate::actions::ObjectAction| {
        crate::actions::block(&frame, &protected, key, action)
    };
    // The state of the action bar of the drawer too.
    let state_frame = view.frame.clone();
    let detail = view.data.detail.clone();
    let state =
        move |key: &ObjectKey| crate::actions::state_of(&state_frame, detail.as_deref(), key);
    let issues = view.data.issues.as_deref();
    let in_problem = |key: &ObjectKey| crate::incident::issue_about(issues, key).is_some();
    let contexts: Vec<ContextItem> = view
        .frame
        .contexts
        .iter()
        .map(|context| ContextItem {
            name: context.name.clone(),
            host: context.server.clone(),
        })
        .collect();
    let rows = crate::palette::rows(
        &view.ui.palette,
        &RowSources {
            index: &index,
            found: &found,
            go_to: &go_to_items,
            actions: &action_items,
            namespaces: &namespaces,
            list_of: &list_of,
            block: &block,
            state: &state,
            in_problem: &in_problem,
            contexts: &contexts,
            all_contexts: view.frame.no_context(),
        },
    );
    Model {
        index,
        found,
        rows,
        go_to,
        actions,
        namespaces,
    }
}

/// The screens of "Aller à": every entry of the sidebar ([`super::kinds::tree`]), in
/// its order, with its count and its G keys: the dashboard, Issues, every kind the user
/// can list, the port-forwards. With an empty query only the suggested ones show: the
/// dashboard, Issues, what changed, Pods, Deployments, External Secrets, Applications and
/// Certificates when served, the port-forwards while there is one, running or used
/// before. The page before an upgrade, "Compare" and "All my clusters", which have no entry,
/// come last, and that of the scans where no scanner writes reports. None before the first
/// pick (no context open).
fn go_to_items(view: &View) -> Vec<GoToView> {
    if view.frame.no_context() {
        return Vec::new();
    }
    let deployments = crate::overview::kinds::deployments();
    let status = &view.frame.status;
    let forwards = !status.forwards.is_empty() || !status.saved_forwards.is_empty();
    let scanned = kd_api::scans::ScanTools::of(&view.frame.kinds).images;
    super::kinds::tree(&view.frame.kinds)
        .iter()
        .flat_map(|section| {
            section
                .entries
                .iter()
                .map(|entry| (section.category, entry))
        })
        .map(|(category, entry)| {
            let screen = entry.screen;
            let (keys, suggested): (&'static [Stroke], bool) = match screen {
                Screen::Overview => (&[Stroke::Char("G"), Stroke::Char("O")], true),
                Screen::Issues => (&[Stroke::Char("G"), Stroke::Char("I")], true),
                Screen::Changes => (&[Stroke::Char("G"), Stroke::Char("C")], true),
                // The last three are not in the sidebar (see below).
                Screen::Access
                | Screen::Sizing
                | Screen::Scans
                | Screen::Compliance
                | Screen::Talk
                | Screen::Upgrade
                | Screen::Compare
                | Screen::Clusters => (&[], false),
                Screen::Pods => (&[Stroke::Char("G"), Stroke::Char("P")], true),
                Screen::ExternalSecrets => (&[Stroke::Char("G"), Stroke::Char("E")], true),
                Screen::PortForwards => (&[], forwards),
                Screen::Kind(id) => (
                    &[],
                    id == argo::applications()
                        || id == cert_manager::certificates()
                        || id == deployments,
                ),
            };
            GoToView {
                item: GoToItem {
                    screen,
                    label: entry_label(view, entry),
                    suggested,
                },
                icon: FrameIcon::of_entry(screen, entry.kind, category),
                count: screen_count(view, screen),
                keys,
            }
        })
        // The pages the sidebar does not have.
        .chain(
            [
                (
                    Screen::Upgrade,
                    kd_catalog::upgrade::keys::TITLE,
                    FrameIcon::Upgrade,
                    &[][..],
                ),
                (
                    Screen::Compare,
                    kd_catalog::compare::keys::TITLE,
                    FrameIcon::Compare,
                    &[][..],
                ),
                (
                    Screen::Clusters,
                    kd_catalog::clusters::keys::TITLE,
                    FrameIcon::Clusters,
                    &[Stroke::Char("G"), Stroke::Char("A")][..],
                ),
            ]
            .into_iter()
            // It has its entry where a scanner writes reports.
            .chain((!scanned).then_some((
                Screen::Scans,
                kd_catalog::scans::keys::TITLE,
                FrameIcon::Scans,
                &[][..],
            )))
            .map(|(screen, title, icon, keys)| GoToView {
                item: GoToItem {
                    screen,
                    label: view.catalog().text(title),
                    suggested: false,
                },
                icon,
                count: None,
                keys,
            }),
        )
        .collect()
}

/// The actions of "Actions": the context, the namespace, a kubeconfig file, the
/// assistant and its settings, the diagnostic report, the language, the light, the
/// shortcuts sheet. Before the first pick, only those that need no cluster: the context, a
/// kubeconfig file, the language, the light, the shortcuts sheet.
fn action_items(view: &View) -> Vec<ActionView> {
    let catalog = view.catalog();
    let contexts = u64::try_from(view.frame.contexts.len()).unwrap_or(u64::MAX);
    let no_context = view.frame.no_context();
    let all = vec![
        ActionView {
            item: ActionItem {
                action: RowAction::SwitchContext,
                label: catalog.text(keys::PALETTE_SWITCH_CONTEXT),
            },
            icon: |size| FrameIcon::Cluster.draw(size),
            sub: Some(catalog.text_count(
                keys::PALETTE_CONTEXTS,
                contexts,
                &[("count", &catalog.count(contexts))],
            )),
            keys: &[Stroke::Command("O")],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::SwitchNamespace,
                label: catalog.text(keys::PALETTE_SWITCH_NAMESPACE),
            },
            icon: |size| FrameIcon::Namespaces.draw(size),
            sub: None,
            keys: &[Stroke::CommandShift("N")],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::Create,
                label: catalog.text(kd_catalog::create::keys::ACTION),
            },
            icon: icons::file_plus,
            sub: None,
            keys: &[],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::OpenKubeconfigFile,
                label: catalog.text(keys::CONTEXT_OPEN_FILE),
            },
            icon: icons::file_text,
            sub: None,
            keys: &[],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::Assistant,
                label: catalog.text(keys::ASSISTANT_TITLE),
            },
            icon: |size| FrameIcon::Assistant.draw(size),
            sub: Some(catalog.text(keys::ASSISTANT_PALETTE_HINT)),
            keys: &[Stroke::Command("J")],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::AssistantSettings,
                label: catalog.text(keys::ASSISTANT_SETTINGS_ACTION),
            },
            icon: icons::gear,
            sub: None,
            keys: &[],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::PrometheusHistory,
                label: catalog.text(kd_catalog::usage_history::keys::SETTING),
            },
            icon: icons::gear,
            sub: None,
            keys: &[],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::Diagnostic,
                label: catalog.text(keys::SIDEBAR_DIAGNOSTIC),
            },
            icon: icons::clipboard,
            sub: None,
            keys: &[],
        },
        ActionView {
            item: ActionItem {
                action: RowAction::Language,
                label: catalog.text(keys::PALETTE_LANGUAGE),
            },
            icon: |size| FrameIcon::Language.draw(size),
            sub: Some(crate::language::button_code(view.ui.language)),
            keys: &[],
        },
        light_action(view, None),
        light_action(view, Some(Light::Day)),
        light_action(view, Some(Light::Night)),
        ActionView {
            item: ActionItem {
                action: RowAction::Shortcuts,
                label: catalog.text(keys::SHORTCUTS_TITLE),
            },
            icon: icons::keyboard,
            sub: None,
            keys: &[Stroke::Char("?")],
        },
    ];
    all.into_iter()
        .filter(|item| {
            !no_context
                || !matches!(
                    item.item.action,
                    RowAction::SwitchNamespace
                        | RowAction::Create
                        | RowAction::Diagnostic
                        | RowAction::Assistant
                        | RowAction::AssistantSettings
                        | RowAction::PrometheusHistory
                )
        })
        .collect()
}

/// A choice of the mode (O7): automatic (`None`), light or dark. The one in force says so.
fn light_action(view: &View, choice: Option<Light>) -> ActionView {
    let catalog = view.catalog();
    let light = &view.ui.light;
    ActionView {
        item: ActionItem {
            action: RowAction::Light(choice),
            label: catalog.text(match choice {
                None => keys::PALETTE_LIGHT_AUTO,
                Some(Light::Day) => keys::PALETTE_LIGHT_DAY,
                Some(Light::Night) => keys::PALETTE_LIGHT_NIGHT,
            }),
        },
        // Automatic has the icon of the mode there is now.
        icon: match choice.unwrap_or(light.shown()) {
            Light::Day => |size| FrameIcon::Sun.draw(size),
            Light::Night => |size| FrameIcon::Moon.draw(size),
        },
        sub: (light.chosen == choice).then(|| catalog.text(keys::PALETTE_LIGHT_CURRENT)),
        keys: &[],
    }
}

/// Whether the screen shown has the namespace token (the namespaced lists and Issues), under
/// a detail too: not the dashboard, the page of the port-forwards, a kind without
/// namespaces, nor a page that has it in another state ([`crate::lists::token_of_page`]).
fn has_namespace_token(view: &View) -> bool {
    let namespaced = match view.ui.screen {
        Screen::Kind(id) => view.frame.kinds.get(id).map(|kind| kind.namespaced),
        _ => crate::lists::token_of_page(&view.ui),
    };
    crate::lists::shows_namespace_token(view.ui.screen, false, namespaced)
}

/// The namespaces the token of the list shown offers (the same on every list,
/// [`crate::lists::namespace_choices`]); none under a detail or on a screen
/// without the token.
pub fn namespace_target(view: &View) -> NamespaceTarget {
    if view.ui.list_covered() || !has_namespace_token(view) {
        return NamespaceTarget::None;
    }
    NamespaceTarget::List(crate::lists::namespace_choices(
        &view.frame,
        &view.ui.namespace,
    ))
}

/// The title of the list shown, for "Namespace de <list>".
fn list_title(view: &View) -> String {
    let catalog = view.catalog();
    match view.ui.screen {
        Screen::Issues => catalog.text(kd_catalog::issues::keys::TITLE),
        Screen::Changes => catalog.text(kd_catalog::changes::keys::TITLE),
        Screen::Access => catalog.text(kd_catalog::rights::keys::TITLE),
        Screen::Sizing => catalog.text(kd_catalog::sizing::keys::TITLE),
        Screen::Scans => catalog.text(kd_catalog::scans::keys::TITLE),
        Screen::Compliance => catalog.text(kd_catalog::compliance::keys::TITLE),
        Screen::Talk => catalog.text(kd_catalog::talk::keys::TITLE),
        Screen::Upgrade => catalog.text(kd_catalog::upgrade::keys::TITLE),
        Screen::Compare => catalog.text(kd_catalog::compare::keys::TITLE),
        Screen::Clusters => catalog.text(kd_catalog::clusters::keys::TITLE),
        Screen::Overview => catalog.text(ov_keys::NAV),
        Screen::Pods => catalog.text(keys::NAV_PODS),
        Screen::ExternalSecrets => catalog.text(keys::NAV_EXTERNAL_SECRETS),
        Screen::PortForwards => catalog.text(keys::PORT_FORWARD_SECTION),
        Screen::Kind(id) => view
            .frame
            .kinds
            .get(id)
            .map(|kind| catalog.kind_label(kind))
            .unwrap_or_default(),
    }
}

/// The namespace scope of the list shown, as its token reads: the one namespace
/// picked for every list, "3 namespaces", or "Tous les namespaces" (also on a screen
/// without the namespace token).
fn namespace_scope(view: &View) -> String {
    if !has_namespace_token(view) {
        return view.catalog().text(kd_catalog::kinds::keys::ALL_NAMESPACES);
    }
    let catalog = view.catalog();
    super::lists::namespace_value(catalog, &view.ui.namespace)
        .unwrap_or_else(|| catalog.text(kd_catalog::kinds::keys::ALL_NAMESPACES))
}

/// The name of the kind of `key`: the engine kinds by their name, a kind of the generic
/// browser by the kind the cluster serves.
fn kind_name(view: &View, key: &ObjectKey) -> String {
    match key.kind {
        Kind::Resource(id) => view
            .frame
            .kinds
            .get(id)
            .map(|kind: &ResourceKind| kind.name.clone())
            .unwrap_or_else(|| Kind::Resource(id).as_str().to_string()),
        kind => kind.as_str().to_string(),
    }
}

/// The CSS class of a state: its status color.
fn tone_class(severity: Severity) -> &'static str {
    match severity {
        Severity::Failing => "st bad",
        Severity::Warning => "st warn",
        _ => "st ok",
    }
}

/// The keycaps of some strokes, one for each key.
fn keycaps(view: &View, strokes: &[Stroke]) -> Element {
    let caps: Vec<Element> = strokes
        .iter()
        .flat_map(|stroke| view.caps(*stroke))
        .enumerate()
        .map(|(position, cap)| {
            rsx! {
                span { key: "{position}", class: "kbd", "{cap}" }
            }
        })
        .collect();
    rsx! {
        {caps.into_iter()}
    }
}

/// A stable key of a row in the list.
pub fn row_key(row: &PaletteRow) -> String {
    let object = |key: &ObjectKey| {
        format!(
            "{}/{}/{}",
            match key.kind {
                Kind::Resource(id) => format!("r{}", id.0),
                kind => kind.as_str().to_string(),
            },
            key.namespace.as_deref().unwrap_or(""),
            key.name
        )
    };
    match (&row.group, &row.action) {
        (Group::Resources, RowAction::Open(key)) => format!("res-{}", object(key)),
        (_, RowAction::Open(key)) => format!("open-{}", object(key)),
        (_, RowAction::Why(key)) => format!("why-{}", object(key)),
        (_, RowAction::Logs(key)) => format!("logs-{}", object(key)),
        (_, RowAction::Shell(key)) => format!("shell-{}", object(key)),
        (_, RowAction::ShowValues(key)) => format!("values-{}", object(key)),
        (_, RowAction::CopyChain(key)) => format!("copy-{}", object(key)),
        (_, RowAction::Incident(key)) => format!("incident-{}", object(key)),
        (_, RowAction::PortForward(key)) => format!("forward-{}", object(key)),
        (_, RowAction::Scale(key)) => format!("scale-{}", object(key)),
        (_, RowAction::Restart(key)) => format!("restart-{}", object(key)),
        (_, RowAction::Ask(key, action)) => format!("{action:?}-{}", object(key)),
        (_, RowAction::Edit(key)) => format!("edit-{}", object(key)),
        (_, RowAction::Delete(key)) => format!("delete-{}", object(key)),
        (_, RowAction::GoTo(screen)) => format!("go-{screen:?}"),
        (_, RowAction::SwitchContext) => "context".to_string(),
        (_, RowAction::OpenContext(name)) => format!("ctx-{name}"),
        (_, RowAction::OpenKubeconfigFile) => "kubeconfig-file".to_string(),
        (_, RowAction::Create) => "create".to_string(),
        (_, RowAction::Language) => "language".to_string(),
        (_, RowAction::Light(None)) => "light-auto".to_string(),
        (_, RowAction::Light(Some(light))) => format!("light-{}", light.code()),
        (_, RowAction::SwitchNamespace) => "namespace".to_string(),
        (_, RowAction::Diagnostic) => "diagnostic".to_string(),
        (_, RowAction::Shortcuts) => "shortcuts".to_string(),
        (_, RowAction::Assistant) => "assistant".to_string(),
        (_, RowAction::AssistantSettings) => "assistant-settings".to_string(),
        (_, RowAction::PrometheusHistory) => "prometheus-history".to_string(),
        (_, RowAction::Namespace(None)) => "ns-*".to_string(),
        (_, RowAction::Namespace(Some(namespace))) => format!("ns-{namespace}"),
    }
}

/// The palette, when open: the clear sheet under it and its panel.
pub fn render(view: &View) -> Element {
    let catalog = view.catalog();
    let model = model(view);
    let palette = &view.ui.palette;
    let cursor = cursor(palette, &model.rows);
    let placeholder = catalog.text(match palette.mode {
        PaletteMode::Search => keys::PALETTE_PLACEHOLDER,
        PaletteMode::Namespace => keys::PALETTE_NAMESPACE_PLACEHOLDER,
    });
    let title = catalog.text(keys::SIDEBAR_SEARCH);
    let context = view
        .frame
        .context_name()
        .map(|name| display_safe(name).into_owned())
        .unwrap_or_default();
    let scope = namespace_scope(view);
    let query = palette.query.clone();
    let active = (!model.rows.is_empty()).then(|| format!("palette-row-{cursor}"));
    let items = list_items(view, &model, cursor);
    let empty = empty_text(view, &model);
    // ⇥ and ⌘↵ act on an object row: their hints show only when one is listed.
    let objects = model.rows.iter().any(|row| row.object.is_some());
    let footer = footer(view, objects);
    let outside_view = view.clone();
    let input_view = view.clone();
    let mut input_handle = view.handles.palette_input;
    let mut list_handle = view.handles.palette_list;
    rsx! {
        div {
            class: "palette-catcher",
            "aria-hidden": "true",
            onclick: move |_| outside_view.update(close_palette),
        }
        div {
            class: "palette on-slab",
            role: "dialog",
            "aria-modal": "true",
            "aria-label": "{title}",
            div { class: "palette-in",
                {FrameIcon::Search.draw(17)}
                input {
                    r#type: "text",
                    value: "{query}",
                    placeholder: "{placeholder}",
                    "aria-label": "{placeholder}",
                    spellcheck: "false",
                    autocomplete: "off",
                    role: "combobox",
                    "aria-expanded": "true",
                    "aria-controls": LIST_ID,
                    "aria-activedescendant": active,
                    onmounted: move |event| {
                        let element = event.data();
                        input_handle.set(Some(element.clone()));
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    oninput: move |event| {
                        let text = event.value();
                        input_view
                            .update(move |ui| {
                                set_query(ui, text);
                                Vec::new()
                            });
                    },
                }
                div { class: "palette-scope",
                    if !context.is_empty() {
                        span { class: "pchip", title: "{context}", "{context}" }
                    }
                    span { class: "pchip", title: "{scope}", "{scope}" }
                }
            }
            div {
                id: LIST_ID,
                class: "palette-list",
                role: "listbox",
                onmounted: move |event| list_handle.set(Some(event.data())),
                if let Some(empty) = empty {
                    div { class: "palette-empty", "{empty}" }
                }
                {items.into_iter()}
            }
            {footer}
        }
    }
}

/// The text shown when there is nothing to list (or the index is not there yet).
fn empty_text(view: &View, model: &Model) -> Option<String> {
    let catalog = view.catalog();
    let palette = &view.ui.palette;
    if palette.mode == PaletteMode::Namespace {
        return match &model.namespaces {
            NamespaceTarget::None => Some(catalog.text(keys::PALETTE_NO_NAMESPACE)),
            NamespaceTarget::List(_) if model.rows.is_empty() => {
                Some(catalog.text_with(keys::PALETTE_NO_RESULT, &[("query", palette.query.trim())]))
            }
            NamespaceTarget::List(_) => None,
        };
    }
    let query = palette.query.trim();
    if query.is_empty() {
        return None;
    }
    if model.index.revision == 0 && model.found.is_empty() {
        return Some(catalog.text(keys::PALETTE_INDEXING));
    }
    model
        .rows
        .is_empty()
        .then(|| catalog.text_with(keys::PALETTE_NO_RESULT, &[("query", query)]))
}

/// The keyed items of the list: a heading before each group, then its rows.
fn list_items(view: &View, model: &Model, cursor: usize) -> Vec<Element> {
    let catalog = view.catalog();
    // The look-alike contexts, over the whole list (not the rows the query leaves).
    let twins = crate::picker::look_alikes(&view.frame.contexts);
    let mut items = Vec::new();
    let mut last_group = None;
    for (position, row) in model.rows.iter().enumerate() {
        if last_group != Some(row.group) {
            last_group = Some(row.group);
            let heading = match row.group {
                Group::Resources => catalog.text(keys::PALETTE_GROUP_RESOURCES),
                Group::ActionsOn => {
                    let name = row
                        .object
                        .as_ref()
                        .map(|key| display_safe(&key.name).into_owned())
                        .unwrap_or_default();
                    catalog.text_with(keys::PALETTE_GROUP_ACTIONS_ON, &[("name", &name)])
                }
                Group::GoTo => catalog.text(keys::PALETTE_GROUP_GO_TO),
                Group::Contexts => catalog.text(keys::CONTEXT_TITLE),
                Group::Actions => catalog.text(keys::PALETTE_GROUP_ACTIONS),
                Group::Namespaces => catalog.text_with(
                    keys::PALETTE_GROUP_NAMESPACES,
                    &[("list", &list_title(view))],
                ),
            };
            let key = format!("g-{:?}", row.group);
            items.push(rsx! {
                div { key: "{key}", class: "palette-group", role: "presentation", "{heading}" }
            });
        }
        let twin =
            matches!(&row.action, RowAction::OpenContext(name) if twins.contains(name.as_str()));
        items.push(row_element(
            view,
            model,
            row,
            position,
            position == cursor,
            twin,
        ));
    }
    items
}

/// One row (`twin`: a context whose name looks the same as another's).
fn row_element(
    view: &View,
    model: &Model,
    row: &PaletteRow,
    position: usize,
    highlighted: bool,
    twin: bool,
) -> Element {
    let catalog = view.catalog();
    let key = row_key(row);
    let mut class = String::from("prow");
    if highlighted {
        class.push_str(" on");
    }
    if row.disabled.is_some() {
        class.push_str(" disabled");
    }
    let id = format!("palette-row-{position}");
    let selected = if highlighted { "true" } else { "false" };
    let disabled = if row.disabled.is_some() {
        "true"
    } else {
        "false"
    };
    let enter = highlighted && row.disabled.is_none();
    let body = row_body(view, model, row, enter, twin);
    let row_id = row.id();
    let reason = row
        .disabled
        .as_ref()
        .map(|(code, params)| catalog.message(*code, params, view.frame.now));
    let click_view = view.clone();
    let hover_view = view.clone();
    let clicked = row.clone();
    let mut rows_handle = view.handles.palette_rows;
    let mount_key = key.clone();
    rsx! {
        div {
            key: "{key}",
            id: "{id}",
            class: "{class}",
            role: "option",
            "aria-selected": selected,
            "aria-disabled": disabled,
            title: reason,
            onmounted: move |event| {
                rows_handle.write().insert(mount_key.clone(), event.data());
            },
            onmousemove: move |_| {
                if hover_view.state.peek().palette.highlighted.as_ref() == Some(&row_id) {
                    return;
                }
                let rows = model_rows(&hover_view);
                hover_view
                    .update(move |ui| {
                        highlight(ui, &rows, position);
                        Vec::new()
                    });
            },
            onclick: move |_| {
                let row = clicked.clone();
                let current = super::current_context_name(&click_view);
                click_view.update(move |ui| run_row(ui, &row, current.as_deref()));
            },
            {body}
        }
    }
}

/// The rows of the palette in `view` (a click and the hover need them).
fn model_rows(view: &View) -> Vec<PaletteRow> {
    let mut fresh = view.clone();
    fresh.ui = view.state.peek().clone();
    model(&fresh).rows
}

/// The content of a row: icon, name, secondary text, state and keycaps (`enter`: the
/// row is highlighted and can run, it shows ↵ after its own keys; `twin`: a look-alike
/// context).
fn row_body(view: &View, model: &Model, row: &PaletteRow, enter: bool, twin: bool) -> Element {
    let catalog = view.catalog();
    let enter_cap = enter.then(|| keycaps(view, &[Stroke::Enter]));
    // The reason a disabled protected row cannot run, else what running it asks for.
    let protected_sub = || match &row.disabled {
        Some((code, params)) => catalog.message(*code, params, view.frame.now),
        None => catalog.text(keys::PALETTE_PROTECTED),
    };
    match &row.action {
        RowAction::Open(key) if row.group == Group::Resources => {
            let found = row.found.and_then(|position| model.found.get(position));
            let entry: Option<&PaletteEntry> =
                found.and_then(|found| model.index.entries.get(found.entry));
            let name = display_safe(&key.name).into_owned();
            let ranges = found
                .map(|found| found.hit.ranges.clone())
                .unwrap_or_default();
            let segments: Vec<Element> = matcher::segments(&name, &ranges)
                .into_iter()
                .enumerate()
                .map(|(position, (text, lit))| {
                    if lit {
                        rsx! {
                            mark { key: "{position}", "{text}" }
                        }
                    } else {
                        rsx! {
                            span { key: "{position}", "{text}" }
                        }
                    }
                })
                .collect();
            let kind = kind_name(view, key);
            let sub = match &key.namespace {
                Some(namespace) => format!("{kind} · {}", display_safe(namespace)),
                None => kind,
            };
            let state = entry.filter(|entry| !entry.state.is_empty()).map(|entry| {
                (
                    display_safe(&entry.state).into_owned(),
                    tone_class(entry.severity),
                )
            });
            rsx! {
                {FrameIcon::of_object(key.kind, &view.frame.kinds).draw(16)}
                span { class: "pname mono", title: "{name}", {segments.into_iter()} }
                span { class: "sub", title: "{sub}", "{sub}" }
                span { class: "end",
                    if let Some((state, class)) = state {
                        span { class: "{class}", "{state}" }
                    }
                    {enter_cap}
                }
            }
        }
        RowAction::Open(_) => action_body(
            view,
            icons::search,
            catalog.text(keys::PALETTE_ACTION_OPEN),
            None,
            &[],
            false,
            enter,
        ),
        RowAction::Why(_) => action_body(
            view,
            icons::activity,
            catalog.text(keys::PALETTE_ACTION_WHY),
            None,
            &[Stroke::Char("w")],
            false,
            enter,
        ),
        RowAction::Logs(_) => action_body(
            view,
            icons::file_text,
            catalog.detail_tab(kd_api::detail::DetailTab::Logs),
            None,
            &[Stroke::Char("l")],
            false,
            enter,
        ),
        RowAction::Shell(_) => action_body(
            view,
            icons::terminal,
            catalog.text(keys::EXEC_ACTION),
            Some(protected_sub()),
            &[Stroke::Char("s")],
            true,
            enter,
        ),
        // One read, no confirmation: not a protected action.
        RowAction::ShowValues(_) => action_body(
            view,
            icons::eye,
            catalog.text(keys::PALETTE_ACTION_SHOW_VALUES),
            None,
            &[],
            false,
            enter,
        ),
        RowAction::CopyChain(_) => action_body(
            view,
            icons::copy,
            catalog.text(keys::PALETTE_ACTION_COPY_CHAIN),
            None,
            &[Stroke::Char("y")],
            false,
            enter,
        ),
        RowAction::Incident(_) => action_body(
            view,
            icons::file_text,
            catalog.text(kd_catalog::incident::keys::ACTION),
            None,
            &[Stroke::Shift("Y")],
            false,
            enter,
        ),
        // A forward writes nothing: it is confirmed with a Start button.
        RowAction::PortForward(_) => action_body(
            view,
            icons::forward,
            catalog.text(keys::PORT_FORWARD_ACTION),
            Some(match &row.disabled {
                Some((code, params)) => catalog.message(*code, params, view.frame.now),
                None => catalog.text(keys::PORT_FORWARD_PALETTE_HINT),
            }),
            &[Stroke::Shift("F")],
            false,
            enter,
        ),
        // Its "Continuer…" opens the confirmation popup, like every protected action.
        RowAction::Scale(_) => action_body(
            view,
            icons::scale,
            catalog.text(keys::SCALE_ACTION),
            Some(match &row.disabled {
                Some((code, params)) => catalog.message(*code, params, view.frame.now),
                None => catalog.text(keys::PALETTE_PROTECTED),
            }),
            &[],
            true,
            enter,
        ),
        // Running it opens the confirmation popup, like every protected action.
        RowAction::Restart(_) => action_body(
            view,
            icons::restart,
            catalog.text(keys::RESTART_ACTION),
            Some(match &row.disabled {
                Some((code, params)) => catalog.message(*code, params, view.frame.now),
                None => catalog.text(keys::PALETTE_PROTECTED),
            }),
            &[],
            true,
            enter,
        ),
        // Running it opens the confirmation popup, like every protected action.
        RowAction::Ask(_, action) => action_body(
            view,
            super::actions::icon_of(*action).unwrap_or(icons::search),
            super::actions::label(view, *action),
            Some(match &row.disabled {
                Some((code, params)) => catalog.message(*code, params, view.frame.now),
                None => catalog.text(keys::PALETTE_PROTECTED),
            }),
            &[],
            true,
            enter,
        ),
        // Its "Vérifier…" opens the confirmation popup, like every protected action.
        RowAction::Edit(_) => action_body(
            view,
            icons::pencil,
            catalog.text(keys::EDIT_ACTION),
            Some(match &row.disabled {
                Some((code, params)) => catalog.message(*code, params, view.frame.now),
                None => catalog.text(keys::PALETTE_PROTECTED),
            }),
            &[Stroke::Command("E")],
            true,
            enter,
        ),
        // Running it opens the confirmation popup, like every protected action.
        RowAction::Delete(_) => action_body(
            view,
            icons::trash,
            catalog.text(keys::DELETE_ACTION),
            Some(match &row.disabled {
                Some((code, params)) => catalog.message(*code, params, view.frame.now),
                None => catalog.text(keys::PALETTE_PROTECTED),
            }),
            &[Stroke::CommandBackspace],
            true,
            enter,
        ),
        RowAction::GoTo(screen) => {
            let item = model.go_to.iter().find(|item| item.item.screen == *screen);
            let (icon, label, keys) = match item {
                Some(item) => (item.icon, item.item.label.clone(), item.keys),
                None => (FrameIcon::Custom, String::new(), &[][..]),
            };
            // A count with a tone only (the running port-forwards are not a problem).
            let count = item
                .and_then(|item| item.count.as_ref())
                .filter(|count| !count.tone.is_empty())
                .map(|count| {
                    let number = catalog.count(count.value);
                    let key = if count.tone == "bad" {
                        keys::PALETTE_FAILING
                    } else {
                        ov_keys::HEALTH_WATCH
                    };
                    catalog.text_count(key, count.value, &[("count", &number)])
                });
            action_body(
                view,
                |size| icon.draw(size),
                label,
                count,
                keys,
                false,
                enter,
            )
        }
        RowAction::OpenContext(name) => context_body(view, name, enter, twin),
        RowAction::Namespace(namespace) => {
            let label = match namespace {
                Some(namespace) => display_safe(namespace).into_owned(),
                None => catalog.text(kd_catalog::kinds::keys::ALL_NAMESPACES),
            };
            rsx! {
                {FrameIcon::Namespaces.draw(16)}
                span { class: if namespace.is_some() { "pname mono" } else { "pname" }, "{label}" }
                span { class: "end", {enter_cap} }
            }
        }
        action => {
            let item = model
                .actions
                .iter()
                .find(|item| item.item.action == *action);
            match item {
                Some(item) => action_body(
                    view,
                    item.icon,
                    item.item.label.clone(),
                    item.sub.clone(),
                    item.keys,
                    false,
                    enter,
                ),
                None => rsx! {},
            }
        }
    }
}

/// The body of a context row: its icon, the name with the chars the query
/// matched, its host, and "ouvert" at the right for the context the app has open. A look-alike (`twin`) shows its name with its hidden characters
/// as their code (no match highlight) and the "sosie" chip after it.
fn context_body(view: &View, name: &str, enter: bool, twin: bool) -> Element {
    let catalog = view.catalog();
    let context = crate::live::context_named(&view.frame.contexts, name);
    let shown = super::picker::name_text(name, twin);
    let name_view = if twin {
        super::picker::name_element(name, true)
    } else {
        let query = matcher::normalize(&view.ui.palette.query);
        let ranges = matcher::hit(&matcher::normalize(&shown), &query)
            .map(|hit| hit.ranges)
            .unwrap_or_default();
        let segments = matcher::segments(&shown, &ranges)
            .into_iter()
            .enumerate()
            .map(|(position, (text, lit))| {
                if lit {
                    rsx! {
                        mark { key: "{position}", "{text}" }
                    }
                } else {
                    rsx! {
                        span { key: "{position}", "{text}" }
                    }
                }
            });
        rsx! {
            {segments}
        }
    };
    let twin_tag = twin.then(|| super::picker::look_alike_tag(catalog));
    let host = context
        .map(|context| display_safe(&context.server).into_owned())
        .unwrap_or_default();
    let open = context
        .is_some_and(|context| context.current && !view.frame.kubeconfig_unread())
        .then(|| catalog.text(keys::CONTEXT_OPEN_CHIP));
    rsx! {
        {FrameIcon::Cluster.draw(16)}
        span { class: "pname mono", title: "{shown}", {name_view} }
        {twin_tag}
        span { class: "sub mono", title: "{host}", "{host}" }
        span { class: "end",
            if let Some(open) = open {
                span { class: "chip open", "{open}" }
            }
            if enter {
                {keycaps(view, &[Stroke::Enter])}
            }
        }
    }
}

/// The body of an action row: its icon, label, secondary text, the lock of a protected
/// action, its own keycaps, then ↵ when it is highlighted and can run (`enter`).
fn action_body(
    view: &View,
    icon: impl Fn(u32) -> Element,
    label: String,
    sub: Option<String>,
    keys: &[Stroke],
    protected: bool,
    enter: bool,
) -> Element {
    rsx! {
        {icon(16)}
        span { class: "pname", "{label}" }
        if let Some(sub) = sub {
            span { class: "sub", title: "{sub}", "{sub}" }
        }
        span { class: "end",
            if protected {
                span { class: "lock", {icons::lock(13)} }
            }
            {keycaps(view, keys)}
            if enter {
                {keycaps(view, &[Stroke::Enter])}
            }
        }
    }
}

/// The footer: the keys of the palette (⇥ and ⌘↵ when an object is listed), and
/// "Tous les raccourcis" (a click opens the sheet; `?` types into the field here).
fn footer(view: &View, objects: bool) -> Element {
    let catalog = view.catalog();
    let search = view.ui.palette.mode == PaletteMode::Search && objects;
    let move_label = catalog.text(keys::HINT_NAVIGATE);
    let open_label = catalog.text(keys::HINT_OPEN);
    let actions_label = catalog.text(keys::PALETTE_HINT_ACTIONS);
    let list_label = catalog.text(keys::PALETTE_HINT_SHOW_IN_LIST);
    let all = catalog.text(keys::PALETTE_ALL_SHORTCUTS);
    let sheet_view = view.clone();
    rsx! {
        div { class: "palette-ft",
            div { class: "hints",
                span {
                    {keycaps(view, &[Stroke::Up, Stroke::Down])}
                    "{move_label}"
                }
                span {
                    {keycaps(view, &[Stroke::Enter])}
                    "{open_label}"
                }
                if search {
                    span {
                        {keycaps(view, &[Stroke::Tab])}
                        "{actions_label}"
                    }
                    span {
                        {keycaps(view, &[Stroke::CommandEnter])}
                        "{list_label}"
                    }
                }
            }
            button {
                class: "palette-sheet",
                r#type: "button",
                onclick: move |_| sheet_view.update(open_sheet_from_palette),
                {icons::keyboard(13)}
                "{all}"
            }
        }
    }
}
