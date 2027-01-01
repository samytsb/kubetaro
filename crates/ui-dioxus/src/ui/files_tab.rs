//! The "Files" tab of a Pod: the bar (container, path, what the folder allows), the folder,
//! the copy that runs, and the line of the limits. Its state and its keys are in
//! [`crate::pod_files`].

use dioxus::html::geometry::PixelsVector2D;
use dioxus::prelude::*;

use kd_api::detail::{DetailSummary, DetailTab, DetailView};
use kd_api::pod_files::{
    CopyDone, CopyKind, CopyState, FileCopy, FileEntry, FileKind, FilesEnd, Folder, FolderState,
    LeftOut, LinkTo, MAX_COPY_BYTES, MAX_COPY_ENTRIES, SendFacts, SendProblem, last_name,
    parent_path,
};
use kd_api::pod_shell::ShellEnd;
use kd_api::protected::ProtectedAction;
use kd_api::{Command, ObjectKey};
use kd_catalog::keys as text;
use kd_catalog::pod_files::keys;

use super::protected::reason_text;
use super::{View, icons};
use crate::keys::{Effect, focus_back, focus_region};
use crate::logs::line_window;
use crate::pod_files::{self as tab, Field, FilesUi, NoCopy, ROW, shown_name};
use crate::protected::gone_block;
use crate::state::{DetailUi, Region};
use crate::text::display_safe;

/// The most folders of a path the bar names: the first, then the last ones.
const CRUMBS: usize = 6;

/// The Files tab.
pub fn render(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let files = &state.files;
    let body = if !files.open {
        prompt(view)
    } else {
        match files.shown.as_ref().map(|shown| &shown.state) {
            None | Some(FolderState::Reading) => reading(view, files),
            Some(FolderState::Read(folder)) => rows(view, files, folder),
            Some(FolderState::Failed(end)) => failed(view, files, end),
        }
    };
    rsx! {
        div { class: "pod-files",
            {bar(view, state, detail)}
            {body}
            {strip(view, files, &state.key)}
            {foot(view, files)}
        }
    }
}

// ------------------------------------------------------------------ the bar

/// The container, the way up, the path, then what the folder allows.
fn bar(view: &View, state: &DetailUi, detail: Option<&DetailView>) -> Element {
    let catalog = view.catalog();
    let files = &state.files;
    let up = parent_path(&files.path).is_some() && files.open;
    let up_label = catalog.text(keys::PARENT);
    let again_label = catalog.text(keys::AGAIN);
    // The error would take the place of what was read.
    let reach = Reach::of(view);
    let away = files.open && reach.is_out();
    let again_title = if files.open {
        reach.says(None, &again_label)
    } else {
        again_label.clone()
    };
    let up_view = view.clone();
    let again_view = view.clone();
    let tools = files.folder().map(|folder| tools(view, state, folder));
    rsx! {
        div { class: "fl-bar",
            {containers(view, files, detail)}
            button {
                class: "tog",
                r#type: "button",
                title: "{up_label}",
                "aria-label": "{up_label}",
                disabled: !up,
                onclick: move |_| {
                    up_view
                        .update(|ui| {
                            tab::open_parent(ui);
                            focus_region(ui, Region::Detail)
                        })
                },
                {icons::arrow_up(14)}
            }
            {path(view, files)}
            div { class: "fl-tools",
                button {
                    class: "tog",
                    r#type: "button",
                    title: "{again_title}",
                    "aria-label": "{again_label}",
                    "aria-disabled": if away { "true" },
                    disabled: !files.open,
                    onclick: move |_| {
                        if !away {
                            again_view.update(|_| vec![Effect::ReadFolder]);
                        }
                    },
                    {icons::restart(14)}
                }
                {tools}
            }
        }
    }
}

/// The container selector, in the shape of the one of the logs.
fn containers(view: &View, files: &FilesUi, detail: Option<&DetailView>) -> Element {
    let list: Vec<(String, String)> = match detail.map(|view| &view.summary) {
        Some(DetailSummary::Pod(pod)) => pod
            .containers
            .iter()
            .map(|container| {
                let label = super::logs_tab::container_label(view, &container.name, container.role);
                (container.name.clone(), label)
            })
            .collect(),
        _ => Vec::new(),
    };
    let first = || detail.and_then(tab::first_container);
    let Some(current) = files.container.clone().or_else(first) else {
        return rsx! {};
    };
    let shown = list
        .iter()
        .find(|(name, _)| *name == current)
        .map_or_else(|| shown_name(&current), |(_, label)| label.clone());
    let width = super::logs_tab::select_width(&shown, 220.0);
    let title = view.catalog().text(text::LOGS_CONTAINER);
    let focus_view = view.clone();
    let blur_view = view.clone();
    let change_view = view.clone();
    rsx! {
        label { class: "lsel", title: "{title}",
            select {
                value: "{current}",
                "aria-label": "{title}",
                width: "{width}px",
                onfocus: move |_| note_focus(&focus_view, Field::Container, true),
                onblur: move |_| note_focus(&blur_view, Field::Container, false),
                onchange: move |event| {
                    let name = event.value();
                    change_view
                        .update(move |ui| {
                            tab::show_container(ui, name);
                            Vec::new()
                        })
                },
                for (name , label) in list {
                    option { key: "{name}", value: "{name}", selected: name == current, "{label}" }
                }
            }
            {icons::chevron(13)}
        }
    }
}

fn note_focus(view: &View, field: Field, focused: bool) {
    view.update(move |ui| {
        tab::focused(ui, field, focused);
        Vec::new()
    });
}

/// The path: its folders, each a way back; or the field it is typed in.
fn path(view: &View, files: &FilesUi) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::TYPE_PATH);
    if let Some(typed) = files.typed.clone() {
        let mut handle = view.handles.files_path;
        let input_view = view.clone();
        let focus_view = view.clone();
        let blur_view = view.clone();
        let wrong = files.bad_path;
        return rsx! {
            div { class: if wrong { "fl-path typing wrong" } else { "fl-path typing" },
                input {
                    r#type: "text",
                    class: "mono",
                    value: "{typed}",
                    "aria-label": "{label}",
                    "aria-invalid": if wrong { "true" } else { "false" },
                    spellcheck: "false",
                    autocomplete: "off",
                    autocapitalize: "off",
                    onmounted: move |event| {
                        let element = event.data();
                        handle.set(Some(element.clone()));
                        spawn(async move {
                            let _ = element.set_focus(true).await;
                        });
                    },
                    oninput: move |event| {
                        let text = event.value();
                        input_view
                            .update(move |ui| {
                                tab::path_typed(ui, text);
                                Vec::new()
                            })
                    },
                    onfocus: move |_| note_focus(&focus_view, Field::Path, true),
                    onblur: move |_| note_focus(&blur_view, Field::Path, false),
                }
            }
        };
    }
    let mut crumbs = tab::crumbs(&files.path);
    let hidden = crumbs.len().saturating_sub(CRUMBS);
    if hidden > 0 {
        crumbs.drain(1..=hidden);
    }
    let last = crumbs.len().checked_sub(1);
    let title = shown_name(&files.path);
    let type_view = view.clone();
    let root_view = view.clone();
    let steps: Vec<Element> = crumbs
        .into_iter()
        .enumerate()
        .map(|(index, (name, target))| {
            let name = shown_name(&name);
            let here = Some(index) == last;
            let go_view = view.clone();
            rsx! {
                if index > 0 {
                    i { "aria-hidden": "true", "/" }
                }
                if hidden > 0 && index == 1 {
                    span { class: "more", title: "{title}", "…" }
                    i { "aria-hidden": "true", "/" }
                }
                button {
                    class: if here { "crumb here" } else { "crumb" },
                    r#type: "button",
                    title: "{name}",
                    "aria-current": if here { "location" } else { "false" },
                    onclick: move |_| {
                        let target = target.clone();
                        go_view
                            .update(move |ui| {
                                tab::open_path(ui, target);
                                Vec::new()
                            })
                    },
                    "{name}"
                }
            }
        })
        .collect();
    rsx! {
        div { class: "fl-path",
            button {
                class: if last.is_none() { "crumb root here" } else { "crumb root" },
                r#type: "button",
                title: "/",
                onclick: move |_| {
                    root_view
                        .update(|ui| {
                            tab::open_path(ui, String::from("/"));
                            Vec::new()
                        })
                },
                "/"
            }
            {steps.into_iter()}
            button {
                class: "type",
                r#type: "button",
                title: "{label}",
                "aria-label": "{label}",
                onclick: move |_| type_view.update(tab::type_path),
                span { class: "kbd", "/" }
            }
        }
    }
}

/// "Download the folder" and "Send a file…"; disabled, or dimmed while the Pod is out of reach,
/// each says why.
fn tools(view: &View, state: &DetailUi, folder: &Folder) -> Element {
    let catalog = view.catalog();
    let busy = copy_runs(view).then(|| catalog.text(keys::BUSY));
    let get_label = catalog.text(keys::GET_FOLDER);
    let get_why = tab::folder_copy(&state.files.path, folder)
        .err()
        .map(|why| no_copy_text(view, why))
        .or_else(|| no_downloads(view))
        .or_else(|| busy.clone());
    let send_label = catalog.text(keys::SEND);
    let send_why = (!folder.writable)
        .then(|| catalog.text(keys::READ_ONLY))
        .or(busy);
    let get_view = view.clone();
    let send_view = view.clone();
    let pod = state.key.clone();
    let container = state.files.container.clone().unwrap_or_default();
    let reach = Reach::of(view);
    let dimmed = reach.is_out();
    let get_title = reach.says(get_why.as_deref(), &get_label);
    let send_title = reach.says(send_why.as_deref(), &send_label);
    rsx! {
        button {
            class: "tog",
            r#type: "button",
            title: "{get_title}",
            "aria-disabled": if dimmed { "true" },
            disabled: get_why.is_some(),
            onclick: move |_| {
                if !dimmed {
                    get_view
                        .update(|ui| {
                            tab::get_folder(ui);
                            focus_region(ui, Region::Detail)
                        });
                }
            },
            {icons::download(14)}
            span { class: "t", "{get_label}" }
        }
        button {
            class: "tog",
            r#type: "button",
            title: "{send_title}",
            "aria-disabled": if dimmed { "true" },
            disabled: send_why.is_some(),
            onclick: move |_| {
                if !dimmed {
                    choose_file(&send_view, pod.clone(), container.clone());
                }
            },
            {icons::upload(14)}
            span { class: "t", "{send_label}" }
        }
    }
}

/// Why nothing goes to the Pod of the detail nor comes from it. A button is dimmed for it, and
/// never `disabled`: it can go off under the focus.
struct Reach {
    /// The Pod left the cluster.
    gone: Option<String>,
    /// The cluster does not answer.
    offline: Option<String>,
}

impl Reach {
    fn of(view: &View) -> Reach {
        let gone = view.ui.detail.as_ref().and_then(|detail| {
            let (code, params) = gone_block(&view.frame, &view.data.protected, &detail.key)?;
            Some(reason_text(view, code, &params))
        });
        Reach {
            gone,
            offline: super::offline_reason(view),
        }
    }

    fn is_out(&self) -> bool {
        self.gone.is_some() || self.offline.is_some()
    }

    /// The tooltip of the button `label`, that `why` can turn off too: what no wait changes is
    /// said first.
    fn says(&self, why: Option<&str>, label: &str) -> String {
        let gone = self.gone.as_deref();
        let said = gone.or(why).or(self.offline.as_deref());
        said.unwrap_or(label).to_string()
    }
}

/// Why nothing can be copied to this computer: it has no Downloads folder.
fn no_downloads(view: &View) -> Option<String> {
    view.app.downloads.is_none().then(|| {
        view.catalog()
            .text(kd_catalog::detail::keys::LOGS_DOWNLOAD_UNAVAILABLE)
    })
}

/// "Send a file…": the panel of the system, then the popup of the host. Nothing is read nor
/// sent before the popup is confirmed.
fn choose_file(view: &View, pod: ObjectKey, container: String) {
    let title = view.catalog().text(keys::SEND);
    let view = view.clone();
    spawn(async move {
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_title(title)
            .pick_file()
            .await
        else {
            return;
        };
        match view.app.source.files().prepare(file.path()) {
            Ok(file) => view.update(move |ui| {
                set_problem(ui, None);
                vec![Effect::Send {
                    table: ui.active_table(),
                    command: Command::RequestProtectedAction {
                        action: ProtectedAction::SendFile {
                            pod,
                            container,
                            file,
                        },
                    },
                }]
            }),
            Err(problem) => view.update(move |ui| {
                set_problem(ui, Some(problem));
                Vec::new()
            }),
        }
    });
}

fn set_problem(ui: &mut crate::state::UiState, problem: Option<SendProblem>) {
    if let Some(detail) = ui.detail.as_mut() {
        detail.files.problem = problem;
    }
}

// ------------------------------------------------------------------ the folder

/// The tab reached with the arrows: what reading a folder does, and the button that asks.
fn prompt(view: &View) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::ASK);
    let how = catalog.text(keys::ASK_HOW);
    let ask_view = view.clone();
    rsx! {
        div { class: "fl-state",
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| {
                    ask_view
                        .update(|ui| {
                            tab::ask(ui);
                            focus_region(ui, Region::Detail)
                        })
                },
                "{label}"
                span { class: "kbd", "f" }
            }
            p { "{how}" }
        }
    }
}

fn reading(view: &View, files: &FilesUi) -> Element {
    let line = view
        .catalog()
        .text_with(keys::READING, &[("path", &shown_name(&files.path))]);
    rsx! {
        div { class: "fl-state waits", role: "status", "{line}" }
    }
}

/// Why the folder is not there, in one sentence.
fn failed(view: &View, files: &FilesUi, end: &FilesEnd) -> Element {
    let container = files.container.clone().unwrap_or_default();
    let line = end_text(view, end, &container);
    let said = said_by_cluster(end);
    let label = view.catalog().text(text::ACTION_RETRY);
    let again_view = view.clone();
    rsx! {
        div { class: "fl-state", role: "status",
            p { class: "why", "{line}" }
            if let Some(said) = said {
                p { class: "said mono selectable", "{said}" }
            }
            button {
                class: "btn",
                r#type: "button",
                onclick: move |_| {
                    again_view
                        .update(|ui| {
                            tab::read_again(ui);
                            focus_region(ui, Region::Detail)
                        })
                },
                "{label}"
            }
        }
    }
}

/// The rows of the folder: only those in view are drawn.
fn rows(view: &View, files: &FilesUi, folder: &Folder) -> Element {
    let catalog = view.catalog();
    if folder.entries.is_empty() {
        let line = catalog.text(keys::EMPTY);
        return rsx! {
            div { class: "fl-state", role: "status", "{line}" }
        };
    }
    let container = shown_name(files.container.as_deref().unwrap_or_default());
    let label = catalog.text_with(keys::LIST, &[("container", &container)]);
    let names = [
        keys::COLUMN_NAME,
        keys::COLUMN_SIZE,
        keys::COLUMN_MODIFIED,
        keys::COLUMN_OWNER,
        keys::COLUMN_RIGHTS,
    ]
    .map(|key| catalog.text(key));
    let window = line_window(
        folder.entries.len(),
        files.scroll_top,
        files.viewport_height,
        ROW,
    );
    let blocked = no_downloads(view).or_else(|| copy_runs(view).then(|| catalog.text(keys::BUSY)));
    let reach = Reach::of(view);
    let stops = (blocked.as_deref(), &reach);
    let list: Vec<Element> = folder
        .entries
        .iter()
        .enumerate()
        .skip(window.start)
        .take(window.len)
        .map(|(index, entry)| row(view, files, folder, index, entry, stops))
        .collect();
    let (above, below) = (window.top_spacer(), window.bottom_spacer());
    let count = folder.entries.len() + 1;
    let top = files.scroll_top;
    let mut handle = view.handles.files_scroll;
    let scroll_view = view.clone();
    let resize_view = view.clone();
    rsx! {
        div {
            class: "fl-table",
            role: "grid",
            "aria-label": "{label}",
            "aria-rowcount": "{count}",
            div { class: "fl-grid fl-head", role: "row",
                span { role: "columnheader", "{names[0]}" }
                span { class: "num", role: "columnheader", "{names[1]}" }
                span { role: "columnheader", "{names[2]}" }
                span { class: "who", role: "columnheader", "{names[3]}" }
                span { class: "who", role: "columnheader", "{names[4]}" }
                span {}
            }
            div {
                // Another folder starts at its top, whatever the scroll of the one before.
                key: "{files.path}",
                class: "fl-rows",
                onmounted: move |event| {
                    let element = event.data();
                    handle.set(Some(element.clone()));
                    spawn(async move {
                        let _ = element
                            .scroll(PixelsVector2D::new(0.0, top), ScrollBehavior::Instant)
                            .await;
                    });
                },
                onscroll: move |event| {
                    let top = event.scroll_top();
                    scroll_view
                        .update(move |ui| {
                            tab::scrolled(ui, top);
                            Vec::new()
                        })
                },
                onresize: move |event| {
                    // The resize listener of the window root must not get it.
                    event.stop_propagation();
                    if let Ok(size) = event.get_content_box_size() && size.height > 0.0 {
                        resize_view
                            .update(move |ui| {
                                tab::measured(ui, size.height);
                                Vec::new()
                            })
                    }
                },
                div { height: "{above}px" }
                {list.into_iter()}
                div { height: "{below}px" }
            }
        }
    }
}

/// One entry of the folder. Its button is `disabled` for the reason `blocked`, and dimmed while
/// the Pod is out of `reach`.
fn row(
    view: &View,
    files: &FilesUi,
    folder: &Folder,
    index: usize,
    entry: &FileEntry,
    (blocked, reach): (Option<&str>, &Reach),
) -> Element {
    let catalog = view.catalog();
    let name = shown_name(&entry.name);
    let (start, end) = tab::cut_before_end(&name);
    let selected = index == files.cursor;
    let opens = entry.opens();
    let size = entry
        .file_size()
        .map(|size| catalog.file_size(size))
        .unwrap_or_default();
    let modified = catalog.date_time(entry.modified, view.frame.now);
    let owner = format!("{}:{}", shown_name(&entry.owner), shown_name(&entry.group));
    let rights = entry.rights();
    let (icon, target, lost) = match &entry.kind {
        FileKind::Folder => (icons::folder(15), None, false),
        FileKind::File => (icons::file(15), None, false),
        FileKind::Special => (icons::gear(15), None, false),
        FileKind::Link { target, to } => (
            match to {
                LinkTo::Folder => icons::folder(15),
                LinkTo::Special => icons::gear(15),
                LinkTo::File { .. } | LinkTo::Nothing => icons::file(15),
            },
            Some(shown_name(target)),
            *to == LinkTo::Nothing,
        ),
    };
    let copy = tab::copy_kind(&files.path, folder, entry);
    let why = copy
        .err()
        .map(|why| no_copy_text(view, why))
        .or_else(|| blocked.map(str::to_string));
    let get = catalog.text_with(keys::GET, &[("name", &name)]);
    let get_title = reach.says(why.as_deref(), &get);
    let dimmed = reach.is_out();
    // What the row itself cannot do is said over its name too: a link to nothing, a name the
    // cluster cannot be asked for.
    let title = match copy {
        Err(why @ (NoCopy::Name | NoCopy::Special | NoCopy::Nowhere)) => {
            format!("{name}\n{}", no_copy_text(view, why))
        }
        _ => name.clone(),
    };
    let mut class = String::from("row fl-grid");
    if selected {
        class.push_str(" sel");
    }
    if opens {
        class.push_str(" dir");
    }
    let position = index + 2;
    let open_view = view.clone();
    let get_view = view.clone();
    rsx! {
        div {
            key: "{index}",
            class: "{class}",
            role: "row",
            "aria-rowindex": "{position}",
            "aria-selected": if selected { "true" } else { "false" },
            onclick: move |_| {
                open_view
                    .update(move |ui| {
                        tab::open_row(ui, index);
                        Vec::new()
                    })
            },
            div { class: "fl-name", role: "gridcell", title: "{title}",
                {icon}
                span { class: "n",
                    span { class: "start", "{start}" }
                    if !end.is_empty() {
                        span { class: "end", "{end}" }
                    }
                }
                if let Some(target) = target {
                    span { class: if lost { "to lost" } else { "to" }, "→ {target}" }
                }
            }
            span { class: "num", role: "gridcell", "{size}" }
            span { role: "gridcell", "{modified}" }
            span { class: "who", role: "gridcell", title: "{owner}", "{owner}" }
            span { class: "who mono", role: "gridcell", "{rights}" }
            span { class: "fl-get", role: "gridcell",
                button {
                    class: "icon-btn",
                    r#type: "button",
                    title: "{get_title}",
                    "aria-label": "{get}",
                    "aria-disabled": if dimmed { "true" },
                    disabled: why.is_some(),
                    onclick: move |event| {
                        event.stop_propagation();
                        if !dimmed {
                            get_view
                                .update(move |ui| {
                                    tab::get_row(ui, index);
                                    focus_region(ui, Region::Detail)
                                });
                        }
                    },
                    {icons::download(14)}
                }
            }
        }
    }
}

fn no_copy_text(view: &View, why: NoCopy) -> String {
    let catalog = view.catalog();
    match why {
        NoCopy::Name => catalog.text(keys::INEXACT),
        NoCopy::Special => catalog.text(keys::SPECIAL),
        NoCopy::Nowhere => catalog.text(keys::LINK_NOWHERE),
        NoCopy::TooLarge => catalog.text_with(
            keys::OVER_LIMIT,
            &[("size", &catalog.file_size(MAX_COPY_BYTES))],
        ),
        NoCopy::Kernel => catalog.text(keys::KERNEL),
        NoCopy::NoTar => catalog.text(keys::NO_TAR),
    }
}

// ------------------------------------------------------------------ the copy

fn copy_runs(view: &View) -> bool {
    view.app.source.files().copies()
}

/// The copy that runs, or how the last one ended, over the screens that are not the Files
/// tab: a copy goes on when its tab is left. One toast at a time: the others go away by
/// themselves, and come first.
pub fn copy_toast(view: &View) -> Element {
    let on_tab = |detail: &DetailUi| detail.tab == DetailTab::Files;
    if view.ui.detail.as_ref().is_some_and(on_tab) && !view.ui.picker.open
        || super::protected::shows_toast(view)
        || super::logs_tab::shows_toast(view)
    {
        return rsx! {};
    }
    let Some(copy) = view.app.source.files().copy() else {
        return rsx! {};
    };
    rsx! {
        div { class: "toast copying on-slab", {copy_strip(view, &copy, None)} }
    }
}

/// The copy that runs, or how the last one ended; else why the file chosen was not sent.
/// `pod`: the one on screen.
fn strip(view: &View, files: &FilesUi, pod: &ObjectKey) -> Element {
    if let Some(copy) = view.app.source.files().copy() {
        return copy_strip(view, &copy, Some(pod));
    }
    let Some(problem) = files.problem else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let line = match problem {
        SendProblem::NotAFile => catalog.text(keys::PROBLEM_NOT_A_FILE),
        SendProblem::TooLarge => no_copy_text(view, NoCopy::TooLarge),
        SendProblem::Name => catalog.text(keys::PROBLEM_NAME),
        SendProblem::FolderThere => catalog.text(keys::PROBLEM_FOLDER_THERE),
        SendProblem::Moved => catalog.text(keys::PROBLEM_MOVED),
    };
    let close = catalog.text(text::ACTION_CLOSE);
    let close_view = view.clone();
    rsx! {
        div { class: "fl-copy bad", role: "status",
            {icons::alert_circle(15)}
            p { class: "what", "{line}" }
            button {
                class: "icon-btn",
                r#type: "button",
                title: "{close}",
                "aria-label": "{close}",
                onclick: move |_| {
                    close_view
                        .update(|ui| {
                            set_problem(ui, None);
                            focus_region(ui, Region::Detail)
                        })
                },
                {icons::close(12)}
            }
        }
    }
}

/// `here`: the Pod on screen; the name of another one is said.
fn copy_strip(view: &View, copy: &FileCopy, here: Option<&ObjectKey>) -> Element {
    let catalog = view.catalog();
    let name = shown_name(last_name(&copy.path).unwrap_or("/"));
    let container = shown_name(&copy.container);
    let named = [("name", name.as_str()), ("container", container.as_str())];
    let place = view.app.source.files();
    let stop_view = view.clone();
    let pod = (here != Some(&copy.pod)).then(|| shown_name(&copy.pod.name));
    match &copy.state {
        CopyState::Running => {
            let what = catalog.text_with(
                match copy.kind {
                    CopyKind::File | CopyKind::Folder => keys::COPY_GETS,
                    CopyKind::Send => keys::COPY_SENDS,
                },
                &named,
            );
            let moved = catalog.file_size(copy.moved);
            let how_far = match copy.total {
                Some(total) => catalog.text_with(
                    if copy.kind == CopyKind::Folder {
                        keys::COPY_ABOUT
                    } else {
                        keys::COPY_OF
                    },
                    &[("moved", &moved), ("total", &catalog.file_size(total))],
                ),
                None => moved,
            };
            let share = copy.total.filter(|total| *total > 0).map(|total| {
                (copy.moved as f64 / total as f64 * 100.0)
                    .min(100.0)
                    .round()
            });
            let stop = catalog.text(keys::COPY_STOP);
            let icon = if copy.kind == CopyKind::Send {
                icons::upload(15)
            } else {
                icons::download(15)
            };
            rsx! {
                div { class: "fl-copy",
                    {icon}
                    p { class: "what", title: "{what}",
                        "{what}"
                        if let Some(pod) = &pod {
                            span { class: "of", " · {pod}" }
                        }
                    }
                    if let Some(share) = share {
                        div {
                            class: "fl-track",
                            role: "progressbar",
                            "aria-label": "{what}",
                            "aria-valuemin": "0",
                            "aria-valuemax": "100",
                            "aria-valuenow": "{share}",
                            "aria-valuetext": "{how_far}",
                            i { width: "{share}%" }
                        }
                    }
                    span { class: "far", "{how_far}" }
                    button {
                        class: "btn small",
                        r#type: "button",
                        onclick: move |_| {
                            place.stop();
                            stop_view.update(|ui| focus_back(ui));
                        },
                        "{stop}"
                    }
                }
            }
        }
        CopyState::Done(done) => {
            let what = done_text(view, copy, done, &named);
            let left = (!done.left_out.is_nothing()).then(|| left_text(view, done.left_out));
            ended(view, "", what, pod, left, done.place.clone())
        }
        CopyState::Stopped => {
            let what = catalog.text_with(keys::COPY_STOPPED, &named);
            ended(view, "", what, pod, None, None)
        }
        CopyState::Failed(end) => {
            let why = end_text(view, end, &copy.container);
            let why = match said_by_cluster(end) {
                Some(said) => format!("{why} {said}"),
                None => why,
            };
            let what = catalog.text_with(keys::COPY_FAILED, &named);
            ended(view, " bad", what, pod, Some(why), None)
        }
    }
}

/// A copy that ended: what it made, of which Pod when it is not the one on screen, what it
/// left out or why it failed, and its cross.
fn ended(
    view: &View,
    tone: &str,
    what: String,
    pod: Option<String>,
    more: Option<String>,
    place: Option<std::path::PathBuf>,
) -> Element {
    let catalog = view.catalog();
    let close = catalog.text(text::ACTION_CLOSE);
    let reveal = cfg!(target_os = "macos")
        .then_some(place)
        .flatten()
        .map(|place| {
            (
                catalog.text(kd_catalog::detail::keys::LOGS_SHOW_IN_FINDER),
                place,
            )
        });
    let icon = if tone.is_empty() {
        icons::check(15)
    } else {
        icons::alert_circle(15)
    };
    // The name of the Pod is a part of the sentence: the stop comes after it.
    let (said, stop) = match what.strip_suffix('.') {
        Some(said) if pod.is_some() => (said, "."),
        _ => (what.as_str(), ""),
    };
    let files = view.app.source.files();
    let close_view = view.clone();
    rsx! {
        div { class: "fl-copy{tone}", role: "status",
            {icon}
            p { class: "what", title: "{what}",
                "{said}"
                if let Some(pod) = pod {
                    span { class: "of", " · {pod}{stop}" }
                }
                if let Some(more) = more {
                    span { class: "more", " {more}" }
                }
            }
            if let Some((label, place)) = reveal {
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| crate::logs::reveal_in_finder(&place),
                    "{label}"
                }
            }
            button {
                class: "icon-btn",
                r#type: "button",
                title: "{close}",
                "aria-label": "{close}",
                onclick: move |_| {
                    files.close();
                    close_view.update(|ui| focus_back(ui));
                },
                {icons::close(12)}
            }
        }
    }
}

fn done_text(view: &View, copy: &FileCopy, done: &CopyDone, named: &[(&str, &str)]) -> String {
    let catalog = view.catalog();
    let place = done
        .place
        .as_ref()
        .map(|place| shown_name(&home_relative(view, place)))
        .unwrap_or_default();
    let mut named = named.to_vec();
    named.push(("place", &place));
    match copy.kind {
        CopyKind::Send => catalog.text_with(keys::COPY_SENT, &named),
        CopyKind::File => catalog.text_with(keys::COPY_GOT, &named),
        CopyKind::Folder => catalog.text_count(keys::COPY_GOT_FOLDER, done.files, &named),
    }
}

/// `path` as one writes it: `~` for the home folder.
fn home_relative(view: &View, path: &std::path::Path) -> String {
    let home = view.frame.kubeconfig.home.as_deref();
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// "Left out: 3 links that lead out of the folder, 1 device, socket or pipe."
fn left_text(view: &View, left: LeftOut) -> String {
    let catalog = view.catalog();
    let mut list: Vec<String> = [
        (keys::LEFT_LINKS, left.links),
        (keys::LEFT_SPECIAL, left.special),
        (keys::LEFT_NAMES, left.names),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(key, count)| catalog.text_count(key, count, &[]))
    .collect();
    if left.unread {
        list.push(catalog.text(keys::LEFT_UNREAD));
    }
    catalog.text_with(keys::LEFT_OUT, &[("list", &list.join(", "))])
}

// ------------------------------------------------------------------ the last line

/// How much the folder holds, and how much a copy takes, said before the first one, or why there
/// is no copy to this computer.
fn foot(view: &View, files: &FilesUi) -> Element {
    let Some(folder) = files.folder() else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let count = folder.entries.len() as u64;
    let held = if folder.more {
        catalog.text_with(keys::MORE, &[("count", &catalog.count(count))])
    } else {
        catalog.text_count(keys::COUNT, count, &[])
    };
    let blocked = Reach::of(view).gone.or_else(|| no_downloads(view));
    let limit = blocked.unwrap_or_else(|| {
        catalog.text_with(
            keys::LIMIT,
            &[
                ("size", &catalog.file_size(MAX_COPY_BYTES)),
                ("count", &catalog.count(MAX_COPY_ENTRIES)),
            ],
        )
    });
    let wrong = files.bad_path.then(|| catalog.text(keys::BAD_PATH));
    rsx! {
        div { class: "fl-foot",
            if let Some(wrong) = wrong {
                span { class: "wrong", role: "status", "{wrong}" }
            } else {
                span { "{held}" }
            }
            span { class: "limit", "{limit}" }
        }
    }
}

// ------------------------------------------------------------------ the popup

/// The lines a file to send adds to the recap of the popup: the container, the path it takes,
/// the file of this computer and its size.
pub fn recap_rows(view: &View, action: &ProtectedAction) -> Element {
    let Some((container, facts)) = to_send(view, action) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let rows = [
        (text::LOGS_CONTAINER, shown_name(&container)),
        (keys::PATH, shown_name(&facts.path)),
        (
            keys::SEND_SOURCE,
            shown_name(&home_relative(view, &facts.source)),
        ),
        (keys::COLUMN_SIZE, catalog.file_size(facts.size)),
    ]
    .map(|(key, value)| (catalog.text(key), value));
    rsx! {
        for (label , value) in rows {
            div { key: "{label}", class: "recap-row",
                dt { "{label}" }
                dd { code { "{value}" } }
            }
        }
    }
}

/// What the file does there: it is new or replaces another, and it does not outlive the Pod.
pub fn popup_note(view: &View, action: &ProtectedAction) -> Element {
    let Some((_, facts)) = to_send(view, action) else {
        return rsx! {};
    };
    let catalog = view.catalog();
    let there = catalog.text(if facts.replaces {
        keys::SEND_REPLACES
    } else {
        keys::SEND_NEW
    });
    let lost = catalog.text(keys::SEND_LOST);
    rsx! {
        p { class: if facts.replaces { "note fl-replaces" } else { "note" }, "{there}" }
        p { class: "note", "{lost}" }
    }
}

fn to_send(view: &View, action: &ProtectedAction) -> Option<(String, SendFacts)> {
    let ProtectedAction::SendFile {
        container, file, ..
    } = action
    else {
        return None;
    };
    let facts = view.app.source.files().prepared(*file)?;
    Some((container.clone(), facts))
}

// ------------------------------------------------------------------ why

/// Why a folder could not be read, or a copy failed, in one sentence.
fn end_text(view: &View, end: &FilesEnd, container: &str) -> String {
    let catalog = view.catalog();
    let container = shown_name(container);
    let named = [("container", container.as_str())];
    match end {
        FilesEnd::Offline => catalog.text(keys::END_OFFLINE),
        FilesEnd::Cluster(end) => match end {
            ShellEnd::NoProgram => catalog.text(keys::END_NO_SHELL),
            ShellEnd::Forbidden { .. } => catalog.text(keys::END_FORBIDDEN),
            ShellEnd::NotRunning => catalog.text_with(keys::END_NOT_RUNNING, &named),
            ShellEnd::ConnectionLost => catalog.text(keys::END_LOST),
            ShellEnd::Killed => catalog.text_with(keys::END_KILLED, &named),
            ShellEnd::Unreachable => catalog.text(keys::END_UNREACHABLE),
            ShellEnd::Refused { .. } | ShellEnd::Debug(_) => catalog.text(keys::END_REFUSED),
            ShellEnd::Failed { status, .. } => match status {
                Some(status) => {
                    let status = status.to_string();
                    catalog.text_with(keys::END_FAILED_STATUS, &[("status", &status)])
                }
                None => catalog.text(keys::END_FAILED),
            },
            ShellEnd::Exited { .. } => catalog.text(keys::END_PROGRAM),
        },
        FilesEnd::NoTool { name } => catalog.text_with(keys::END_NO_TOOL, &[("program", name)]),
        FilesEnd::NotFound => catalog.text(keys::END_NOT_FOUND),
        FilesEnd::NotAFolder => catalog.text(keys::END_NOT_A_FOLDER),
        FilesEnd::NotAFile => catalog.text(keys::END_NOT_A_FILE),
        FilesEnd::Denied => catalog.text(keys::END_DENIED),
        FilesEnd::Taken => catalog.text(keys::END_TAKEN),
        FilesEnd::TooLarge => catalog.text_with(
            keys::END_TOO_LARGE,
            &[("size", &catalog.file_size(MAX_COPY_BYTES))],
        ),
        FilesEnd::TooMany => catalog.text_with(
            keys::END_TOO_MANY,
            &[("count", &catalog.count(MAX_COPY_ENTRIES))],
        ),
        FilesEnd::Incomplete => catalog.text(keys::END_INCOMPLETE),
        FilesEnd::Hostile => catalog.text(keys::END_HOSTILE),
        FilesEnd::Unreadable => catalog.text(keys::END_UNREADABLE),
        FilesEnd::Disk { reason } => {
            catalog.text_with(keys::END_DISK, &[("reason", &display_safe(reason))])
        }
        FilesEnd::Program { .. } => catalog.text(keys::END_PROGRAM),
    }
}

/// What the cluster, or a program of the container, said of it.
fn said_by_cluster(end: &FilesEnd) -> Option<String> {
    let said = match end {
        FilesEnd::Cluster(
            ShellEnd::Forbidden { message }
            | ShellEnd::Refused { message }
            | ShellEnd::Failed { message, .. },
        )
        | FilesEnd::Program { message } => message,
        _ => return None,
    };
    (!said.is_empty()).then(|| display_safe(said).into_owned())
}
