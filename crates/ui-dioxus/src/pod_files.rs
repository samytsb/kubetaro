//! The "Files" tab of a Pod: which folder is on screen, the row of the keyboard, the path
//! being typed, and what the tab asks the host for (`F1` to `F9` of `docs/behaviour.md`).
//!
//! The state says which folder is wanted, and [`sync`] asks the host for it when it is not
//! the one it holds: a key, a click and a host that starts again go the same way. Nothing is
//! read before the user asked for it in this tab: the arrows that pass over it run nothing
//! in the container.
//!
//! Names and paths of a container never go in a command, an event or a log ([`kd_shell::pod_files`]);
//! the `Debug` of this state leaves them out.

use std::fmt;
use std::path::Path;

use dioxus::prelude::*;

use kd_api::Kind;
use kd_api::detail::{
    ContainerRole, ContainerStateView, ContainerView, DEFAULT_CONTAINER, DetailSummary, DetailTab,
    DetailView,
};
use kd_api::pod_files::{
    CopyKind, FileEntry, FileKind, FilesEnd, Folder, FolderState, FolderView, LinkTo,
    MAX_COPY_BYTES, SendProblem, child_path, clean_path, is_kernel_folder, last_name, parent_path,
};
use kd_api::pod_shell::ShellEnd;
use kd_catalog::Catalog;
use kd_catalog::pod_files::keys;
use kd_shell::pod_files::PodFiles;

use crate::keys::{Effect, FocusTarget, KeyInput, KeyName, KeyOutcome};
use crate::source::Source;
use crate::state::{DetailUi, Region, UiState};

/// The height of a row, in pixels (`--row-h`).
pub const ROW: f64 = 34.0;

/// The height of the rows before the webview measured it.
const DEFAULT_VIEWPORT: f64 = 560.0;

/// What a row, or the folder on screen, is asked to do.
#[derive(Clone, PartialEq, Eq)]
pub enum Get {
    /// Copy the entry of this name to this computer.
    Entry(String),
    /// Copy the folder on screen.
    Folder,
}

/// What the UI owns about the Files tab of one Pod.
#[derive(Clone, PartialEq)]
pub struct FilesUi {
    /// The container shown; `None` until the detail says which one the Pod starts with.
    pub container: Option<String>,
    /// The folder shown, or asked for.
    pub path: String,
    /// The user asked for the files in this tab: the folder is read. Off again once the tab
    /// is left.
    pub open: bool,
    /// The folder is to be read again.
    pub again: bool,
    /// The folder the host holds, as the last [`sync`] saw it.
    pub shown: Option<FolderView>,
    /// The row of the keyboard.
    pub cursor: usize,
    /// The name the row of the keyboard goes to once the folder is there: the folder one
    /// comes back from, or the row one was on.
    pub land_on: Option<String>,
    /// The path being typed (`/`).
    pub typed: Option<String>,
    /// The path field has the keyboard focus. It stays when the window loses the keyboard:
    /// a path is often copied from elsewhere.
    pub path_focused: bool,
    /// What was typed cannot be a path.
    pub bad_path: bool,
    /// The container selector has the keyboard focus.
    pub container_focused: bool,
    /// A copy to this computer to ask for.
    pub get: Option<Get>,
    /// Why the file chosen was not sent.
    pub problem: Option<SendProblem>,
    /// Scroll offset of the rows, in pixels.
    pub scroll_top: f64,
    /// Height of the rows area, in pixels.
    pub viewport_height: f64,
}

impl Default for FilesUi {
    fn default() -> Self {
        FilesUi {
            container: None,
            path: String::from("/"),
            open: false,
            again: false,
            shown: None,
            cursor: 0,
            land_on: None,
            typed: None,
            path_focused: false,
            bad_path: false,
            container_focused: false,
            get: None,
            problem: None,
            scroll_top: 0.0,
            viewport_height: DEFAULT_VIEWPORT,
        }
    }
}

impl fmt::Debug for FilesUi {
    /// Neither a path nor a name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FilesUi")
            .field("open", &self.open)
            .field("shown", &self.shown)
            .field("cursor", &self.cursor)
            .field("typing", &self.typed.is_some())
            .finish_non_exhaustive()
    }
}

impl FilesUi {
    /// What the folder on screen holds, once it was read.
    pub fn folder(&self) -> Option<&Folder> {
        match &self.shown.as_ref()?.state {
            FolderState::Read(folder) => Some(folder),
            FolderState::Reading | FolderState::Failed(_) => None,
        }
    }

    /// The entry of the row of the keyboard.
    fn current(&self) -> Option<&FileEntry> {
        self.folder()?.entries.get(self.cursor)
    }

    /// Closes the path field.
    fn stop_typing(&mut self) {
        self.typed = None;
        self.path_focused = false;
        self.bad_path = false;
    }

    /// Whether a field of the tab has the keyboard: the letters go to it.
    pub fn typing(&self) -> bool {
        self.path_focused || self.container_focused
    }

    /// Goes to the folder `path`; the row of the keyboard goes to `land_on` there.
    fn go(&mut self, path: String, land_on: Option<String>) {
        self.path = path;
        self.land_on = land_on;
        self.cursor = 0;
        self.scroll_top = 0.0;
        self.stop_typing();
        self.problem = None;
        self.open = true;
    }

    /// The tab was left: what the container answered goes, the place stays.
    pub fn leave(&mut self) {
        self.open = false;
        self.again = false;
        self.shown = None;
        self.stop_typing();
        self.container_focused = false;
        self.get = None;
        self.problem = None;
    }

    /// Takes what the host holds now.
    fn take(&mut self, folder: Option<FolderView>) {
        if self.shown == folder {
            return;
        }
        let read_before = self.folder().is_some();
        let views = self.shown.as_ref().zip(folder.as_ref());
        let same = views.is_some_and(|(old, new)| {
            old.pod == new.pod && old.container == new.container && old.path == new.path
        });
        // Read again after a file was sent: the same row stays under the keyboard.
        if read_before && same && self.land_on.is_none() {
            self.land_on = self.current().map(|entry| entry.name.clone());
        }
        self.shown = folder;
        let Some(entries) = self.folder().map(|folder| folder.entries.len()) else {
            return;
        };
        let landed = self.land_on.take().and_then(|name| {
            self.folder()?
                .entries
                .iter()
                .position(|entry| entry.name == name)
        });
        self.cursor = landed.unwrap_or(self.cursor).min(entries.saturating_sub(1));
    }
}

/// The two fields of the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The path being typed.
    Path,
    /// The container selector.
    Container,
}

/// Why an entry cannot be copied to this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoCopy {
    /// Its name cannot be sent to the cluster.
    Name,
    /// A device, a socket or a pipe.
    Special,
    /// A link to nothing.
    Nowhere,
    /// Over [`MAX_COPY_BYTES`].
    TooLarge,
    /// A folder the kernel makes up, or `/`.
    Kernel,
    /// A folder, and the image has no `tar`.
    NoTar,
}

/// How `entry` of `folder` at `path` is copied to this computer, or why it is not.
pub fn copy_kind(path: &str, folder: &Folder, entry: &FileEntry) -> Result<CopyKind, NoCopy> {
    if !entry.exact {
        return Err(NoCopy::Name);
    }
    if entry.opens() {
        return folder_copy(&child_path(path, &entry.name), folder);
    }
    match (&entry.kind, entry.file_size()) {
        (_, Some(size)) if size > MAX_COPY_BYTES => Err(NoCopy::TooLarge),
        (_, Some(_)) => Ok(CopyKind::File),
        (
            FileKind::Link {
                to: LinkTo::Nothing,
                ..
            },
            None,
        ) => Err(NoCopy::Nowhere),
        (_, None) => Err(NoCopy::Special),
    }
}

/// How the folder at `path` is copied to this computer, or why it is not; `read` is a folder
/// read in the same container.
pub fn folder_copy(path: &str, read: &Folder) -> Result<CopyKind, NoCopy> {
    if is_kernel_folder(path) {
        Err(NoCopy::Kernel)
    } else if !read.tar {
        Err(NoCopy::NoTar)
    } else {
        Ok(CopyKind::Folder)
    }
}

/// `name` on one line, with nothing hidden: a character that would move the text, or that
/// nobody would see, is written as it would be in a program (`\n`, `\u{202e}`).
pub fn shown_name(name: &str) -> String {
    let mut shown = String::with_capacity(name.len());
    for character in name.chars() {
        let mut one = [0; 4];
        let plain = !character.is_control()
            && !kd_api::text::display_safe(character.encode_utf8(&mut one)).is_empty();
        if plain {
            shown.push(character);
        } else {
            shown.extend(character.escape_default());
        }
    }
    shown
}

/// `name` cut before its last characters: its start may be cut on screen, its end, where the
/// extension is, never.
pub fn cut_before_end(name: &str) -> (&str, &str) {
    const KEPT: usize = 8;
    match name.char_indices().rev().nth(KEPT - 1) {
        Some((at, _)) if at > 0 => name.split_at(at),
        _ => (name, ""),
    }
}

/// The names of the folders of `path`, each with its own path: what the path bar shows.
pub fn crumbs(path: &str) -> Vec<(String, String)> {
    let mut list = Vec::new();
    let mut here = path;
    while let Some(name) = last_name(here) {
        list.push((name.to_string(), here.to_string()));
        match parent_path(here) {
            Some(parent) => here = parent,
            None => break,
        }
    }
    list.reverse();
    list
}

/// The files of the open detail, while their tab is on screen.
fn files(ui: &mut UiState) -> Option<&mut FilesUi> {
    ui.detail
        .as_mut()
        .filter(|detail| detail.tab == DetailTab::Files)
        .map(|detail| &mut detail.files)
}

/// "Read the files": the tab was reached with the arrows.
pub fn ask(ui: &mut UiState) {
    if let Some(files) = files(ui) {
        files.open = true;
    }
}

/// Goes to the folder `path`.
pub fn open_path(ui: &mut UiState, path: String) {
    if let Some(files) = files(ui) {
        files.go(path, None);
    }
}

/// A click, or Enter, on the row `index`: a folder opens, any other row takes the cursor.
pub fn open_row(ui: &mut UiState, index: usize) {
    let Some(files) = files(ui) else {
        return;
    };
    files.cursor = index;
    let Some(entry) = files.current().filter(|entry| entry.opens()) else {
        return;
    };
    let path = child_path(&files.path, &entry.name);
    // Longer than any path: the cluster could not be asked for it.
    match clean_path("/", &path) {
        Some(path) => files.go(path, None),
        None => files.bad_path = true,
    }
}

/// Goes to the folder that holds the one on screen, on its row.
pub fn open_parent(ui: &mut UiState) {
    let Some(files) = files(ui) else {
        return;
    };
    if let Some(parent) = parent_path(&files.path) {
        let from = last_name(&files.path).map(str::to_string);
        files.go(parent.to_string(), from);
    }
}

/// Reads the folder on screen again.
pub fn read_again(ui: &mut UiState) {
    if let Some(files) = files(ui) {
        files.open = true;
        files.again = true;
        files.problem = None;
    }
}

/// Shows another container, from its root: its files are others.
pub fn show_container(ui: &mut UiState, name: String) {
    if let Some(files) = files(ui)
        && files.container.as_ref() != Some(&name)
    {
        files.container = Some(name);
        files.go(String::from("/"), None);
    }
}

/// `/`: the path is typed, the one on screen first.
pub fn type_path(ui: &mut UiState) -> Vec<Effect> {
    let Some(files) = files(ui) else {
        return Vec::new();
    };
    if files.typed.is_none() {
        files.typed = Some(files.path.clone());
        files.bad_path = false;
    }
    files.path_focused = true;
    vec![Effect::Focus(FocusTarget::FilesPath)]
}

/// The text of the path field changed.
pub fn path_typed(ui: &mut UiState, text: String) {
    if let Some(files) = files(ui)
        && files.typed.is_some()
    {
        files.typed = Some(text);
        files.bad_path = false;
    }
}

/// The path field, or the container selector, has the keyboard focus or lost it.
pub fn focused(ui: &mut UiState, field: Field, focused: bool) {
    if focused {
        ui.focus = Region::Detail;
    }
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu &= !focused;
        match field {
            Field::Path => detail.files.path_focused = focused,
            Field::Container => detail.files.container_focused = focused,
        }
    }
}

/// Enter in the path field.
fn go_to_typed(ui: &mut UiState) -> Vec<Effect> {
    let Some(files) = files(ui) else {
        return Vec::new();
    };
    let Some(typed) = files.typed.as_ref() else {
        return Vec::new();
    };
    match clean_path(&files.path, typed) {
        Some(path) => {
            files.go(path, None);
            vec![Effect::Focus(FocusTarget::Detail)]
        }
        None => {
            files.bad_path = true;
            Vec::new()
        }
    }
}

/// Whether the Pod of the detail left the cluster: nothing can be copied from it.
fn gone(ui: &UiState) -> bool {
    ui.detail.as_ref().is_some_and(|detail| detail.gone)
}

/// Copies the row `index` to this computer, if it can be.
pub fn get_row(ui: &mut UiState, index: usize) {
    let gone = gone(ui);
    let Some(files) = files(ui) else {
        return;
    };
    files.cursor = index;
    if gone {
        return;
    }
    let allowed = files.folder().and_then(|folder| {
        let entry = folder.entries.get(index)?;
        copy_kind(&files.path, folder, entry).ok()?;
        Some(Get::Entry(entry.name.clone()))
    });
    if allowed.is_some() {
        files.get = allowed;
    }
}

/// Copies the folder on screen to this computer, if it can be.
pub fn get_folder(ui: &mut UiState) {
    if gone(ui) {
        return;
    }
    let Some(files) = files(ui) else {
        return;
    };
    if files
        .folder()
        .is_some_and(|folder| folder_copy(&files.path, folder).is_ok())
    {
        files.get = Some(Get::Folder);
    }
}

/// The rows were scrolled to `top`.
pub fn scrolled(ui: &mut UiState, top: f64) {
    if let Some(files) = files(ui) {
        files.scroll_top = top.max(0.0);
    }
}

/// The rows area has this height.
pub fn measured(ui: &mut UiState, height: f64) {
    if let Some(files) = files(ui) {
        files.viewport_height = height;
    }
}

/// Moves the cursor to `to`, and scrolls just enough to show its row.
fn move_to(files: &mut FilesUi, to: usize) -> Vec<Effect> {
    let Some(count) = files.folder().map(|folder| folder.entries.len()) else {
        return Vec::new();
    };
    files.cursor = to.min(count.saturating_sub(1));
    let top = files.cursor as f64 * ROW;
    let shown = files.viewport_height.max(ROW);
    let scroll = if top < files.scroll_top {
        top
    } else if top + ROW > files.scroll_top + shown {
        top + ROW - shown
    } else {
        return Vec::new();
    };
    files.scroll_top = scroll;
    vec![Effect::ScrollFiles(scroll)]
}

/// Keys of the Files tab. Escape, the letters of the tabs and the arrows between them are
/// read before ([`crate::keys`]), unless the path is being typed.
pub fn key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    let Some(files) = files(ui) else {
        return KeyOutcome::ignored();
    };
    if files.typed.is_some() && input.is(&KeyName::Escape) {
        files.stop_typing();
        return KeyOutcome::handled(vec![Effect::Focus(FocusTarget::Detail)]);
    }
    if files.path_focused {
        if input.is(&KeyName::Enter) {
            return KeyOutcome::handled(go_to_typed(ui));
        }
        // Everything else types into the field.
        return KeyOutcome::ignored();
    }
    if !files.open {
        if input.is(&KeyName::Enter) || input.is_char("f") {
            ask(ui);
            return KeyOutcome::handled(Vec::new());
        }
        return KeyOutcome::ignored();
    }
    if input.is_char("/") {
        return KeyOutcome::handled(type_path(ui));
    }
    if input.is(&KeyName::Backspace) {
        open_parent(ui);
        return KeyOutcome::handled(Vec::new());
    }
    if input.is_char("r") {
        return KeyOutcome::handled(vec![Effect::ReadFolder]);
    }
    let cursor = files.cursor;
    if input.is(&KeyName::Enter) {
        open_row(ui, cursor);
        return KeyOutcome::handled(Vec::new());
    }
    let page = ((files.viewport_height / ROW) as usize)
        .saturating_sub(1)
        .max(1);
    let to = if input.is_char("j") || input.is(&KeyName::ArrowDown) {
        cursor.saturating_add(1)
    } else if input.is_char("k") || input.is(&KeyName::ArrowUp) {
        cursor.saturating_sub(1)
    } else if input.is(&KeyName::PageDown) {
        cursor.saturating_add(page)
    } else if input.is(&KeyName::PageUp) {
        cursor.saturating_sub(page)
    } else if input.is(&KeyName::Home) {
        0
    } else if input.is(&KeyName::End) {
        usize::MAX
    } else {
        return KeyOutcome::ignored();
    };
    KeyOutcome::handled(move_to(files, to))
}

/// The Files tab shows the rows of a folder: ⌘S is for the one of the keyboard.
pub fn shows_folder(ui: &mut UiState) -> bool {
    files(ui).is_some_and(|files| files.folder().is_some())
}

/// ⌘S: copies the row of the keyboard to this computer.
pub fn get_current(ui: &mut UiState) {
    if let Some(cursor) = files(ui).map(|files| files.cursor) {
        get_row(ui, cursor);
    }
}

/// The copy that runs, for a question that would stop it. `None` when none runs.
pub fn closing_note(catalog: &Catalog, source: &Source) -> Option<String> {
    source
        .files()
        .copies()
        .then(|| catalog.text(keys::CLOSES_COPY))
}

/// The containers of a Pod.
fn containers(detail: &DetailView) -> &[ContainerView] {
    match &detail.summary {
        DetailSummary::Pod(pod) => &pod.containers,
        _ => &[],
    }
}

/// The container the tab and the chooser of a shell start with: the one `kubectl exec` picks
/// (the one that an annotation of the Pod names, else its first), or, when that one does not
/// run, the first that does, a sidecar after the others. The logs start with another one, the
/// first that is not ready.
pub fn first_container(detail: &DetailView) -> Option<String> {
    let all = containers(detail);
    let runs = |container: &&ContainerView| container.state == ContainerStateView::Running;
    let of = |role: ContainerRole| all.iter().filter(move |container| container.role == role);
    let named = (detail.metadata.annotations.iter())
        .find(|(key, _)| key == DEFAULT_CONTAINER)
        .and_then(|(_, name)| all.iter().find(|container| container.name == *name));
    let picked = named
        .or_else(|| of(ContainerRole::Regular).next())
        .or(all.first())?;
    let first = Some(picked)
        .filter(runs)
        .or_else(|| of(ContainerRole::Regular).find(runs))
        .or_else(|| of(ContainerRole::Sidecar).find(runs))
        .unwrap_or(picked);
    Some(first.name.clone())
}

/// Whether the detail says that nothing runs in `container`: the cluster would only refuse.
fn does_not_run(detail: &DetailView, container: &str) -> bool {
    containers(detail).iter().any(|view| {
        view.name == container
            && matches!(
                view.state,
                ContainerStateView::Waiting { .. } | ContainerStateView::Terminated { .. }
            )
    })
}

/// Makes the host hold the folder the tab shows, and nothing once the tab is left; then asks
/// for the copy the tab wants. Called after each change of the UI and each answer of the host.
pub fn sync(
    source: &Source,
    state: &mut Signal<UiState>,
    detail: Option<&DetailView>,
    downloads: Option<&Path>,
) {
    let host = source.files();
    if !state.peek().detail.as_ref().is_some_and(on_screen) {
        if host.folder().is_some() {
            host.forget();
        }
        return;
    }
    let mut next = state.peek().clone();
    follow(&host, &mut next, detail, downloads);
    if next != *state.peek() {
        state.set(next);
    }
}

/// Whether the tab of `detail` reads a folder.
fn on_screen(detail: &DetailUi) -> bool {
    detail.tab == DetailTab::Files && detail.key.kind == Kind::Pod && detail.files.open
}

/// What [`sync`] does while the tab reads a folder.
fn follow(
    host: &PodFiles,
    ui: &mut UiState,
    detail: Option<&DetailView>,
    downloads: Option<&Path>,
) {
    let Some(shown) = ui.detail.as_mut() else {
        return;
    };
    let detail = detail.filter(|detail| detail.key == shown.key);
    if shown.files.container.is_none() {
        shown.files.container = detail.and_then(first_container);
    }
    let Some(container) = shown.files.container.clone() else {
        return;
    };
    let files = &mut shown.files;
    let held = host.folder().is_some_and(|view| {
        view.pod == shown.key && view.container == container && view.path == files.path
    });
    if !held || std::mem::take(&mut files.again) {
        files.again = false;
        if detail.is_some_and(|detail| does_not_run(detail, &container)) {
            if host.folder().is_some() {
                host.forget();
            }
            // Asked for once it runs.
            files.take(Some(FolderView {
                pod: shown.key.clone(),
                container,
                path: files.path.clone(),
                state: FolderState::Failed(FilesEnd::Cluster(ShellEnd::NotRunning)),
            }));
            return;
        }
        host.open(&shown.key, &container, &files.path);
    }
    files.take(host.folder());
    if let Some(into) = downloads
        && let Some(get) = files.get.take()
        && let Some(folder) = files.folder()
    {
        match get {
            Get::Folder => host.download(None, CopyKind::Folder, into.to_path_buf()),
            Get::Entry(name) => {
                if let Some(entry) = folder.entries.iter().find(|entry| entry.name == name)
                    && let Ok(kind) = copy_kind(&files.path, folder, entry)
                {
                    host.download(Some(&entry.name), kind, into.to_path_buf());
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
