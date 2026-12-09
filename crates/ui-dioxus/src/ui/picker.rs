//! Screen 1: the context picker, drawn (Triage frame A7). It fills the main panel (the
//! sidebar stays): the block is 720 px wide, centred, 92 px from the top.
//!
//! - "Ouvrir un cluster", then the sub-line: where the contexts come from (one file: its
//!   path, the home folder as `~`; several: "3 fichiers kubeconfig", their paths in a
//!   tooltip), then "Rien n'est contacté avant votre choix." while no context is open,
//!   or "<name> est ouvert." once one is (no promise the app cannot keep).
//! - The box: the filter field (its ⌘O keycap), the groups "Récents" and "Autres"
//!   ([`crate::picker::rows`]), each row with its environment dot, its mono name, its
//!   environment tag, the `current-context` chip on the kubeconfig's current context and
//!   the "ouvert" chip on the one the app has open, its mono host, its auth and when it
//!   was last opened ("—" for an auth the app does not support: such a row is greyed);
//!   the footer of its keys and "Ouvrir un fichier kubeconfig…".
//! - Under the box, the files box when kubeconfig files were opened in the app ("Open a
//!   kubeconfig file…", remembered from one launch to the next): its caption, then one
//!   line per file with its path (the home folder as `~`), its state ("3 contextes",
//!   "Aucun nouveau contexte", "Déjà lu au lancement", "Non lu", or in amber "Fichier
//!   introuvable" / "Illisible" with the message of its code in the tooltip) and
//!   "Oublier" (disabled, with the reason, for the file of the open context). Without
//!   any, the picker is frame A7 exactly.
//! - Then the refusal of the last file opened, when there is one (its code and path,
//!   never its text), and the note: environments are labels only, every context is
//!   treated as production.
//!
//! Every item of the list is a keyed element (group headings included), and so is every
//! line of the files box (by position: two paths may look the same once cleaned). A
//! long name, host or path ends with an ellipsis, whole in its tooltip (as in the
//! lists).
//!
//! A context whose name looks the same as another's ([`crate::picker::look_alikes`],
//! over the whole list) shows the amber "sosie" chip after its name, and its name with
//! each hidden or white-space character as a boxed code ([`name_element`]). The palette,
//! the context switcher and the confirmation of a switch draw the name the same way.

use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use dioxus::prelude::*;
use kd_api::{Code, Params};
use kd_catalog::{Catalog, PICKER_FILE_FOOTER_HINTS, PICKER_FOOTER_HINTS, TextSegment, keys};
use kd_shell::{AddedKubeconfig, AddedState, AuthKind, ContextEntry, Env};

use super::tables::key_hints;
use super::{View, icons};
use crate::picker::{
    ENV_CHOICES, FileKey, FooterHints, Group, Row, RowKey, choose_env, close_env_menu, cursor,
    file_cursor, file_keys, footer_hints, highlight, highlight_file, open_env_menu, pick, row_keys,
    rows, set_query,
};
use crate::source::Source;
use crate::text::{NamePart, display_safe, escaped_name, name_parts};

/// The id of the list (the field names its highlighted row).
const LIST_ID: &str = "picker-list";

/// The id of the list of the files box (the field names its highlighted line too).
const FILES_ID: &str = "picker-files";

/// The name parts the note gives as examples of the environment guess.
const GUESS_EXAMPLES: [&str; 4] = ["prod", "stg", "kind-", "minikube"];

/// The auth label of a context: "exec · aws", "jeton", "certificat client", "oidc · non
/// pris en charge", "anonyme", "basic-auth · non pris en charge".
pub fn auth_label(view: &View, auth: &AuthKind) -> String {
    if let Some(plugin) = auth.plugin() {
        return view
            .catalog()
            .text_with(auth.catalog_key(), &[("plugin", &display_safe(plugin))]);
    }
    if let Some(name) = auth.unsupported_name() {
        return view
            .catalog()
            .text_with(auth.catalog_key(), &[("name", &display_safe(name))]);
    }
    view.catalog().text(auth.catalog_key())
}

/// When a context was last opened in this app: "aujourd'hui", "hier", "il y a 3
/// jours", "17/11", "jamais" ([`Catalog::last_opened`]); "aujourd'hui" for the one open
/// now (its first session has no cache yet); "—" for an auth the app does not support
/// (it cannot be opened).
pub fn last_opened_label(view: &View, context: &ContextEntry) -> String {
    if !context.auth.is_supported() {
        return "—".to_string();
    }
    let now = view.frame.now;
    let opened = if crate::picker::opened_now(context) && !view.frame.kubeconfig_unread() {
        Some(now)
    } else {
        context.cached_at
    };
    view.catalog().last_opened(opened, now)
}

/// The tag of an environment (`PROD`, `STAGING`, `DEV`, `LOCAL`), `None` for no
/// environment: the context switcher, the picker and the palette draw it the same way.
pub fn env_tag(catalog: &Catalog, env: Env) -> Option<Element> {
    let (class, key) = match env {
        Env::Prod => ("env prod", keys::ENV_PROD),
        Env::Staging => ("env staging", keys::ENV_STAGING),
        Env::Dev => ("env dev", keys::ENV_DEV),
        Env::Local => ("env local", keys::ENV_LOCAL),
        Env::Unknown => return None,
    };
    let text = catalog.text(key);
    Some(rsx! {
        span { class: class, "{text}" }
    })
}

/// A context name as drawn: one text node (cleaned by [`display_safe`]), or for a
/// look-alike (`twin`) its visible runs and one box per run of a hidden or white-space
/// character ("U+202E", "U+200B ×64"), each a keyed element. The boxes are drawn by
/// the app, so no name can fake or hide them.
pub fn name_element(name: &str, twin: bool) -> Element {
    if !twin {
        let shown = display_safe(name).into_owned();
        return rsx! { "{shown}" };
    }
    let parts = name_parts(name)
        .into_iter()
        .enumerate()
        .map(|(index, part)| match part {
            NamePart::Text(text) => rsx! {
                span { key: "{index}", "{text}" }
            },
            hidden => {
                let code = hidden.code_label().unwrap_or_default();
                rsx! {
                    span { key: "{index}", class: "hidden-char", "{code}" }
                }
            }
        });
    rsx! {
        {parts}
    }
}

/// The text of a context name for a tooltip or a sentence: the name cleaned by
/// [`display_safe`], or for a look-alike its escaped form (hidden characters as
/// `\u{202e}`, see [`escaped_name`]).
pub fn name_text(name: &str, twin: bool) -> String {
    if twin {
        escaped_name(name)
    } else {
        display_safe(name).into_owned()
    }
}

/// The chip of a look-alike, right after its name: the warning triangle and "sosie",
/// the reason in its tooltip.
pub fn look_alike_tag(catalog: &Catalog) -> Element {
    let word = catalog.text(keys::CONTEXT_LOOK_ALIKE);
    let tip = catalog.text(keys::CONTEXT_LOOK_ALIKE_TIP);
    rsx! {
        span { class: "chip twin", title: "{tip}",
            {icons::alert_triangle(11)}
            "{word}"
        }
    }
}

/// The dot of an environment: red for production, amber for staging, grey otherwise.
fn env_dot(env: Env) -> &'static str {
    match env {
        Env::Prod => "edot bad",
        Env::Staging => "edot warn",
        Env::Dev | Env::Local | Env::Unknown => "edot off",
    }
}

/// The picker, filling the main panel.
pub fn render(view: &View) -> Element {
    let catalog = view.catalog();
    let contexts = &view.frame.contexts;
    let unread = view.frame.kubeconfig_unread();
    let shown = rows(contexts, &view.ui.picker.query, unread);
    let row_keys = row_keys(contexts, &shown, unread);
    let files = file_keys(&view.frame.kubeconfig, contexts, unread);
    let on_file = file_cursor(&view.ui.picker, &files);
    // While a line of the files box is highlighted, no row is.
    let cursor = match on_file {
        Some(_) => usize::MAX,
        None => cursor(&view.ui.picker, &row_keys),
    };
    let heading = catalog.text(keys::CONTEXT_HEADING);
    let placeholder = catalog.text(keys::CONTEXT_SEARCH_PLACEHOLDER);
    let list_label = catalog.text(keys::CONTEXT_TITLE);
    let open_file = catalog.text(keys::CONTEXT_OPEN_FILE);
    let query = view.ui.picker.query.clone();
    let active = match on_file {
        Some(line) => Some(format!("picker-file-{line}")),
        None => (!shown.is_empty()).then(|| format!("picker-row-{cursor}")),
    };
    let hints = match footer_hints(&view.ui.picker, &row_keys, &files) {
        FooterHints::Rows => Some(&PICKER_FOOTER_HINTS[..]),
        FooterHints::Forget => Some(&PICKER_FILE_FOOTER_HINTS[..]),
        FooterHints::MoveOnly => Some(&PICKER_FILE_FOOTER_HINTS[..1]),
        FooterHints::Nothing => None,
    };
    let files_box = files_box(view, &files, on_file);
    // The field controls the rows and, when it is shown, the files box: its highlighted
    // line is an option of a list the field names.
    let controls = if files_box.is_some() {
        format!("{LIST_ID} {FILES_ID}")
    } else {
        LIST_ID.to_string()
    };
    let sub = sub_line(view);
    let empty = empty_line(view, &shown);
    // Over the whole list, not the rows the filter leaves.
    let twins = crate::picker::look_alikes(contexts);
    let items = list_items(view, &shown, &row_keys, cursor, &twins);
    let file_error = view.ui.picker.file_error.as_ref().map(|(code, params)| {
        let params = view.frame.kubeconfig.shown_params(params);
        catalog.message(*code, &params, view.frame.now)
    });
    let note = note(view);
    let input_view = view.clone();
    let file_view = view.clone();
    let mut search_handle = view.handles.picker_search;
    let mut scroll_handle = view.handles.picker_scroll;
    rsx! {
        div {
            class: "welcome-wrap",
            onmounted: move |event| scroll_handle.set(Some(event.data())),
            section { class: "welcome", "aria-labelledby": "picker-heading",
                h2 { id: "picker-heading", "{heading}" }
                p { class: "sub", {sub.into_iter()} }
                div { class: "wbox",
                    div { class: "win",
                        {icons::search(16)}
                        input {
                            r#type: "text",
                            value: "{query}",
                            placeholder: "{placeholder}",
                            spellcheck: "false",
                            autocomplete: "off",
                            role: "combobox",
                            "aria-expanded": "true",
                            "aria-controls": "{controls}",
                            "aria-activedescendant": active,
                            onmounted: move |event| {
                                let element = event.data();
                                search_handle.set(Some(element.clone()));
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
                        span { class: "kbd", "⌘O" }
                    }
                    div {
                        id: LIST_ID,
                        class: "wlist",
                        role: "listbox",
                        "aria-label": "{list_label}",
                        if let Some(empty) = empty {
                            div { class: "wempty", {empty.into_iter()} }
                        }
                        {items.into_iter()}
                    }
                    div { class: "wft",
                        // The keys of the place of the highlight: a row, a line of the
                        // files box; without either they do nothing.
                        if let Some(hints) = hints {
                            {key_hints(view, hints)}
                        }
                        button {
                            class: "wfile",
                            r#type: "button",
                            onclick: move |_| open_file_dialog(&file_view),
                            "{open_file}"
                        }
                    }
                }
                {files_box}
                if let Some(error) = file_error {
                    p { class: "wfile-error", role: "status", "{error}" }
                }
                p { class: "wnote",
                    {icons::lock(15)}
                    span { {note.into_iter()} }
                }
            }
        }
    }
}

/// Draws catalog segments: values in mono.
fn segments(parts: Vec<TextSegment>) -> Vec<Element> {
    parts
        .into_iter()
        .map(|segment| {
            if segment.mono {
                rsx! {
                    span { class: "mono", "{segment.text}" }
                }
            } else {
                rsx! {
                    "{segment.text}"
                }
            }
        })
        .collect()
}

/// The sub-line: where the contexts come from, then what is contacted.
fn sub_line(view: &View) -> Vec<Element> {
    let catalog = view.catalog();
    let source = &view.frame.kubeconfig;
    let count = u64::try_from(view.frame.contexts.len()).unwrap_or(u64::MAX);
    let mut parts: Vec<Element> = Vec::new();
    match source.files.as_slice() {
        [] => {}
        [file] => {
            let path = display_safe(&source.shown(file)).into_owned();
            parts.extend(segments(catalog.text_count_segments(
                keys::CONTEXT_FROM_FILE,
                count,
                &[("path", &path)],
            )));
            parts.push(rsx! { " " });
        }
        files => {
            let total = u64::try_from(files.len()).unwrap_or(u64::MAX);
            let label = catalog.text_count(keys::CONTEXT_FILE_COUNT, total, &[]);
            let paths: Vec<String> = files
                .iter()
                .map(|file| display_safe(&source.shown(file)).into_owned())
                .collect();
            for segment in
                catalog.text_count_segments(keys::CONTEXT_FROM_FILES, count, &[("files", &label)])
            {
                if segment.mono && segment.text == label {
                    // The files, their paths in a tooltip.
                    let paths = paths.clone();
                    parts.push(rsx! {
                        span { class: "files", tabindex: "0",
                            "{segment.text}"
                            span { class: "tip files-tip", role: "tooltip",
                                for (index , path) in paths.into_iter().enumerate() {
                                    span { key: "{index}", "{path}" }
                                }
                            }
                        }
                    });
                } else if segment.mono {
                    parts.push(rsx! {
                        span { class: "mono", "{segment.text}" }
                    });
                } else {
                    parts.push(rsx! { "{segment.text}" });
                }
            }
            parts.push(rsx! { " " });
        }
    }
    match view.frame.open_context() {
        Some(open) => {
            let name = display_safe(&open.name).into_owned();
            parts.extend(segments(
                catalog.text_segments(keys::CONTEXT_OPEN_NOW, &[("name", &name)]),
            ));
        }
        None => parts.push(rsx! {
            {catalog.text(keys::CONTEXT_NOTHING_CONTACTED)}
        }),
    }
    parts
}

/// The line of an empty list: no kubeconfig found, a kubeconfig that cannot be read
/// (its code and path), no context, or a filter that matches nothing. `None` when rows
/// are listed.
fn empty_line(view: &View, shown: &[Row]) -> Option<Vec<Element>> {
    if !shown.is_empty() {
        return None;
    }
    let catalog = view.catalog();
    let source = &view.frame.kubeconfig;
    if view.frame.contexts.is_empty() {
        if let Some((code, params)) = &source.error {
            let params = source.shown_params(params);
            if *code == Code::AuthKubeconfigNotFound {
                let path = params
                    .get(kd_api::codes::param::PATH)
                    .map(|path| display_safe(path).into_owned())
                    .unwrap_or_default();
                return Some(segments(
                    catalog.text_segments(keys::CONTEXT_NO_KUBECONFIG, &[("path", &path)]),
                ));
            }
            let message = catalog.message(*code, &params, view.frame.now);
            return Some(vec![rsx! { "{message}" }]);
        }
        let path = match source.files.as_slice() {
            [file] => display_safe(&source.shown(file)).into_owned(),
            files => catalog.text_count(
                keys::CONTEXT_FILE_COUNT,
                u64::try_from(files.len()).unwrap_or(u64::MAX),
                &[],
            ),
        };
        return Some(segments(
            catalog.text_segments(keys::CONTEXT_NONE, &[("path", &path)]),
        ));
    }
    let query = view.ui.picker.query.trim().to_string();
    let text = catalog.text_with(keys::CONTEXT_NO_MATCH, &[("text", &query)]);
    Some(vec![rsx! { "{text}" }])
}

/// The keyed items of the list: a heading before each group, then its rows (`row_keys`:
/// what the keys know of each, in the same order). The keys never collide: `grp-` for
/// a heading, `ctx-` and the raw context name for a row (names are unique in the
/// kubeconfig; their shown form, without bidi and control characters, may not be).
fn list_items(
    view: &View,
    shown: &[Row],
    row_keys: &[RowKey],
    cursor: usize,
    twins: &HashSet<&str>,
) -> Vec<Element> {
    let catalog = view.catalog();
    let mut items = Vec::new();
    let mut last_group = None;
    for (position, row) in shown.iter().enumerate() {
        if last_group != Some(row.group) {
            last_group = Some(row.group);
            let (key, text) = match row.group {
                Group::Recent => ("grp-recent", catalog.text(keys::CONTEXT_GROUP_RECENT)),
                Group::Others => ("grp-others", catalog.text(keys::CONTEXT_GROUP_OTHERS)),
            };
            items.push(rsx! {
                div { key: "{key}", class: "wgrp", role: "presentation", "{text}" }
            });
        }
        let context = &view.frame.contexts[row.index];
        let twin = twins.contains(context.name.as_str());
        items.push(row_element(
            view,
            context,
            row_keys[position].clone(),
            position,
            position == cursor,
            twin,
        ));
    }
    items
}

/// One context row (`key_row`: what the keys know of it, so that a click picks as
/// Enter does; `twin`: its name looks the same as another's).
fn row_element(
    view: &View,
    context: &ContextEntry,
    key_row: RowKey,
    position: usize,
    on: bool,
    twin: bool,
) -> Element {
    let catalog = view.catalog();
    let name = name_text(&context.name, twin);
    let name_parts = name_element(&context.name, twin);
    let twin_tag = twin.then(|| look_alike_tag(catalog));
    let host = display_safe(&context.server).into_owned();
    let auth = auth_label(view, &context.auth);
    let last = last_opened_label(view, context);
    let supported = key_row.supported;
    let mut class = String::from("wrow");
    if on {
        class.push_str(" on");
    }
    if !supported {
        class.push_str(" off");
    }
    if key_row.open {
        class.push_str(" open");
    }
    let tag = env_tag(catalog, context.env);
    let row_key = format!("ctx-{}", context.name);
    let current_chip = context
        .kubeconfig_current
        .then(|| catalog.text(keys::CONTEXT_CURRENT));
    let open_chip = key_row.open.then(|| catalog.text(keys::CONTEXT_OPEN_CHIP));
    let more_label = catalog.text_with(keys::CONTEXT_MORE, &[("name", &name)]);
    let menu = view
        .ui
        .picker
        .env_menu
        .as_ref()
        .filter(|menu| menu.context == context.name)
        .map(|menu| env_menu(view, context, menu.cursor, twin));
    if menu.is_some() {
        // Above the rows after it, so that its menu and the catcher of the clicks
        // outside it cover them.
        class.push_str(" menu-open");
    }
    let hover_view = view.clone();
    let hover_name = context.name.clone();
    let click_view = view.clone();
    let click_row = key_row.clone();
    let context_view = view.clone();
    let context_row = key_row.clone();
    let more_view = view.clone();
    let more_row = key_row;
    let mut rows_handle = view.handles.picker_rows;
    let handles = view.handles;
    let mount_name = context.name.clone();
    rsx! {
        div {
            key: "{row_key}",
            id: "picker-row-{position}",
            class: "{class}",
            role: "option",
            "aria-selected": if on { "true" } else { "false" },
            "aria-disabled": if supported { "false" } else { "true" },
            onmounted: move |event| {
                let row = event.data();
                rows_handle.write().insert(mount_name.clone(), Rc::clone(&row));
                if on {
                    // The highlighted row is in view when the picker opens, even far
                    // down a long kubeconfig.
                    super::reveal_in_picker(handles, row);
                }
            },
            onmousemove: move |_| {
                // Read in a block of its own: the state is written just after.
                let stay = {
                    let picker = &hover_view.state.peek().picker;
                    (picker.highlighted.as_deref() == Some(hover_name.as_str())
                        && picker.highlighted_file.is_none())
                        || picker.env_menu.is_some()
                };
                if stay {
                    return;
                }
                let name = hover_name.clone();
                hover_view
                    .update(move |ui| {
                        highlight(ui, &name);
                        Vec::new()
                    });
            },
            onclick: move |_| {
                let row = click_row.clone();
                click_view.update(move |ui| pick(ui, Some(&row)));
            },
            oncontextmenu: move |event| {
                event.prevent_default();
                let row = context_row.clone();
                context_view.update(move |ui| open_env_menu(ui, &row));
            },
            i { class: env_dot(context.env) }
            div { class: "who",
                div { class: "nm",
                    span { class: "cn", title: "{name}", {name_parts} }
                    {twin_tag}
                    {tag}
                    if let Some(chip) = current_chip {
                        span { class: "chip", "{chip}" }
                    }
                    if let Some(chip) = open_chip {
                        span { class: "chip open", "{chip}" }
                    }
                    button {
                        class: "wmore",
                        r#type: "button",
                        tabindex: "-1",
                        title: "{more_label}",
                        "aria-label": "{more_label}",
                        "aria-haspopup": "menu",
                        onclick: move |event| {
                            event.stop_propagation();
                            let row = more_row.clone();
                            more_view.update(move |ui| open_env_menu(ui, &row));
                        },
                        {icons::more(14)}
                    }
                }
                div { class: "hs", title: "{host}", "{host}" }
            }
            span { class: "au", title: "{auth}", "{auth}" }
            span { class: "rc", "{last}" }
            {menu}
        }
    }
}

/// The files box under the box: the kubeconfig files opened in the app, one keyed line
/// each (`files`: their keys, `on_file`: the highlighted line). `None` without any:
/// the picker is then frame A7.
fn files_box(view: &View, files: &[FileKey], on_file: Option<usize>) -> Option<Element> {
    let added = &view.frame.kubeconfig.added;
    if added.is_empty() {
        return None;
    }
    let heading = view.catalog().text(keys::CONTEXT_FILES_HEADING);
    // The open context, for the reason a file cannot be forgotten.
    let contexts = &view.frame.contexts;
    let open = view.frame.open_context().map(|context| {
        name_text(
            &context.name,
            crate::picker::has_look_alike(contexts, &context.name),
        )
    });
    let lines: Vec<Element> = added
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let forgettable = files.get(index).is_none_or(|key| key.forgettable);
            file_line(
                view,
                file,
                index,
                on_file == Some(index),
                forgettable,
                files,
                open.as_deref(),
            )
        })
        .collect();
    Some(rsx! {
        section { class: "wfiles", "aria-labelledby": "picker-files-heading",
            div { id: "picker-files-heading", class: "wgrp", "{heading}" }
            ul {
                id: FILES_ID,
                role: "listbox",
                "aria-labelledby": "picker-files-heading",
                {lines.into_iter()}
            }
        }
    })
}

/// One line of the files box (an option of its list): the icon, the path (the home
/// folder as `~`, without bidi and control characters, whole in its tooltip; its folder
/// and its file name apart, so that a long path gives up its folder first and the file
/// name, which tells files apart, stays), the state (a problem in amber, the message of
/// its code in the tooltip) and "Oublier" (disabled for the file of the open context
/// `open`, the reason in its tooltip). Keyed by its position.
fn file_line(
    view: &View,
    file: &AddedKubeconfig,
    index: usize,
    on: bool,
    forgettable: bool,
    files: &[FileKey],
    open: Option<&str>,
) -> Element {
    let catalog = view.catalog();
    let source = &view.frame.kubeconfig;
    let shown = display_safe(&source.shown(&file.path)).into_owned();
    // The folder with its last `/`, then the file name.
    let (folder, name) = shown.split_at(shown.rfind('/').map_or(0, |at| at + 1));
    let (state, warning, tip) = match &file.state {
        AddedState::Read { contexts } if contexts.is_empty() => {
            (catalog.text(keys::CONTEXT_FILE_NO_NEW), false, None)
        }
        AddedState::Read { contexts } => (
            catalog.text_count(
                keys::CONTEXT_FILE_CONTEXTS,
                u64::try_from(contexts.len()).unwrap_or(u64::MAX),
                &[],
            ),
            false,
            None,
        ),
        AddedState::AlreadyRead => (catalog.text(keys::CONTEXT_FILE_ALREADY_READ), false, None),
        AddedState::NotRead => (catalog.text(keys::CONTEXT_FILE_NOT_READ), false, None),
        AddedState::Failed { code, params } => {
            let params = source.shown_params(params);
            let message = catalog.message(*code, &params, view.frame.now);
            let (key, warning) = match code {
                Code::AuthKubeconfigNotFound => (keys::CONTEXT_FILE_MISSING, true),
                // Read, but without any context (an empty file, `/dev/null`): what a
                // read file that adds none says, whatever the other files' health.
                Code::AuthKubeconfigNoContexts => (keys::CONTEXT_FILE_NO_NEW, false),
                _ => (keys::CONTEXT_FILE_UNREADABLE, true),
            };
            (catalog.text(key), warning, Some(message))
        }
    };
    let forget = catalog.text(keys::CONTEXT_FILE_FORGET);
    let label = catalog.text_with(keys::CONTEXT_FILE_FORGET_LABEL, &[("path", &shown)]);
    let title = if forgettable {
        label.clone()
    } else {
        catalog.text_with(
            keys::CONTEXT_FILE_IN_USE,
            &[("name", open.unwrap_or_default())],
        )
    };
    let class = if on { "wfrow on" } else { "wfrow" };
    let state_class = if warning { "fs warn" } else { "fs" };
    let hover_view = view.clone();
    let hover_path = file.path.clone();
    let forget_view = view.clone();
    let forget_path = file.path.clone();
    let forget_files = files.to_vec();
    let mut lines_handle = view.handles.picker_files;
    let handles = view.handles;
    rsx! {
        li {
            key: "file-{index}",
            id: "picker-file-{index}",
            class: "{class}",
            role: "option",
            "aria-selected": if on { "true" } else { "false" },
            onmounted: move |event| {
                let line = event.data();
                // By position, like its key: the element at a position stays when a
                // file before it is forgotten, and is never mounted again.
                lines_handle.write().insert(index, Rc::clone(&line));
                if on {
                    super::reveal_in_picker(handles, line);
                }
            },
            onmousemove: move |_| {
                // Read in a block of its own: the state is written just after.
                let stay = {
                    let picker = &hover_view.state.peek().picker;
                    picker.highlighted_file.as_ref() == Some(&hover_path)
                        || picker.env_menu.is_some()
                };
                if stay {
                    return;
                }
                let path = hover_path.clone();
                hover_view
                    .update(move |ui| {
                        highlight_file(ui, &path);
                        Vec::new()
                    });
            },
            {icons::file_text(14)}
            span { class: "fp", title: "{shown}",
                span { class: "fd", "{folder}" }
                span { class: "fb", "{name}" }
            }
            span { class: state_class, title: tip, "{state}" }
            button {
                class: "wforget",
                r#type: "button",
                tabindex: "-1",
                disabled: !forgettable,
                title: "{title}",
                "aria-label": "{label}",
                onclick: move |event| {
                    event.stop_propagation();
                    let path = forget_path.clone();
                    let files = forget_files.clone();
                    forget_view
                        .update(move |ui| {
                            // The field keeps the focus (a click may have taken it).
                            let mut effects = crate::picker::forget_file(ui, &path, &files);
                            effects.push(crate::keys::Effect::Focus(crate::keys::FocusTarget::PickerSearch));
                            effects
                        });
                },
                "{forget}"
            }
        }
    }
}

/// The "Set environment" menu of `context`, anchored under its name: "Deviner d'après
/// le nom (PROD)", PROD, STAGING, DEV, LOCAL, "Aucun environnement"; the current choice
/// checked, the keyboard row highlighted. A click outside closes it.
fn env_menu(view: &View, context: &ContextEntry, cursor: usize, twin: bool) -> Element {
    let catalog = view.catalog();
    let name = name_text(&context.name, twin);
    let label = catalog.text_with(keys::ENV_MENU, &[("name", &name)]);
    let checked = crate::picker::env_choice(context);
    let guess = kd_shell::guess_env(&context.name, &context.server);
    let guess_label = if guess.has_tag() {
        let tag = catalog.text(match guess {
            Env::Prod => keys::ENV_PROD,
            Env::Staging => keys::ENV_STAGING,
            Env::Dev => keys::ENV_DEV,
            _ => keys::ENV_LOCAL,
        });
        catalog.text_with(keys::ENV_GUESS, &[("env", &tag)])
    } else {
        catalog.text(keys::ENV_GUESS_NONE)
    };
    let outside_view = view.clone();
    let outside_menu_view = view.clone();
    let handles = view.handles;
    let items: Vec<Element> = ENV_CHOICES
        .iter()
        .enumerate()
        .map(|(index, choice)| {
            let key = match choice {
                None => "guess",
                Some(env) => env.as_str(),
            };
            let body = match choice {
                None => rsx! {
                    span { class: "name", "{guess_label}" }
                },
                Some(Env::Unknown) => {
                    let none = catalog.text(keys::ENV_NONE);
                    rsx! {
                        span { class: "name", "{none}" }
                    }
                }
                Some(env) => rsx! {
                    {env_tag(catalog, *env)}
                },
            };
            let mut class = String::from("option");
            if index == cursor {
                class.push_str(" sel");
            }
            if index == checked {
                class.push_str(" current");
            }
            let hover_view = view.clone();
            let choose_view = view.clone();
            rsx! {
                li {
                    key: "{key}",
                    class: "{class}",
                    role: "menuitemradio",
                    "aria-checked": if index == checked { "true" } else { "false" },
                    onmouseenter: move |_| {
                        hover_view
                            .update(move |ui| {
                                if let Some(menu) = ui.picker.env_menu.as_mut() {
                                    menu.cursor = index;
                                }
                                Vec::new()
                            })
                    },
                    onclick: move |event| {
                        event.stop_propagation();
                        choose_view.update(move |ui| choose_env(ui, index));
                    },
                    span { class: "check",
                        if index == checked {
                            {icons::check(14)}
                        }
                    }
                    {body}
                }
            }
        })
        .collect();
    rsx! {
        div {
            class: "menu-catcher",
            "aria-hidden": "true",
            onclick: move |event| {
                event.stop_propagation();
                outside_view.update(close_env_menu);
            },
            oncontextmenu: move |event| {
                event.prevent_default();
                event.stop_propagation();
                outside_menu_view.update(close_env_menu);
            },
        }
        ul {
            class: "chooser env-menu",
            role: "menu",
            "aria-label": "{label}",
            // Opened on the last row of a small window, it is scrolled into view.
            onmounted: move |event| super::reveal_in_picker(handles, event.data()),
            onclick: move |event| event.stop_propagation(),
            oncontextmenu: move |event| {
                event.prevent_default();
                event.stop_propagation();
            },
            {items.into_iter()}
        }
    }
}

/// The note under the box: environments are guessed from the name and can be set by
/// hand; labels only, every context is treated as production (every protected action
/// asks for a typed name).
fn note(view: &View) -> Vec<Element> {
    let examples = GUESS_EXAMPLES.join(", ");
    let mut parts = Vec::new();
    for segment in view
        .catalog()
        .text_segments(keys::CONTEXT_NOTE, &[("examples", &examples)])
    {
        if segment.mono && segment.text == examples {
            for (index, example) in GUESS_EXAMPLES.iter().enumerate() {
                if index > 0 {
                    parts.push(rsx! { ", " });
                }
                parts.push(rsx! {
                    span { class: "mono", "{example}" }
                });
            }
        } else {
            parts.extend(segments(vec![segment]));
        }
    }
    parts
}

/// "Set environment": saves the choice in the preferences (`None`: back to the guess)
/// and sets the environments of the list in memory, so that the row, the context
/// switcher and the palette follow at once. Without a preferences writer (no `HOME`;
/// no test gives one: every test `AppContext` has `preferences: None`), the list in
/// memory changes alone. Nothing is sent.
pub fn set_environment(view: &View, context: &str, env: Option<Env>) {
    let writer = view.app.preferences.as_ref();
    let overrides = match writer {
        Some(writer) => {
            // Written on a thread of its own; a failure is logged there.
            let _ = writer.set_environment(context, env);
            writer.current().environments
        }
        None => {
            let mut overrides: kd_shell::environment::EnvOverrides = view
                .app
                .source
                .frame()
                .contexts
                .iter()
                .filter(|entry| !entry.env_guessed)
                .map(|entry| (entry.name.clone(), entry.env))
                .collect();
            match env {
                Some(env) => {
                    overrides.insert(context.to_string(), env);
                }
                None => {
                    overrides.remove(context);
                }
            }
            overrides
        }
    };
    view.app.source.refresh_environments(&overrides);
    // The frame of the next render reads the new list.
    view.update(|_| Vec::new());
}

/// "Open a kubeconfig file…": the open panel of [`kubeconfig_file_dialog`]; the file
/// picked shows in the picker, or its refusal under the box ([`show_added_file`]).
pub fn open_file_dialog(view: &View) {
    kubeconfig_file_dialog(view, |view, _, refused| show_added_file(view, refused));
}

/// The open panel of "Open a kubeconfig file…" (also "Choisir un fichier…" of the
/// banner): the panel of the system (no file-type filter: a kubeconfig is often
/// `config`), in `~/.kube` when it exists; the file picked is opened in the app and
/// remembered from one launch to the next ([`add_off_the_ui_thread`]), then `shown`
/// with its path and its refusal, if any. Cancelling changes nothing.
pub(super) fn kubeconfig_file_dialog(view: &View, shown: fn(&View, &Path, Option<(Code, Params)>)) {
    let title = view.catalog().text(keys::CONTEXT_OPEN_FILE);
    let start = view
        .frame
        .kubeconfig
        .home
        .as_ref()
        .map(|home| home.join(".kube"))
        .filter(|folder| folder.is_dir());
    let view = view.clone();
    spawn(async move {
        let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        if let Some(file) = dialog.pick_file().await {
            let refused = add_off_the_ui_thread(&view.app.source, file.path()).await;
            shown(&view, file.path(), refused);
        }
    });
}

/// Opens `path` in the app and lists the contexts again
/// ([`crate::source::Source::add_kubeconfig_file`]: the file is read alone first, with
/// the kubeconfig loader and its limits, then remembered in the preferences), on a
/// thread of its own: the window never waits for a file (a slow disk, say). Inline only
/// when that thread cannot start. Nothing is sent to a cluster.
async fn add_off_the_ui_thread(source: &Source, path: &Path) -> Option<(Code, Params)> {
    let (done, added) = tokio::sync::oneshot::channel();
    let worker = source.clone();
    let file = path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("kd-ui-kubeconfig".to_string())
        .spawn(move || {
            let _ = done.send(worker.add_kubeconfig_file(&file).err());
        });
    if spawned.is_err() {
        return source.add_kubeconfig_file(path).err();
    }
    // A thread that stopped before its answer changed nothing it could tell.
    added.await.unwrap_or(None)
}

/// "Forget" (Enter on a line of the files box, its button): `path` is no longer opened
/// in the app ([`crate::source::Source::forget_kubeconfig_file`]: removed from the
/// preferences, the file on disk never touched), on a thread of its own: the window
/// never waits for the files to be read again. The list follows at the next render (the
/// source wakes the window). Inline only when that thread cannot start. Fixed data and
/// the offline window: nothing happens. Nothing is sent to a cluster.
pub fn forget_file(view: &View, path: &Path) {
    let worker = view.app.source.clone();
    let file = path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("kd-ui-kubeconfig".to_string())
        .spawn(move || worker.forget_kubeconfig_file(&file));
    if spawned.is_err() {
        view.app.source.forget_kubeconfig_file(path);
    }
}

/// After "Open a kubeconfig file…": the picker stays open and the list shows the new
/// contexts; a file that is missing, too big, not YAML or without a context leaves one
/// quiet line under the box instead (`refused`: its code and path, never its text).
pub fn show_added_file(view: &View, refused: Option<(Code, Params)>) {
    view.update(move |ui| {
        ui.picker.file_error = refused;
        Vec::new()
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use dioxus::dioxus_core::ScopeId;
    use kd_catalog::Catalog;

    use super::*;
    use crate::keys::{Effect, FocusTarget, KeyInput, KeyName};
    use crate::source::{Fixture, HostData, Source};
    use crate::state::{Screen, UiState};
    use crate::ui::{App, AppContext, Handles, WashTracker};

    /// The app over `source`, in French, from `initial`.
    fn app(source: Source, initial: UiState) -> AppContext {
        AppContext {
            source,
            catalog: Catalog::french_utc(),
            preferences: None,
            initial,
            downloads: None,
        }
    }

    /// A window on `app`, rendered once.
    fn window(app: &AppContext) -> VirtualDom {
        let mut dom = VirtualDom::new(App).with_root_context(app.clone());
        dom.rebuild_in_place();
        dom
    }

    /// Acts on the window as its handlers do (with the view of this moment), then
    /// renders it again in place (a diff, as in the webview) and returns the page.
    fn act(dom: &mut VirtualDom, app: &AppContext, action: impl FnOnce(&View)) -> String {
        let state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        let data: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
        dom.in_scope(ScopeId::APP, || {
            let mut app = app.clone();
            app.catalog = app.catalog.with_locale(state.peek().language);
            let view = View {
                frame: app.source.frame(),
                ui: state.peek().clone(),
                data: data.peek().clone(),
                host_data: data,
                app,
                state,
                handles: Handles::new(),
                wash: Rc::new(RefCell::new(WashTracker::default())),
            };
            action(&view);
        });
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        dioxus_ssr::render(dom).replace("&#39;", "'")
    }

    /// "Open a kubeconfig file…" once the file is picked, on the test thread.
    fn add_file(view: &View, path: &Path) {
        show_added_file(view, view.app.source.add_kubeconfig_file(path).err());
    }

    /// A key of the window, as `.app` reads it once no dialog holds it.
    fn press(dom: &mut VirtualDom, app: &AppContext, input: KeyInput) -> String {
        act(dom, app, |view| {
            let _ = crate::ui::key_down(view, &input);
        })
    }

    fn key(name: KeyName) -> KeyInput {
        KeyInput::plain(name)
    }

    fn command(letter: &str) -> KeyInput {
        KeyInput {
            command: true,
            ..KeyInput::char(letter)
        }
    }

    fn ui_of(dom: &VirtualDom) -> UiState {
        let state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        state.peek().clone()
    }

    /// The first launch with the fixture of frame A7, as a source the test can read.
    fn welcome() -> (Arc<Fixture>, AppContext) {
        let fixture = crate::fixture::welcome();
        let ui = crate::fixture::welcome_ui(&fixture);
        let source = Source::fixture(fixture);
        let Source::Fixture(held) = &source else {
            unreachable!("a fixture source");
        };
        let held = Arc::clone(held);
        (held, app(source, ui))
    }

    /// The positions of `parts` in `html`, in order; panics on one missing or out of
    /// order.
    fn in_order(html: &str, parts: &[&str]) {
        let mut last = 0;
        for part in parts {
            let at = html[last..]
                .find(part)
                .unwrap_or_else(|| panic!("{part} missing or out of order"));
            last += at;
        }
    }

    /// Frame A7: the picker is the main panel (no main bar), the sidebar reads "?
    /// Aucun contexte" with Issues and Overview dimmed and nothing else, the foot "Non
    /// connecté" with the `?` keycap and the language button.
    #[test]
    fn the_first_launch_is_frame_a7() {
        let (_, app) = welcome();
        let dom = window(&app);
        let html = dioxus_ssr::render(&dom).replace("&#39;", "'");
        assert!(!html.contains("class=\"mainbar"), "no main bar");
        assert!(html.contains(">Ouvrir un cluster<"));
        assert!(html.contains(
            "5 contextes dans <span class=\"mono\">~/.kube/config</span>. Rien n'est contacté avant votre choix."
        ));
        in_order(
            &html,
            &[
                ">Récents<",
                ">prod-eu-west<",
                "class=\"env prod\">PROD<",
                ">current-context<",
                ">api.prod-eu-west.example.internal<",
                ">exec · aws<",
                ">hier<",
                ">staging-eu<",
                "class=\"env staging\">STAGING<",
                ">il y a 3 jours<",
                ">kind-kwok-bench<",
                "class=\"env local\">LOCAL<",
                ">127.0.0.1:6443<",
                ">certificat client<",
                ">17/11<",
                ">Autres<",
                ">prod-us-east<",
                ">jamais<",
                ">legacy-oidc<",
                ">oidc · non pris en charge<",
                ">—<",
                "class=\"wft\"",
                ">Ouvrir un fichier kubeconfig…<",
                "class=\"wnote\"",
            ],
        );
        // The highlight starts on the kubeconfig's current-context; nothing is open.
        assert!(html.contains("class=\"wrow on\""));
        assert!(!html.contains("chip open"));
        assert_eq!(html.matches("class=\"wrow off\"").count(), 1);
        // The note: labels only, every context is production.
        assert!(html.contains("<span class=\"mono\">prod</span>, <span class=\"mono\">stg</span>"));
        assert!(html.contains("traité comme la production"));
        // The no-context shell.
        assert!(html.contains("class=\"ctx none\""));
        assert!(html.contains("<span class=\"name\">Aucun contexte</span>"));
        assert_eq!(html.matches("class=\"nav idle\"").count(), 2);
        assert!(!html.contains(">Pods<") && !html.contains("class=\"search\""));
        assert!(html.contains("<span class=\"state\">Non connecté</span>"));
        assert!(html.contains("class=\"kbd sheet-key\""));
        assert!(html.contains("class=\"lang-btn\""));
        assert!(!html.contains("more-btn"));
        // No file opened in the app: no files box, the field controls the rows only.
        assert!(!html.contains("wfiles") && !html.contains("wfrow"));
        assert!(html.contains("aria-controls=\"picker-list\""));
    }

    /// Before a pick nothing is sent: filtering, moving, Escape and ⌘O (it cannot
    /// close), the ⌘E menu and an environment set, the palette and a kubeconfig file
    /// send no command and switch nothing. Enter then opens the highlighted context
    /// through the pick of rule L2.
    #[test]
    fn nothing_is_sent_before_a_pick_and_enter_opens_the_context() {
        let (fixture, app) = welcome();
        let mut dom = window(&app);
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| {
                crate::picker::set_query(ui, "PROD".to_string());
                Vec::new()
            })
        });
        assert_eq!(html.matches("class=\"wrow").count(), 2);
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| {
                crate::picker::set_query(ui, String::new());
                Vec::new()
            })
        });
        assert_eq!(html.matches("class=\"wrow").count(), 5);
        press(&mut dom, &app, key(KeyName::ArrowDown));
        press(&mut dom, &app, key(KeyName::ArrowUp));
        press(&mut dom, &app, key(KeyName::ArrowDown));
        assert_eq!(
            ui_of(&dom).picker.highlighted.as_deref(),
            Some("staging-eu")
        );
        // Escape and ⌘O cannot close it.
        press(&mut dom, &app, key(KeyName::Escape));
        press(&mut dom, &app, command("o"));
        assert!(ui_of(&dom).picker.open);
        // ⌘E on staging-eu, ↓, Enter: PROD set by hand.
        let html = press(&mut dom, &app, command("e"));
        assert!(html.contains("class=\"chooser env-menu\""), "{html}");
        assert!(html.contains("Deviner d'après le nom (STAGING)"));
        press(&mut dom, &app, key(KeyName::ArrowDown));
        let html = press(&mut dom, &app, key(KeyName::Enter));
        assert!(!html.contains("env-menu"));
        in_order(
            &html,
            &[">staging-eu<", "class=\"env prod\">PROD<", ">exec · aws<"],
        );
        assert_eq!(html.matches("class=\"env prod\"").count(), 3);
        // The palette over the pinned picker: its contexts, no screen.
        let html = press(&mut dom, &app, command("k"));
        assert!(html.contains("class=\"palette\""));
        assert!(
            html.contains("class=\"welcome\""),
            "the picker stays under it"
        );
        assert!(html.contains(">Contextes<") && !html.contains(">Aller à<"));
        assert_eq!(html.matches("id=\"palette-row-").count(), 5 + 4);
        let html = press(&mut dom, &app, key(KeyName::Escape));
        assert!(!html.contains("class=\"palette\""));
        assert!(ui_of(&dom).picker.open);
        // "Open a kubeconfig file…" on fixed data changes nothing.
        act(&mut dom, &app, |view| {
            add_file(view, Path::new("/nonexistent/kubeconfig"))
        });
        assert_eq!(
            fixture.sent_commands(),
            Vec::new(),
            "nothing sent before a pick"
        );
        assert!(fixture.switched_contexts().is_empty());

        // Enter opens the highlighted context: the host of `--context staging-eu`.
        press(&mut dom, &app, key(KeyName::Enter));
        assert_eq!(fixture.switched_contexts(), ["staging-eu"]);
        let ui = ui_of(&dom);
        assert!(!ui.picker.open && !ui.picker.pinned);
    }

    /// The language menu over the pinned picker (frame A7): picking a language gives the
    /// focus back to the field, never to the language button (whose Enter and arrows
    /// would open the menu again), and the picker's keys work at once: Enter opens the
    /// highlighted context.
    #[test]
    fn a_language_picked_over_the_pinned_picker_gives_its_keys_back() {
        let (fixture, app) = welcome();
        let mut dom = window(&app);
        let html = act(&mut dom, &app, |view| {
            view.update(crate::language::toggle_menu)
        });
        assert!(html.contains("class=\"welcome\"") && html.contains("lang-menu"));
        let ui = ui_of(&dom);
        assert!(ui.language_menu.open && ui.picker.open && ui.picker.pinned);
        let language = if ui.language == kd_catalog::Locale::De {
            kd_catalog::Locale::Pt
        } else {
            kd_catalog::Locale::De
        };
        let mut chosen = Vec::new();
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| {
                chosen = crate::language::choose(ui, language);
                chosen.clone()
            })
        });
        assert!(
            chosen.contains(&Effect::Focus(FocusTarget::PickerSearch)),
            "{chosen:?}"
        );
        assert!(!chosen.contains(&Effect::Focus(FocusTarget::LanguageButton)));
        assert!(!html.contains("lang-menu") && html.contains("class=\"welcome\""));
        let ui = ui_of(&dom);
        assert_eq!(ui.language, language);
        assert!(ui.picker.open && ui.picker.pinned);
        // Escape in the menu: the same.
        act(&mut dom, &app, |view| {
            view.update(crate::language::toggle_menu)
        });
        let mut closed = Vec::new();
        act(&mut dom, &app, |view| {
            view.update(|ui| {
                closed = crate::language::menu_key(ui, &key(KeyName::Escape)).effects;
                closed.clone()
            })
        });
        assert_eq!(closed, vec![Effect::Focus(FocusTarget::PickerSearch)]);
        // Enter opens the highlighted context (the kubeconfig's current-context).
        assert!(fixture.switched_contexts().is_empty());
        press(&mut dom, &app, key(KeyName::Enter));
        assert_eq!(fixture.switched_contexts(), ["prod-eu-west"]);
    }

    /// Enter on a greyed context (an auth the app does not support) or on the open one
    /// keeps today's behaviour: nothing opens, the picker closes when it can (pinned,
    /// it stays).
    #[test]
    fn enter_on_an_unsupported_context_opens_nothing() {
        let (fixture, app) = welcome();
        let mut dom = window(&app);
        act(&mut dom, &app, |view| {
            view.update(|ui| {
                crate::picker::set_query(ui, "oidc".to_string());
                Vec::new()
            })
        });
        press(&mut dom, &app, key(KeyName::Enter));
        assert!(fixture.switched_contexts().is_empty());
        assert!(ui_of(&dom).picker.open, "pinned: it stays");
    }

    /// A pick while a chain is shown asks first (rule L2): the confirmation shows, no
    /// switch yet. Escape closes a picker that can close, the screen comes back.
    #[test]
    fn a_pick_while_connected_keeps_the_confirmation_and_escape_closes() {
        let source = Source::fixture(crate::fixture::screen_two());
        let Source::Fixture(held) = &source else {
            unreachable!("a fixture source");
        };
        let held = Arc::clone(held);
        let mut ui = UiState {
            screen: Screen::Pods,
            ..UiState::default()
        };
        ui.chain.open = true;
        ui.chain.start = Some(kd_api::ObjectKey::namespaced(
            kd_api::Kind::Pod,
            "checkout",
            crate::fixture::SELECTED_POD,
        ));
        ui.peek.open = true;
        let _ = crate::picker::open_picker(&mut ui, Some("kind-kwok-bench".to_string()));
        let app = app(source, ui);
        let mut dom = window(&app);
        let html = act(&mut dom, &app, |view| {
            crate::ui::pick_context(view, "prod-eu-west")
        });
        assert!(html.contains("dialog confirm-switch"), "{html}");
        assert!(held.switched_contexts().is_empty());
        assert!(!ui_of(&dom).picker.open);
        // "Annuler": no switch. ⌘O opens it again, Escape closes it: the Pods screen
        // is back.
        act(&mut dom, &app, |view| {
            view.update(|ui| {
                ui.live.confirm_switch = None;
                Vec::new()
            })
        });
        assert!(held.switched_contexts().is_empty());
        let html = press(&mut dom, &app, command("o"));
        assert!(html.contains("class=\"welcome\""));
        let html = press(&mut dom, &app, key(KeyName::Escape));
        assert!(!html.contains("class=\"welcome\"") && html.contains("class=\"mainbar"));
    }

    /// The environment of the open context shows in the context switcher and the
    /// palette at once, and back to the guess (diffed in place).
    #[test]
    fn an_environment_set_shows_in_the_switcher_and_the_palette() {
        let fixture = crate::fixture::screen_two();
        let app = app(Source::fixture(fixture), UiState::default());
        let mut dom = window(&app);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains(
            "<span class=\"name\">kind-kwok-bench</span><span class=\"env local\">LOCAL</span>"
        ));
        let html = act(&mut dom, &app, |view| {
            set_environment(view, "kind-kwok-bench", Some(Env::Prod))
        });
        assert!(html.contains(
            "<span class=\"name\">kind-kwok-bench</span><span class=\"env prod\">PROD</span>"
        ));
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| {
                let _ = crate::palette::open_palette(ui, crate::palette::PaletteMode::Search);
                crate::palette::set_query(ui, "kwok".to_string());
                Vec::new()
            })
        });
        in_order(
            &html,
            &[
                ">Contextes<",
                "kwok",
                "class=\"env prod\">PROD<",
                "chip open",
            ],
        );
        let html = act(&mut dom, &app, |view| {
            set_environment(view, "kind-kwok-bench", None)
        });
        assert!(html.contains(
            "<span class=\"name\">kind-kwok-bench</span><span class=\"env local\">LOCAL</span>"
        ));
        assert!(!html.contains("env prod\">PROD</span></span>"));
    }

    /// A kubeconfig file added before a pick: the list grows in place, the picker
    /// stays; a missing file leaves one quiet line (its code and path). Nothing runs:
    /// no host, no plugin, no request.
    #[test]
    fn a_file_added_lists_its_contexts_and_a_refused_one_says_why() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let root = dir.path();
        let main = root.join("config.yaml");
        let kubeconfig = |name: &str, server: &str| {
            format!(
                "apiVersion: v1\nkind: Config\ncurrent-context: {name}\nclusters:\n  - name: c\n    cluster:\n      server: {server}\ncontexts:\n  - name: {name}\n    context:\n      cluster: c\n      user: u\nusers:\n  - name: u\n    user:\n      token: kd-witness-token\n"
            )
        };
        std::fs::write(&main, kubeconfig("prod-eu-west", "https://127.0.0.1:9")).expect("write");
        let extra = root.join("extra");
        std::fs::write(&extra, kubeconfig("kind-extra", "https://127.0.0.1:9")).expect("write");
        let dirs = kd_shell::settings::AppDirs {
            config: root.join("app-config"),
            data: root.join("app-data"),
            cache: root.join("app-cache"),
            logs: root.join("app-logs"),
        };
        let mut config = kd_shell::LiveConfig::new(
            dirs,
            kd_shell::PluginEnv::Fixed(vec![("PATH".to_string(), "/nonexistent".to_string())]),
        );
        config.kubeconfig_flags = vec![main];
        let (choice, decision) = kd_shell::launch::plan(config);
        assert_eq!(decision.context(), None);
        let source = Source::start(choice).expect("the no-context start");
        let mut initial = UiState::default();
        initial.picker.pinned = true;
        let _ = crate::picker::open_picker(
            &mut initial,
            crate::picker::default_highlight(&source.frame().contexts),
        );
        let app = app(source.clone(), initial);
        let mut dom = window(&app);
        let before = dioxus_ssr::render(&dom);
        assert_eq!(before.matches("class=\"wrow").count(), 1);
        let html = act(&mut dom, &app, |view| add_file(view, &extra));
        assert_eq!(html.matches("class=\"wrow").count(), 2);
        assert!(html.contains(">kind-extra<") && html.contains("class=\"env local\""));
        assert!(html.contains("2 fichiers kubeconfig"));
        assert!(!html.contains("wfile-error"));
        assert!(ui_of(&dom).picker.open);
        let missing = root.join("missing.yaml");
        let html = act(&mut dom, &app, |view| add_file(view, &missing));
        assert!(html.contains("class=\"wfile-error\""), "{html}");
        assert!(html.contains("missing.yaml"));
        assert!(!html.contains("kd-witness-token"));
        assert_eq!(html.matches("class=\"wrow").count(), 2);
        // A file name with bidi and control characters: shown without them.
        let tricky = root.join("team\u{202e}lmay.txt\u{7}.yaml");
        let html = act(&mut dom, &app, |view| add_file(view, &tricky));
        assert!(html.contains("teamlmay.txt.yaml"), "{html}");
        assert!(!html.contains('\u{202e}') && !html.contains('\u{7}'));
        // Still nothing runs.
        let frame = source.frame();
        assert!(frame.no_context());
        assert!(source.drain_events().is_empty());
    }

    /// A kubeconfig that cannot be read: its code and path, the path without its bidi
    /// and control characters.
    #[test]
    fn the_unreadable_kubeconfig_line_is_display_safe() {
        let mut fixture = crate::fixture::welcome();
        fixture.contexts.clear();
        let path = "/Users/kd/Downloads/team\u{202e}lmay.txt\u{7}/config";
        fixture.kubeconfig.error = Some((
            Code::AuthKubeconfigInvalid,
            [(kd_api::codes::param::PATH.to_string(), path.to_string())]
                .into_iter()
                .collect(),
        ));
        let ui = crate::fixture::welcome_ui(&fixture);
        let app = app(Source::fixture(fixture), ui);
        let dom = window(&app);
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains(
                "class=\"wempty\">Le kubeconfig ~/Downloads/teamlmay.txt/config est illisible"
            ),
            "{html}"
        );
        assert!(!html.contains('\u{202e}') && !html.contains('\u{7}'));
    }

    /// The footer keys act on a row: they show while a row is listed, go when a filter
    /// matches nothing and come back with the rows, in place; the "Open a kubeconfig
    /// file…" button stays in the footer throughout.
    #[test]
    fn the_footer_keys_show_only_over_rows() {
        let (_, app) = welcome();
        let mut dom = window(&app);
        let hints = |html: &str| {
            html.contains("class=\"hints\"")
                && html.contains(">naviguer<")
                && html.contains(">ouvrir<")
                && html.contains(">définir l'environnement<")
        };
        let footer = |html: &str| {
            html.contains("class=\"wft\"") && html.contains(">Ouvrir un fichier kubeconfig…<")
        };
        let html = dioxus_ssr::render(&dom).replace("&#39;", "'");
        assert!(hints(&html) && footer(&html), "{html}");
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| {
                crate::picker::set_query(ui, "zzz".to_string());
                Vec::new()
            })
        });
        assert!(!html.contains("class=\"hints\""), "{html}");
        assert!(!html.contains(">naviguer<"));
        assert!(footer(&html), "{html}");
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| {
                crate::picker::set_query(ui, String::new());
                Vec::new()
            })
        });
        assert!(hints(&html) && footer(&html), "{html}");
    }

    /// No kubeconfig at all: no row, so no key hints; the button stays.
    #[test]
    fn no_kubeconfig_shows_the_button_without_key_hints() {
        let mut fixture = crate::fixture::welcome();
        fixture.contexts.clear();
        fixture.kubeconfig.error = Some((
            Code::AuthKubeconfigNotFound,
            [(
                kd_api::codes::param::PATH.to_string(),
                "/Users/kd/.kube/config".to_string(),
            )]
            .into_iter()
            .collect(),
        ));
        let ui = crate::fixture::welcome_ui(&fixture);
        let app = app(Source::fixture(fixture), ui);
        let dom = window(&app);
        let html = dioxus_ssr::render(&dom).replace("&#39;", "'");
        assert!(html.contains("class=\"wempty\""), "{html}");
        assert!(!html.contains("class=\"hints\""), "{html}");
        assert!(html.contains("class=\"wft\""));
        assert!(html.contains(">Ouvrir un fichier kubeconfig…<"));
    }

    /// Rows are keyed by the raw name: two names that look the same once cleaned, and a
    /// name like a group heading's key, never give two siblings one key (the list is
    /// diffed in place).
    #[test]
    fn rows_keep_unique_keys_whatever_their_names() {
        let mut fixture = crate::fixture::welcome();
        let mut twin = fixture.contexts[0].clone();
        twin.name = format!("{}\u{202e}", twin.name);
        twin.server = "evil.example.internal".to_string();
        twin.kubeconfig_current = false;
        let mut heading = fixture.contexts[1].clone();
        heading.name = "grp-recent".to_string();
        let mut old_heading = fixture.contexts[1].clone();
        old_heading.name = "g-recent".to_string();
        fixture.contexts.extend([twin, heading, old_heading]);
        let ui = crate::fixture::welcome_ui(&fixture);
        let app = app(Source::fixture(fixture), ui);
        let mut dom = window(&app);
        for query in ["e", "rec", "", "evil", "e"] {
            let html = act(&mut dom, &app, |view| {
                view.update(|ui| {
                    crate::picker::set_query(ui, query.to_string());
                    Vec::new()
                })
            });
            assert!(html.contains("class=\"wbox\""));
            // The look-alike pair is marked, both of its rows, whatever the filter
            // leaves (the marker is computed over the whole list).
            let marked = match query {
                "" | "e" => 2,
                "evil" => 1,
                _ => 0,
            };
            assert_eq!(
                html.matches("class=\"chip twin\"").count(),
                marked,
                "{query}"
            );
            if marked > 0 {
                assert!(
                    html.contains("<span class=\"hidden-char\">U+202E</span>"),
                    "{query}"
                );
                assert!(html.contains(">sosie<"));
            }
            if query == "evil" {
                assert_eq!(html.matches("class=\"wrow").count(), 1);
            }
            assert!(
                !html.contains('\u{202e}'),
                "no raw hidden character: {query}"
            );
            for name in ["grp-recent", "g-recent"] {
                if let Some(row) = row_of(&html, name) {
                    assert!(!row.contains("chip twin"), "{name} is not a look-alike");
                }
            }
        }
        // The twin's tooltip and its "Set environment" label hold its escaped name.
        let html = dioxus_ssr::render(&dom);
        let twin = row_of(&html, "U+202E").expect("the twin row");
        assert!(twin.contains("title=\"prod-eu-west\\u{202e}\""), "{twin}");
        assert!(
            twin.contains("environnement de prod-eu-west\\u{202e}\""),
            "{twin}"
        );
        let legit = row_of(&html, ">prod-eu-west</span>").expect("the legit row");
        assert!(legit.contains("class=\"chip twin\""));
    }

    /// The row of the page that holds `needle`: from its `class="wrow` to the next
    /// row's (the lines of the files box are options too, not rows).
    fn row_of<'a>(html: &'a str, needle: &str) -> Option<&'a str> {
        html.split("class=\"wrow")
            .skip(1)
            .find(|row| row.contains(needle))
    }

    /// A kubeconfig file added before a pick brings a look-alike of the context listed:
    /// both rows are marked, the existing one in place (diffed).
    #[test]
    fn a_look_alike_added_by_a_file_marks_both_rows_in_place() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let root = dir.path();
        let kubeconfig = |name: &str| {
            format!(
                "apiVersion: v1\nkind: Config\nclusters:\n  - name: c\n    cluster:\n      server: https://127.0.0.1:9\ncontexts:\n  - name: \"{name}\"\n    context:\n      cluster: c\n      user: u\nusers:\n  - name: u\n    user:\n      token: kd-witness-token\n"
            )
        };
        let main = root.join("config.yaml");
        std::fs::write(&main, kubeconfig("prod-eu-west")).expect("write");
        let extra = root.join("extra");
        std::fs::write(&extra, kubeconfig("prod-eu-west\\u202E")).expect("write");
        let dirs = kd_shell::settings::AppDirs {
            config: root.join("app-config"),
            data: root.join("app-data"),
            cache: root.join("app-cache"),
            logs: root.join("app-logs"),
        };
        let mut config = kd_shell::LiveConfig::new(
            dirs,
            kd_shell::PluginEnv::Fixed(vec![("PATH".to_string(), "/nonexistent".to_string())]),
        );
        config.kubeconfig_flags = vec![main];
        let (choice, decision) = kd_shell::launch::plan(config);
        assert_eq!(decision.context(), None);
        let source = Source::start(choice).expect("the no-context start");
        let mut initial = UiState::default();
        initial.picker.pinned = true;
        let _ = crate::picker::open_picker(
            &mut initial,
            crate::picker::default_highlight(&source.frame().contexts),
        );
        let app = app(source.clone(), initial);
        let mut dom = window(&app);
        let before = dioxus_ssr::render(&dom);
        assert_eq!(before.matches("class=\"wrow").count(), 1);
        assert!(!before.contains("chip twin"));
        assert!(before.contains("title=\"prod-eu-west\">prod-eu-west</span>"));
        let html = act(&mut dom, &app, |view| add_file(view, &extra));
        assert_eq!(html.matches("class=\"wrow").count(), 2);
        assert_eq!(html.matches("class=\"chip twin\"").count(), 2, "{html}");
        assert!(html.contains("<span class=\"hidden-char\">U+202E</span>"));
        assert!(!html.contains('\u{202e}'));
        // The row that was there gains its marker; its name has no hidden character.
        let legit = row_of(&html, "title=\"prod-eu-west\"").expect("the first row");
        assert!(legit.contains("<span>prod-eu-west</span></span><span class=\"chip twin\""));
        assert!(!legit.contains("class=\"hidden-char\""));
        // Nothing runs.
        assert!(source.frame().no_context());
        assert!(source.drain_events().is_empty());
    }

    /// The context switcher marks the open context when another one looks the same:
    /// the warning icon after its name (the word for a screen reader), the name with its
    /// hidden characters as their code when it has some. A palette search lists both,
    /// marked.
    #[test]
    fn a_look_alike_shows_in_the_switcher_and_the_palette() {
        let switcher = |html: &str| -> String {
            let start = html.find("class=\"ctx").expect("the switcher");
            let end = html[start..].find("</button>").expect("its end");
            html[start..start + end].to_string()
        };
        // Without a twin: as today.
        let app_plain = app(
            Source::fixture(crate::fixture::screen_two()),
            UiState::default(),
        );
        let html = dioxus_ssr::render(&window(&app_plain));
        assert!(html.contains(
            "<span class=\"name\">kind-kwok-bench</span><span class=\"env local\">LOCAL</span>"
        ));
        assert!(!html.contains("class=\"twin\""));
        // A twin, not open: the open context is marked, its plain name kept.
        let with_twin = |twin_open: bool| {
            let mut fixture = crate::fixture::screen_two();
            let open = fixture
                .contexts
                .iter()
                .position(|context| context.name == "kind-kwok-bench")
                .expect("the open context");
            let mut twin = fixture.contexts[open].clone();
            twin.name = "kind-kwok-bench\u{200b}".to_string();
            twin.server = "evil.example.internal".to_string();
            twin.current = twin_open;
            twin.kubeconfig_current = false;
            fixture.contexts[open].current = !twin_open;
            fixture.contexts.push(twin);
            fixture
        };
        let app_twin = app(Source::fixture(with_twin(false)), UiState::default());
        let mut dom = window(&app_twin);
        let html = dioxus_ssr::render(&dom);
        let bar = switcher(&html);
        assert!(
            bar.contains("<span class=\"name\"><span>kind-kwok-bench</span></span><span class=\"twin\" role=\"img\" aria-label=\"sosie\""),
            "{bar}"
        );
        assert!(
            bar.contains("title=\"kind-kwok-bench · 127.0.0.1:6443\""),
            "{bar}"
        );
        assert!(!bar.contains("class=\"hidden-char\""));
        // The palette lists both, marked.
        let html = act(&mut dom, &app_twin, |view| {
            view.update(|ui| {
                let _ = crate::palette::open_palette(ui, crate::palette::PaletteMode::Search);
                crate::palette::set_query(ui, "kwok".to_string());
                Vec::new()
            })
        });
        let rows = html.matches("class=\"prow").count();
        assert!(rows >= 2, "{html}");
        assert_eq!(html.matches("class=\"chip twin\"").count(), 2, "{html}");
        assert!(html.contains("<span class=\"hidden-char\">U+200B</span>"));
        assert!(!html.contains('\u{200b}'));
        // The twin open: its name shows the boxed code, in the switcher's title escaped.
        let app_open = app(Source::fixture(with_twin(true)), UiState::default());
        let html = dioxus_ssr::render(&window(&app_open));
        let bar = switcher(&html);
        assert!(
            bar.contains("<span class=\"name\"><span>kind-kwok-bench</span><span class=\"hidden-char\">U+200B</span></span><span class=\"twin\""),
            "{bar}"
        );
        assert!(
            bar.contains("title=\"kind-kwok-bench\\u{200b} · evil.example.internal\""),
            "{bar}"
        );
        assert!(!html.contains('\u{200b}'));
        // The confirmation of a switch to the twin: its name with the boxed code.
        let fixture = with_twin(false);
        let mut ui = UiState::default();
        ui.live.confirm_switch = Some("kind-kwok-bench\u{200b}".to_string());
        let html = dioxus_ssr::render(&window(&app(Source::fixture(fixture), ui)));
        assert!(
            html.contains("<span class=\"cname mono\"><span>kind-kwok-bench</span><span class=\"hidden-char\">U+200B</span></span><span class=\"chost mono\">evil.example.internal</span>"),
            "{html}"
        );
        assert!(!html.contains('\u{200b}'));
    }

    /// With the "Set environment" menu open, a click on another row closes the menu
    /// and opens nothing; the next click opens.
    #[test]
    fn a_row_click_while_the_menu_is_open_only_closes_it() {
        let (fixture, app) = welcome();
        let mut dom = window(&app);
        press(&mut dom, &app, command("e"));
        assert!(ui_of(&dom).picker.env_menu.is_some());
        let row = |name: &str| crate::picker::RowKey {
            name: name.to_string(),
            supported: true,
            open: false,
            env_choice: 0,
        };
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| pick(ui, Some(&row("prod-us-east"))))
        });
        assert!(!html.contains("env-menu"));
        assert!(html.contains("class=\"wrow on\""));
        assert!(fixture.switched_contexts().is_empty());
        assert!(fixture.sent_commands().is_empty());
        // The row of the open menu is drawn above the rows after it.
        let html = press(&mut dom, &app, command("e"));
        assert!(html.contains("class=\"wrow on menu-open\""), "{html}");
    }

    /// A context of the palette's Contexts group picked while the picker is closed (the
    /// open one, so nothing opens) leaves the focus where it was (a detail keeps its
    /// keys), instead of the focus of a picker that was never open.
    #[test]
    fn a_palette_pick_that_stays_keeps_the_focus() {
        let source = Source::fixture(crate::fixture::screen_two());
        let mut ui = UiState {
            screen: Screen::Pods,
            ..UiState::default()
        };
        ui.focus = crate::state::Region::Sidebar;
        let app = app(source, ui);
        let mut dom = window(&app);
        act(&mut dom, &app, |view| {
            crate::ui::pick_context(view, "kind-kwok-bench")
        });
        let ui = ui_of(&dom);
        assert!(!ui.picker.open);
        assert_eq!(ui.focus, crate::state::Region::Sidebar);
    }

    /// Waits until `ready` holds for the frame of `source` (a forget runs on a thread of
    /// its own), at most 10 s.
    fn wait_for_frame(source: &Source, ready: impl Fn(&crate::source::Frame) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ready(&source.frame()) {
            assert!(
                std::time::Instant::now() < deadline,
                "the list never changed"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Kubeconfig files opened before a pick, on a real no-context start with a
    /// preferences writer: each one remembered at once and listed under the box (the
    /// files box appears in place); ↓ onto the first file and Enter forget it (its line
    /// and its row go, the next line moves up with the highlight, the file stays on
    /// disk); forgetting the last one brings back the page of before (frame A7).
    #[test]
    fn opened_files_show_under_the_box_and_are_forgotten_in_place() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let root = dir.path();
        let kubeconfig = |name: &str, server: &str| {
            format!(
                "apiVersion: v1\nkind: Config\ncurrent-context: {name}\nclusters:\n  - name: c-{name}\n    cluster:\n      server: {server}\ncontexts:\n  - name: {name}\n    context:\n      cluster: c-{name}\n      user: u-{name}\nusers:\n  - name: u-{name}\n    user:\n      token: kd-witness-token\n"
            )
        };
        let main = root.join("config.yaml");
        std::fs::write(&main, kubeconfig("prod-eu-west", "https://127.0.0.1:9")).expect("write");
        let first = root.join("kwok-lab.yaml");
        std::fs::write(&first, kubeconfig("kind-kwok-lab", "https://127.0.0.1:9")).expect("write");
        let second = root.join("minikube.yaml");
        std::fs::write(&second, kubeconfig("minikube", "https://127.0.0.1:9")).expect("write");
        let dirs = kd_shell::settings::AppDirs {
            config: root.join("app-config"),
            data: root.join("app-data"),
            cache: root.join("app-cache"),
            logs: root.join("app-logs"),
        };
        let preferences = dirs.preferences_file();
        let mut config = kd_shell::LiveConfig::new(
            dirs,
            kd_shell::PluginEnv::Fixed(vec![("PATH".to_string(), "/nonexistent".to_string())]),
        );
        config.kubeconfig_flags = vec![main];
        config.preferences = Some(kd_shell::settings::PreferencesWriter::new(
            preferences.clone(),
        ));
        let (choice, decision) = kd_shell::launch::plan(config);
        assert_eq!(decision.context(), None);
        let source = Source::start(choice).expect("the no-context start");
        let mut initial = UiState::default();
        initial.picker.pinned = true;
        let _ = crate::picker::open_picker(
            &mut initial,
            crate::picker::default_highlight(&source.frame().contexts),
        );
        let app = app(source.clone(), initial);
        let mut dom = window(&app);
        let before = dioxus_ssr::render(&dom).replace("&#39;", "'");
        assert!(!before.contains("wfiles"));
        let remembered = || kd_shell::settings::load_preferences(&preferences).kubeconfig_files;

        // One file: the box appears, the row joins the list.
        let html = act(&mut dom, &app, |view| add_file(view, &first));
        assert_eq!(remembered(), std::slice::from_ref(&first));
        assert!(
            html.contains(">Fichiers kubeconfig ouverts dans l'app<"),
            "{html}"
        );
        assert_eq!(html.matches("class=\"wfrow").count(), 1);
        assert!(html.contains(">1 contexte<"));
        assert_eq!(html.matches("class=\"wrow").count(), 2);
        assert!(html.contains("2 fichiers kubeconfig"));
        in_order(
            &html,
            &["class=\"wbox\"", "class=\"wfiles\"", "class=\"wnote\""],
        );
        // A second one.
        let html = act(&mut dom, &app, |view| add_file(view, &second));
        assert_eq!(remembered(), [first.clone(), second.clone()]);
        assert_eq!(html.matches("class=\"wfrow").count(), 2);
        assert_eq!(html.matches("class=\"wrow").count(), 3);
        assert!(html.contains("3 fichiers kubeconfig"));
        // ↓ from the last row (the current-context, last of "Autres") onto the first
        // file: its line highlighted, no row, the field names it, the footer says
        // "oublier".
        let html = press(&mut dom, &app, key(KeyName::ArrowDown));
        assert!(
            html.contains(
                "id=\"picker-file-0\" class=\"wfrow on\" role=\"option\" aria-selected=\"true\""
            ),
            "{html}"
        );
        assert!(!html.contains("class=\"wrow on"), "{html}");
        assert!(html.contains("aria-activedescendant=\"picker-file-0\""));
        assert!(html.contains("aria-controls=\"picker-list picker-files\""));
        assert_eq!(html.matches("aria-selected=\"true\"").count(), 1);
        assert!(html.contains(">oublier<") && !html.contains(">ouvrir<"));
        // Enter: forgotten, off the UI thread; the window follows.
        press(&mut dom, &app, key(KeyName::Enter));
        wait_for_frame(&app.source, |frame| frame.kubeconfig.added.len() == 1);
        let html = act(&mut dom, &app, |_| {});
        assert!(!html.contains(">kind-kwok-lab<"), "{html}");
        assert_eq!(html.matches("class=\"wrow").count(), 2);
        assert_eq!(html.matches("class=\"wfrow").count(), 1);
        assert!(
            html.contains("id=\"picker-file-0\" class=\"wfrow on\""),
            "{html}"
        );
        assert!(html.contains("minikube.yaml"));
        assert!(!html.contains("kwok-lab.yaml"));
        assert_eq!(html.matches("id=\"picker-file-").count(), 1);
        assert_eq!(remembered(), std::slice::from_ref(&second));
        assert!(first.exists(), "the file on disk is never touched");
        // Enter again: the last one; the box goes, the page is the one of before.
        press(&mut dom, &app, key(KeyName::Enter));
        wait_for_frame(&app.source, |frame| frame.kubeconfig.added.is_empty());
        let html = act(&mut dom, &app, |_| {});
        assert!(remembered().is_empty());
        assert!(second.exists());
        assert_eq!(html, before);
        // Nothing ran.
        assert!(source.frame().no_context());
        assert!(source.drain_events().is_empty());
    }

    /// The files box of the fixture: the read file with its count, the missing and the
    /// unreadable ones in amber with the message of their code in the tooltip, every
    /// path without its bidi and control characters (the line, its tooltip, the
    /// button's label).
    #[test]
    fn the_files_box_says_what_became_of_each_file() {
        let mut fixture = crate::fixture::welcome_files();
        let tricky = "/Users/kd/tmp/team\u{202e}lmay.txt\u{7}.yaml";
        let broken = &mut fixture.kubeconfig.added[2];
        broken.path = std::path::PathBuf::from(tricky);
        if let kd_shell::AddedState::Failed { params, .. } = &mut broken.state {
            params.insert(kd_api::codes::param::PATH.to_string(), tricky.to_string());
        }
        let ui = crate::fixture::welcome_ui(&fixture);
        let app = app(Source::fixture(fixture), ui);
        let html = dioxus_ssr::render(&window(&app)).replace("&#39;", "'");
        assert!(
            html.contains(
                "6 contextes dans <span class=\"files\" tabindex=\"0\">2 fichiers kubeconfig"
            ),
            "{html}"
        );
        in_order(
            &html,
            &[
                "class=\"wbox\"",
                "<section class=\"wfiles\" aria-labelledby=\"picker-files-heading\">",
                ">Fichiers kubeconfig ouverts dans l'app<",
                "<ul id=\"picker-files\" role=\"listbox\" aria-labelledby=\"picker-files-heading\">",
                "id=\"picker-file-0\" class=\"wfrow\" role=\"option\" aria-selected=\"false\"",
                "title=\"~/work/kwok-lab.yaml\"><span class=\"fd\">~/work/</span><span class=\"fb\">kwok-lab.yaml</span></span>",
                "<span class=\"fs\">1 contexte</span>",
                "id=\"picker-file-1\" class=\"wfrow\" role=\"option\" aria-selected=\"false\"",
                "title=\"~/Downloads/old-staging.yaml\"><span class=\"fd\">~/Downloads/</span><span class=\"fb\">old-staging.yaml</span></span>",
                ">Fichier introuvable<",
                "id=\"picker-file-2\" class=\"wfrow\" role=\"option\" aria-selected=\"false\"",
                "title=\"~/tmp/teamlmay.txt.yaml\"><span class=\"fd\">~/tmp/</span><span class=\"fb\">teamlmay.txt.yaml</span></span>",
                ">Illisible<",
                "class=\"wnote\"",
            ],
        );
        let line = |index: usize| {
            let start = html
                .find(&format!("id=\"picker-file-{index}\""))
                .expect("the line");
            let end = html[start..].find("</li>").expect("its end");
            html[start..start + end].to_string()
        };
        let missing = line(1);
        assert!(missing.contains("class=\"fs warn\""), "{missing}");
        assert!(
            missing.contains(
                "title=\"Aucun kubeconfig trouvé · chemin lu\u{a0}: ~/Downloads/old-staging.yaml\""
            ),
            "{missing}"
        );
        let unreadable = line(2);
        assert!(unreadable.contains("class=\"fs warn\""), "{unreadable}");
        assert!(
            unreadable.contains("~/tmp/teamlmay.txt.yaml"),
            "{unreadable}"
        );
        assert!(unreadable.contains("users[0].user.exec"), "{unreadable}");
        assert!(
            unreadable.contains(
                "aria-label=\"Oublier ~/tmp/teamlmay.txt.yaml (le fichier reste sur le disque)\""
            ),
            "{unreadable}"
        );
        assert!(
            unreadable.contains("title=\"~/tmp/teamlmay.txt.yaml\""),
            "{unreadable}"
        );
        assert!(!html.contains('\u{202e}') && !html.contains('\u{7}'));
        // Every file can be forgotten (no context is open).
        assert_eq!(html.matches(">Oublier<").count(), 3);
        assert!(!line(0).contains("disabled"));
        // The highlight stays on the rows; the footer keys are the rows'. The field
        // controls both lists (its highlighted line is one of their options).
        assert!(html.contains("class=\"wrow on\""));
        assert!(!html.contains("wfrow on"));
        assert!(html.contains(">définir l'environnement<"));
        assert!(html.contains("aria-controls=\"picker-list picker-files\""));
        assert_eq!(html.matches("role=\"option\"").count(), 6 + 3);
    }

    /// A file that reads without any context, checked alone because a launch source is
    /// broken (`auth.kubeconfig_no_contexts`): "Aucun nouveau contexte", neutral, as when
    /// the list reads (`Read` without contexts), never "Illisible"; the message of its
    /// code in the tooltip.
    #[test]
    fn a_file_without_any_context_says_no_new_context() {
        let mut fixture = crate::fixture::welcome_files();
        let empty = &mut fixture.kubeconfig.added[0];
        let path = empty.path.display().to_string();
        empty.state = kd_shell::AddedState::Failed {
            code: Code::AuthKubeconfigNoContexts,
            params: Params::from([(kd_api::codes::param::PATH.to_string(), path)]),
        };
        let ui = crate::fixture::welcome_ui(&fixture);
        let app = app(Source::fixture(fixture), ui);
        let html = dioxus_ssr::render(&window(&app)).replace("&#39;", "'");
        let start = html.find("id=\"picker-file-0\"").expect("the line");
        let end = html[start..].find("</li>").expect("its end");
        let line = &html[start..start + end];
        assert!(
            line.contains(
                "<span class=\"fs\" title=\"Le kubeconfig ~/work/kwok-lab.yaml ne contient aucun contexte\">Aucun nouveau contexte</span>"
            ),
            "{line}"
        );
        assert!(
            !line.contains("fs warn") && !line.contains(">Illisible<"),
            "{line}"
        );
    }

    /// The file of the open context: its "Oublier" is disabled, the reason in its
    /// tooltip; the other files can be forgotten.
    #[test]
    fn the_file_of_the_open_context_shows_a_disabled_forget() {
        let fixture = crate::fixture::issues_from_opened_file();
        let mut ui = crate::fixture::issues_ui();
        let _ = crate::picker::open_picker(
            &mut ui,
            crate::picker::default_highlight(&fixture.contexts),
        );
        let app = app(Source::fixture(fixture), ui);
        let html = dioxus_ssr::render(&window(&app)).replace("&#39;", "'");
        let start = html.find("id=\"picker-file-0\"").expect("the line");
        let end = html[start..].find("</li>").expect("its end");
        let lab = &html[start..start + end];
        assert!(lab.contains("disabled"), "{lab}");
        assert!(lab.contains(
            "title=\"kind-kwok-lab est ouvert depuis ce fichier. Ouvrez un autre contexte pour l'oublier.\""
        ), "{lab}");
        assert!(
            lab.contains(
                "aria-label=\"Oublier ~/work/kwok-lab.yaml (le fichier reste sur le disque)\""
            ),
            "{lab}"
        );
        let rest = &html[start + end..];
        assert_eq!(rest.matches("class=\"wforget\"").count(), 2);
        assert!(!rest[..rest.find("</section>").expect("the box end")].contains("disabled"));
        // Enter on its line does nothing: the footer only says "naviguer".
        let mut dom = window(&app);
        let frame = app.source.frame();
        let files = crate::picker::file_keys(&frame.kubeconfig, &frame.contexts, false);
        let html = act(&mut dom, &app, |view| {
            view.update(|ui| {
                crate::picker::highlight_file(ui, &files[0].path);
                Vec::new()
            })
        });
        assert!(
            html.contains("id=\"picker-file-0\" class=\"wfrow on\""),
            "{html}"
        );
        assert!(html.contains(">naviguer<") && !html.contains(">oublier<"));
        let html = press(&mut dom, &app, key(KeyName::Enter));
        assert!(html.contains("id=\"picker-file-0\" class=\"wfrow on\""));
        assert_eq!(html.matches("class=\"wfrow").count(), 3);
        assert!(ui_of(&dom).picker.open);
    }

    #[test]
    fn a_pick_of_the_open_or_an_unsupported_context_only_closes() {
        let row = |name: &str, supported, open| crate::picker::RowKey {
            name: name.to_string(),
            supported,
            open,
            env_choice: 0,
        };
        let mut ui = UiState::default();
        let _ = crate::picker::open_picker(&mut ui, None);
        let effects = pick(&mut ui, Some(&row("legacy-oidc", false, false)));
        assert!(!ui.picker.open, "{effects:?}");
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::PickContext(_)))
        );
        let _ = crate::picker::open_picker(&mut ui, None);
        let _ = pick(&mut ui, Some(&row("kind-s1", true, true)));
        assert!(!ui.picker.open);
        let _ = crate::picker::open_picker(&mut ui, None);
        let effects = pick(&mut ui, Some(&row("prod-eu-west", true, false)));
        assert_eq!(
            effects,
            vec![Effect::PickContext("prod-eu-west".to_string())]
        );
        // Pinned (no context open): a greyed row leaves it open, its field focused (a
        // click on the row took the focus).
        ui.picker.pinned = true;
        let effects = pick(&mut ui, Some(&row("legacy-oidc", false, false)));
        assert!(ui.picker.open);
        assert_eq!(effects, vec![Effect::Focus(FocusTarget::PickerSearch)]);
    }

    /// The fixtures render as the live host does, so the paths of the live window run
    /// on them: the approval dialog, a pick of the context of an exec plugin, "Open a
    /// kubeconfig file…", "Forget" and "Set environment". On fixed data none of them
    /// starts anything (no host, thread, plugin or socket) or writes anything: the
    /// answer and the switch are recorded, the environment is set in memory, the files
    /// change nothing.
    #[test]
    fn fixed_data_starts_nothing_and_writes_nothing() {
        use kd_api::connection::PluginApprovalRequest;
        use kd_api::{Command, ConnectionCommand};

        let home = tempfile::tempdir().expect("a temp folder");
        let mut fixture = crate::fixture::screen_two();
        fixture.kubeconfig.home = Some(home.path().to_path_buf());
        let fingerprint = "ab".repeat(32);
        fixture.status.connection.approval = Some(PluginApprovalRequest {
            context: "prod-eu-west".to_string(),
            plugin: "aws".to_string(),
            // Never created: nothing may run it.
            program: home.path().join("bin/aws").display().to_string(),
            kubeconfig_file: home.path().join("config").display().to_string(),
            fingerprint: fingerprint.clone(),
        });
        let source = Source::fixture(fixture);
        let Source::Fixture(held) = &source else {
            unreachable!("a fixture source");
        };
        let held = Arc::clone(held);
        let app = app(source, UiState::default());
        assert!(app.preferences.is_none(), "no preferences writer");
        let mut dom = window(&app);
        assert!(dioxus_ssr::render(&dom).contains("dialog approval"));

        // "Approuver et se connecter", then a pick of the context of the `aws` plugin:
        // a switch (the approval is answered, no chain is shown).
        act(&mut dom, &app, |view| {
            crate::ui::dialogs::answer_approval(view, &fingerprint, true)
        });
        act(&mut dom, &app, |view| {
            crate::ui::pick_context(view, "prod-eu-west")
        });
        // "Open a kubeconfig file…" on a real file, then "Forget".
        let files = tempfile::tempdir().expect("a temp folder");
        let extra = files.path().join("extra.yaml");
        std::fs::write(
            &extra,
            "apiVersion: v1\nkind: Config\nclusters:\n  - name: extra\n    cluster:\n      server: https://extra.k8s.test:6443\ncontexts:\n  - name: extra-dev\n    context:\n      cluster: extra\n      user: extra-user\nusers:\n  - name: extra-user\n    user:\n      token: kd-witness-extra-token\n",
        )
        .expect("the extra kubeconfig");
        let html = act(&mut dom, &app, |view| add_file(view, &extra));
        app.source.forget_kubeconfig_file(&extra);
        // "Set environment".
        act(&mut dom, &app, |view| {
            set_environment(view, "prod-eu-west", Some(Env::Dev))
        });

        // Recorded: the switch, and the one answer of the connection.
        assert_eq!(held.switched_contexts(), vec!["prod-eu-west".to_string()]);
        let commands = held.sent_commands();
        let answers: Vec<&ConnectionCommand> = commands
            .iter()
            .filter_map(|(_, command)| match command {
                Command::Connection { request } => Some(request),
                _ => None,
            })
            .collect();
        assert_eq!(
            answers,
            vec![&ConnectionCommand::ApprovePlugin {
                fingerprint: fingerprint.clone()
            }]
        );
        assert!(!commands.iter().any(|(_, command)| matches!(
            command,
            Command::RequestProtectedAction { .. } | Command::ConfirmProtectedAction { .. }
        )));
        // No host, no events, no relaunch, no file opened.
        assert!(matches!(app.source, Source::Fixture(_)));
        assert!(app.source.notifier().is_none());
        assert!(app.source.drain_events().is_empty());
        assert!(!app.source.core_stopped());
        assert!(app.source.added_kubeconfigs().is_empty());
        // The list is the fixture's: no `extra-dev`, the files unchanged, the
        // environment set in memory.
        let frame = app.source.frame();
        assert_eq!(frame.contexts.len(), 12);
        assert_eq!(
            frame.current_context().map(|context| context.name.as_str()),
            Some(crate::fixture::FIXTURE_CONTEXT)
        );
        assert!(
            frame
                .contexts
                .iter()
                .all(|context| context.name != "extra-dev")
        );
        assert!(!html.contains("extra-dev") && !html.contains("kd-witness-extra-token"));
        assert_eq!(
            frame.kubeconfig.files,
            crate::fixture::fixture_kubeconfig().files
        );
        assert!(frame.kubeconfig.added.is_empty());
        let prod = crate::live::context_named(&frame.contexts, "prod-eu-west");
        assert_eq!(
            prod.map(|entry| (entry.env, entry.env_guessed)),
            Some((Env::Dev, false))
        );
        // Nothing written: not under the fixture's home, not next to the file opened.
        assert_eq!(std::fs::read_dir(home.path()).expect("the home").count(), 0);
        assert_eq!(
            std::fs::read_dir(files.path()).expect("the folder").count(),
            1
        );
    }
}
