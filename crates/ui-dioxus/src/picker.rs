//! The context picker without drawing (Triage frame A7): its rows, the highlight, its
//! keys and the "Set environment" menu. [`crate::ui::picker`] draws it.
//!
//! # Rows
//!
//! The contexts whose name or server host holds the filter text (case-insensitive), in
//! two groups: "Recent", the contexts opened before in this app (they have a cache),
//! most recent first, the one open now first of all ([`opened_now`]: opened today,
//! even before its cache exists); "Others", the ones never opened, by name. In each
//! group the contexts whose auth the app does not support (greyed) come last. A group
//! without a row is not drawn.
//!
//! # Opening and closing
//!
//! The picker opens at launch when the launch rule gives no context
//! ([`kd_shell::launch`]: it is then *pinned*, the main panel of the window, and cannot
//! close until a pick starts a host), by ⌘O, by a click on the context switcher and by
//! "Changer de contexte…" of the palette. It opens with its highlight on the context
//! the app has open, else on the kubeconfig's `current-context`. Escape (or ⌘O again)
//! closes it when a context is open: the screen and its highlight are back.
//!
//! # Keys
//!
//! The filter field keeps the focus: ↑ ↓ move the highlight across the groups, Enter
//! opens the highlighted context ([`pick`]), ⌘E opens the "Set environment" menu of the
//! highlighted row, ⌘K opens the palette while the picker is pinned (over it), Escape
//! closes the menu first, then the picker when it can. Letters type into the field.
//! In the menu: ↑ ↓ move, Enter sets, Escape closes; every other key is the menu's.
//!
//! # The files box
//!
//! The kubeconfig files opened in the app ("Open a kubeconfig file…", remembered from
//! one launch to the next) are listed under the box, one line each with its state and
//! "Forget" ([`file_keys`]). The field keeps the focus: ↓ on the last row (or with no
//! row) moves the highlight onto the first file, ↓ ↑ move between the files, ↑ on the
//! first one goes back to the last row; Enter forgets the highlighted file
//! ([`forget_file`]: [`Effect::ForgetKubeconfigFile`]); ⌘E does nothing there; Escape,
//! ⌘O, ⌘K and Tab act as on the rows. The file that adds the context the app has open
//! cannot be forgotten (its button is disabled, Enter does nothing). Typing, opening the
//! picker and the pointer on a row bring the highlight back to the rows. After a forget
//! the highlight goes to the file now at that position, else to the new last file, else
//! back to the rows. The footer shows the keys of the place of the highlight
//! ([`footer_hints`]).
//!
//! # Look-alikes
//!
//! Two contexts whose names differ only by hidden characters or spacing look the same
//! ([`look_alikes`], [`crate::text::look_alike_key`]): every one of them is marked, in
//! the picker, the palette, the context switcher and the confirmation of a switch, its
//! hidden characters drawn as their code. The app cannot know which one is genuine: the
//! marker is a label, never a protection (the protected actions ask for the typed name
//! of every context alike).
//!
//! Nothing here sends anything: moving, filtering, the menu, setting an environment and
//! forgetting a file only change the UI state, the preferences file and the list in
//! memory ([`Effect::SetEnvironment`], [`Effect::ForgetKubeconfigFile`]); a pick goes
//! through [`Effect::PickContext`], the path of a launch with `--context` (rule L2).
//!
//! Pure: the reducer is tested without a webview.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use kd_shell::{AddedKubeconfig, AddedState, ContextEntry, Env};

use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, focus_region};
use crate::source::KubeconfigSource;
use crate::state::{EnvMenu, PickerState, UiState};
use crate::text::{look_alike_key, search_form};

/// A group of rows of the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    /// Opened before in this app (a cache exists), most recent first.
    Recent,
    /// Never opened in this app, by name.
    Others,
}

/// One row of the picker: the position of its context in the list, and its group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// The position of the context in the context list.
    pub index: usize,
    /// Its group.
    pub group: Group,
}

/// What the keys need to know of a row shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowKey {
    /// The context name.
    pub name: String,
    /// The app can connect with its auth (an unsupported one is greyed).
    pub supported: bool,
    /// The app has it open.
    pub open: bool,
    /// The checked item of its "Set environment" menu ([`env_choice`]).
    pub env_choice: usize,
}

/// What the keys need to know of a line of the files box (a kubeconfig file opened in
/// the app).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileKey {
    /// The path of the file, as remembered.
    pub path: PathBuf,
    /// "Forget" acts on it: it does not add the context the app has open.
    pub forgettable: bool,
}

/// The lines of the files box of `kubeconfig`, in order: one per kubeconfig file opened
/// in the app; the one that adds the context of `contexts` the app has open (`current`)
/// cannot be forgotten. `unread`: the host never read its kubeconfig
/// ([`crate::source::Frame::kubeconfig_unread`]): no context is open, every file can be.
pub fn file_keys(
    kubeconfig: &KubeconfigSource,
    contexts: &[ContextEntry],
    unread: bool,
) -> Vec<FileKey> {
    let open = contexts
        .iter()
        .find(|context| context.current && !unread)
        .map(|context| context.name.as_str());
    kubeconfig
        .added
        .iter()
        .map(|file| FileKey {
            path: file.path.clone(),
            forgettable: !adds_context(file, open),
        })
        .collect()
}

/// The first context the opened file `path` adds (as given or absolute), when it was
/// read: where the picker opens after "Choisir un fichier…" of the banner.
pub fn first_context_of(kubeconfig: &KubeconfigSource, path: &Path) -> Option<String> {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    kubeconfig
        .added
        .iter()
        .find(|file| file.path == path || file.path == absolute)
        .and_then(|file| match &file.state {
            AddedState::Read { contexts } => contexts.first().cloned(),
            _ => None,
        })
}

/// Whether `file` adds the context `name` (a context first defined in it).
pub fn adds_context(file: &AddedKubeconfig, name: Option<&str>) -> bool {
    let Some(name) = name else {
        return false;
    };
    matches!(&file.state, AddedState::Read { contexts } if contexts.iter().any(|context| context == name))
}

/// The position of the highlighted line of the files box in `files`, when the highlight
/// is on one (a path no longer listed is none).
pub fn file_cursor(picker: &PickerState, files: &[FileKey]) -> Option<usize> {
    picker
        .highlighted_file
        .as_ref()
        .and_then(|path| files.iter().position(|file| &file.path == path))
}

/// The key hints of the picker footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterHints {
    /// The keys of a row: move, open, set environment.
    Rows,
    /// On a line of the files box: move, forget.
    Forget,
    /// Move only: on the file of the open context, or no row is listed but files are.
    MoveOnly,
    /// Nothing to act on.
    Nothing,
}

/// The key hints of the footer for the highlight of `picker` over `rows` and `files`.
pub fn footer_hints(picker: &PickerState, rows: &[RowKey], files: &[FileKey]) -> FooterHints {
    match file_cursor(picker, files) {
        Some(at) if files[at].forgettable => FooterHints::Forget,
        Some(_) => FooterHints::MoveOnly,
        None if !rows.is_empty() => FooterHints::Rows,
        None if !files.is_empty() => FooterHints::MoveOnly,
        None => FooterHints::Nothing,
    }
}

/// The items of the "Set environment" menu, in order: "Deviner d'après le nom" (no
/// override, `None`), PROD, STAGING, DEV, LOCAL, "Aucun environnement".
pub const ENV_CHOICES: [Option<Env>; 6] = [
    None,
    Some(Env::Prod),
    Some(Env::Staging),
    Some(Env::Dev),
    Some(Env::Local),
    Some(Env::Unknown),
];

/// The rows of `contexts` for the filter `query`: "Recent" then "Others" (see the
/// module documentation). `unread`: the host never read its kubeconfig
/// ([`crate::source::Frame::kubeconfig_unread`]): no context is opened now.
pub fn rows(contexts: &[ContextEntry], query: &str, unread: bool) -> Vec<Row> {
    let query = search_form(query.trim());
    let open = |context: &ContextEntry| opened_now(context) && !unread;
    let matches = |context: &ContextEntry| {
        query.is_empty()
            || search_form(&context.name).contains(&query)
            || search_form(&context.server).contains(&query)
    };
    let mut recent: Vec<usize> = Vec::new();
    let mut others: Vec<usize> = Vec::new();
    for (index, context) in contexts.iter().enumerate() {
        if !matches(context) {
            continue;
        }
        if open(context) || context.cached_at.is_some() {
            recent.push(index);
        } else {
            others.push(index);
        }
    }
    // The greyed ones (an auth the app does not support) last in their group.
    let greyed = |context: &ContextEntry| !context.auth.is_supported();
    recent.sort_by(|a, b| {
        let (a, b) = (&contexts[*a], &contexts[*b]);
        greyed(a)
            .cmp(&greyed(b))
            .then_with(|| open(b).cmp(&open(a)))
            .then_with(|| b.cached_at.cmp(&a.cached_at))
            .then_with(|| a.name.cmp(&b.name))
    });
    others.sort_by(|a, b| {
        let (a, b) = (&contexts[*a], &contexts[*b]);
        greyed(a).cmp(&greyed(b)).then_with(|| a.name.cmp(&b.name))
    });
    recent
        .into_iter()
        .map(|index| Row {
            index,
            group: Group::Recent,
        })
        .chain(others.into_iter().map(|index| Row {
            index,
            group: Group::Others,
        }))
        .collect()
}

/// Whether `context` is the one the app has open (and can open): it was opened now,
/// whatever its cache says (the list of a host is read before its first session
/// writes a cache).
pub fn opened_now(context: &ContextEntry) -> bool {
    context.current && context.auth.is_supported()
}

/// The keys' view of `rows`. `unread`: the host never read its kubeconfig
/// ([`crate::source::Frame::kubeconfig_unread`]): no row is open, a pick of the
/// `current` one starts a new host.
pub fn row_keys(contexts: &[ContextEntry], rows: &[Row], unread: bool) -> Vec<RowKey> {
    rows.iter()
        .map(|row| {
            let context = &contexts[row.index];
            RowKey {
                name: context.name.clone(),
                supported: context.auth.is_supported(),
                open: context.current && !unread,
                env_choice: env_choice(context),
            }
        })
        .collect()
}

/// The names of `contexts` that look the same as another one: two or more different
/// raw names with one [`look_alike_key`]. Computed over the whole list, never the rows a
/// filter leaves (a filter on the host of one of them still marks it). A single name
/// with hidden characters and no twin is not marked.
pub fn look_alikes(contexts: &[ContextEntry]) -> HashSet<&str> {
    let mut groups: HashMap<String, HashSet<&str>> = HashMap::new();
    for context in contexts {
        groups
            .entry(look_alike_key(&context.name))
            .or_default()
            .insert(context.name.as_str());
    }
    groups
        .into_values()
        .filter(|names| names.len() > 1)
        .flatten()
        .collect()
}

/// Whether the context `name` has a look-alike in `contexts` (see [`look_alikes`]).
pub fn has_look_alike(contexts: &[ContextEntry], name: &str) -> bool {
    let key = look_alike_key(name);
    contexts
        .iter()
        .any(|context| context.name != name && look_alike_key(&context.name) == key)
}

/// The row the picker highlights when it opens: the context the app has open, else the
/// kubeconfig's `current-context`, else the first row (`None`).
pub fn default_highlight(contexts: &[ContextEntry]) -> Option<String> {
    contexts
        .iter()
        .find(|context| context.current)
        .or_else(|| contexts.iter().find(|context| context.kubeconfig_current))
        .map(|context| context.name.clone())
}

/// The position of the highlighted row in `rows`: the row of its name, else the first.
pub fn cursor(picker: &PickerState, rows: &[RowKey]) -> usize {
    picker
        .highlighted
        .as_ref()
        .and_then(|name| rows.iter().position(|row| &row.name == name))
        .unwrap_or(0)
}

/// The checked item of the "Set environment" menu of `context`: "Deviner d'après le
/// nom" while its environment is the guess, else its environment.
pub fn env_choice(context: &ContextEntry) -> usize {
    if context.env_guessed {
        return 0;
    }
    ENV_CHOICES
        .iter()
        .position(|choice| *choice == Some(context.env))
        .unwrap_or(0)
}

/// Opens the picker with its highlight on `highlighted` (see [`default_highlight`]):
/// the palette, the shortcuts sheet and the preview of the diagnostic report close (a
/// report of the context it may leave), the filter field takes the focus.
pub fn open_picker(ui: &mut UiState, highlighted: Option<String>) -> Vec<Effect> {
    ui.diagnostic = None;
    let mut effects = Vec::new();
    if ui.palette.open {
        ui.palette.open = false;
        ui.palette.query.clear();
        effects.push(Effect::PaletteIndex(false));
    }
    ui.shortcuts_open = false;
    let return_focus = if ui.picker.open {
        ui.picker.return_focus
    } else {
        ui.focus
    };
    ui.picker = PickerState {
        open: true,
        pinned: ui.picker.pinned,
        query: String::new(),
        highlighted,
        highlighted_file: None,
        return_focus,
        env_menu: None,
        file_error: None,
    };
    effects.push(Effect::Focus(FocusTarget::PickerSearch));
    effects
}

/// Closes the picker (Escape, ⌘O, a pick that only closes it) and gives the focus back
/// to the region it came from. A pinned picker (no context open) cannot close: only its
/// menu does, and its field keeps the focus (a click on a greyed row took it).
pub fn close_picker(ui: &mut UiState) -> Vec<Effect> {
    if ui.picker.pinned {
        ui.picker.env_menu = None;
        return vec![Effect::Focus(FocusTarget::PickerSearch)];
    }
    let region = ui.picker.return_focus;
    ui.picker = PickerState::default();
    focus_region(ui, region)
}

/// Picks `row` (Enter, a click): the context the app has open, or one whose auth is not
/// supported, only closes the picker (when it can close), as before; any other one is
/// opened through [`Effect::PickContext`] (rule L2: a confirmation first when a dialog
/// or a chain is open). While the "Set environment" menu is open, a click on a row only
/// closes the menu: nothing opens.
pub fn pick(ui: &mut UiState, row: Option<&RowKey>) -> Vec<Effect> {
    if ui.picker.env_menu.is_some() {
        return close_env_menu(ui);
    }
    let Some(row) = row else {
        return Vec::new();
    };
    if row.open || !row.supported {
        return close_picker(ui);
    }
    vec![Effect::PickContext(row.name.clone())]
}

/// Opens the "Set environment" menu on `row`, its keyboard row on the checked item.
pub fn open_env_menu(ui: &mut UiState, row: &RowKey) -> Vec<Effect> {
    ui.picker.highlighted = Some(row.name.clone());
    ui.picker.highlighted_file = None;
    ui.picker.env_menu = Some(EnvMenu {
        context: row.name.clone(),
        cursor: row.env_choice,
    });
    Vec::new()
}

/// Sets the environment of the menu's context to the item `choice` of [`ENV_CHOICES`]
/// and closes the menu (the filter field keeps the focus).
pub fn choose_env(ui: &mut UiState, choice: usize) -> Vec<Effect> {
    let Some(menu) = ui.picker.env_menu.take() else {
        return Vec::new();
    };
    let env = ENV_CHOICES[choice.min(ENV_CHOICES.len() - 1)];
    vec![
        Effect::SetEnvironment {
            context: menu.context,
            env,
        },
        Effect::Focus(FocusTarget::PickerSearch),
    ]
}

/// Closes the "Set environment" menu; the filter field keeps the focus.
pub fn close_env_menu(ui: &mut UiState) -> Vec<Effect> {
    ui.picker.env_menu = None;
    vec![Effect::Focus(FocusTarget::PickerSearch)]
}

/// The filter text changed: the first row is highlighted again.
pub fn set_query(ui: &mut UiState, text: String) {
    ui.picker.query = text;
    ui.picker.highlighted = None;
    ui.picker.highlighted_file = None;
    ui.picker.env_menu = None;
}

/// Highlights the row `name` (the pointer, the keys): the highlight leaves the files
/// box.
pub fn highlight(ui: &mut UiState, name: &str) {
    if ui.picker.highlighted.as_deref() != Some(name) {
        ui.picker.highlighted = Some(name.to_string());
    }
    ui.picker.highlighted_file = None;
}

/// Highlights the line of the file `path` of the files box (the pointer, the keys): no
/// row is highlighted while it is there.
pub fn highlight_file(ui: &mut UiState, path: &Path) {
    if ui.picker.highlighted_file.as_deref() != Some(path) {
        ui.picker.highlighted_file = Some(path.to_path_buf());
    }
}

/// "Forget" the file `path` of the files box (Enter on its line, its button): when the
/// highlight is on it, it goes to the file that takes its place, else to the new last
/// file, else back to the rows; the refusal line of an earlier add goes (it may ask for
/// this very forget); then [`Effect::ForgetKubeconfigFile`]. The file of the open
/// context (not forgettable) and a path not listed change nothing.
pub fn forget_file(ui: &mut UiState, path: &Path, files: &[FileKey]) -> Vec<Effect> {
    let Some(position) = files.iter().position(|file| file.path == path) else {
        return Vec::new();
    };
    if !files[position].forgettable {
        return Vec::new();
    }
    if ui.picker.highlighted_file.as_deref() == Some(path) {
        let rest: Vec<&FileKey> = files.iter().filter(|file| file.path != path).collect();
        ui.picker.highlighted_file = rest
            .get(position)
            .or(rest.last())
            .map(|file| file.path.clone());
    }
    ui.picker.file_error = None;
    vec![Effect::ForgetKubeconfigFile(path.to_path_buf())]
}

/// The keys while the picker is open (see the module documentation).
pub fn picker_key(ui: &mut UiState, input: &KeyInput, cx: &KeyContext<'_>) -> KeyOutcome {
    if ui.picker.env_menu.is_some() {
        return env_menu_key(ui, input);
    }
    let rows = cx.picker;
    let files = cx.picker_files;
    let cursor = cursor(&ui.picker, rows);
    let on_file = file_cursor(&ui.picker, files);
    if input.is(&KeyName::Escape) {
        return KeyOutcome::handled(close_picker(ui));
    }
    if input.command && !input.alt {
        let letter = match &input.key {
            KeyName::Char(text) => text.to_lowercase(),
            _ => String::new(),
        };
        match (letter.as_str(), input.shift) {
            // ⌘O again closes it, as Escape does.
            ("o", false) => return KeyOutcome::handled(close_picker(ui)),
            ("e", false) => {
                // On a line of the files box: nothing (a file has no environment).
                let effects = match (on_file, rows.get(cursor)) {
                    (None, Some(row)) => open_env_menu(ui, row),
                    _ => Vec::new(),
                };
                return KeyOutcome::handled(effects);
            }
            // ⌘K: the palette, over the picker while it is pinned (no context open).
            // Over a picker that can close, the window shortcuts wait, as before.
            ("k", false) if ui.picker.pinned => {
                let effects = crate::palette::open_palette(ui, crate::palette::PaletteMode::Search);
                return KeyOutcome::handled(effects);
            }
            _ => {}
        }
    }
    let moved = |ui: &mut UiState, to: usize| {
        let Some(row) = rows.get(to) else {
            return KeyOutcome::handled(Vec::new());
        };
        highlight(ui, &row.name);
        KeyOutcome::handled(vec![Effect::RevealPickerRow(row.name.clone())])
    };
    let to_file = |ui: &mut UiState, to: usize| {
        let Some(file) = files.get(to) else {
            return KeyOutcome::handled(Vec::new());
        };
        highlight_file(ui, &file.path);
        KeyOutcome::handled(vec![Effect::RevealPickerFile(file.path.clone())])
    };
    if let Some(at) = on_file {
        if input.key == KeyName::ArrowDown && !input.command {
            return to_file(ui, (at + 1).min(files.len() - 1));
        }
        if input.key == KeyName::ArrowUp && !input.command {
            // From the first file back to the last row, when there is one.
            return match (at, rows.len()) {
                (0, 0) => to_file(ui, 0),
                (0, count) => moved(ui, count - 1),
                _ => to_file(ui, at - 1),
            };
        }
        if input.key == KeyName::Enter && !input.command && !input.alt {
            let path = files[at].path.clone();
            return KeyOutcome::handled(forget_file(ui, &path, files));
        }
    }
    if input.key == KeyName::ArrowDown && !input.command {
        // Past the last row (or with no row): onto the first file, when there is one.
        if !files.is_empty() && cursor + 1 >= rows.len() {
            return to_file(ui, 0);
        }
        let last = rows.len().saturating_sub(1);
        return moved(ui, (cursor + 1).min(last));
    }
    if input.key == KeyName::ArrowUp && !input.command {
        return moved(ui, cursor.saturating_sub(1));
    }
    if input.key == KeyName::Enter && !input.command && !input.alt {
        return KeyOutcome::handled(pick(ui, rows.get(cursor)));
    }
    if input.key == KeyName::Tab || crate::keys::is_window_chord(input) {
        // The focus stays in the field; the other window shortcuts wait.
        return KeyOutcome::handled(Vec::new());
    }
    // Letters, `?` and the editing chords go to the field.
    KeyOutcome::ignored()
}

/// The keys while the "Set environment" menu is open: ↑ ↓ move, Enter (or Space) sets,
/// Escape, Tab or ⌘O (which closes like Escape) closes it; it keeps every other key.
fn env_menu_key(ui: &mut UiState, input: &KeyInput) -> KeyOutcome {
    let Some(menu) = ui.picker.env_menu.as_mut() else {
        return KeyOutcome::ignored();
    };
    let last = ENV_CHOICES.len() - 1;
    match &input.key {
        KeyName::Escape | KeyName::Tab => KeyOutcome::handled(close_env_menu(ui)),
        KeyName::ArrowDown => {
            menu.cursor = (menu.cursor + 1).min(last);
            KeyOutcome::handled(Vec::new())
        }
        KeyName::ArrowUp => {
            menu.cursor = menu.cursor.saturating_sub(1);
            KeyOutcome::handled(Vec::new())
        }
        KeyName::Home => {
            menu.cursor = 0;
            KeyOutcome::handled(Vec::new())
        }
        KeyName::End => {
            menu.cursor = last;
            KeyOutcome::handled(Vec::new())
        }
        KeyName::Enter => {
            let choice = menu.cursor;
            KeyOutcome::handled(choose_env(ui, choice))
        }
        _ if input.is_char(" ") => {
            let choice = menu.cursor;
            KeyOutcome::handled(choose_env(ui, choice))
        }
        // ⌘E again closes it, and so does ⌘O (like Escape: the menu first).
        KeyName::Char(text)
            if input.command
                && (text.eq_ignore_ascii_case("e")
                    || (text.eq_ignore_ascii_case("o") && !input.shift && !input.alt)) =>
        {
            KeyOutcome::handled(close_env_menu(ui))
        }
        _ if input.command && !crate::keys::is_window_chord(input) => KeyOutcome::ignored(),
        _ => KeyOutcome::handled(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_shell::AuthKind;

    const DAY: i64 = 24 * 3_600_000;
    const NOW: i64 = 1_795_514_400_000;

    fn context(name: &str, server: &str, cached_days: Option<i64>) -> ContextEntry {
        let auth = if name.ends_with("oidc") {
            AuthKind::Oidc
        } else {
            AuthKind::Token
        };
        ContextEntry {
            name: name.to_string(),
            server: server.to_string(),
            auth,
            namespace: None,
            cached_at: cached_days.map(|days| NOW - days * DAY),
            current: false,
            kubeconfig_current: false,
            env: kd_shell::guess_env(name, server),
            env_guessed: true,
            short_name: name.to_string(),
        }
    }

    /// The welcome contexts and one more, `name`.
    fn welcome_and(name: &str) -> Vec<ContextEntry> {
        let mut contexts = crate::fixture::welcome_contexts(crate::fixture::WELCOME_NOW, None);
        contexts.push(context(name, "evil.example.internal", None));
        contexts
    }

    #[test]
    fn names_that_look_the_same_are_all_marked() {
        let contexts = welcome_and("prod-eu-west\u{202e}");
        let twins = look_alikes(&contexts);
        assert_eq!(
            twins,
            HashSet::from(["prod-eu-west", "prod-eu-west\u{202e}"]),
            "the legit name and its twin; staging-eu and the others are not marked"
        );
        assert!(has_look_alike(&contexts, "prod-eu-west"));
        assert!(has_look_alike(&contexts, "prod-eu-west\u{202e}"));
        assert!(!has_look_alike(&contexts, "staging-eu"));
        // Three of a kind: all marked.
        let mut three = contexts.clone();
        three.push(context("prod-eu-west\u{200b}", "x.example.internal", None));
        assert_eq!(look_alikes(&three).len(), 3);
        // Case variants look different; a lone name with a hidden character has no twin.
        let contexts = welcome_and("PROD-eu-west");
        assert!(look_alikes(&contexts).is_empty());
        let contexts = welcome_and("dev\u{202e}");
        assert!(look_alikes(&contexts).is_empty());
        assert!(!has_look_alike(&contexts, "dev\u{202e}"));
        // Spacing alone.
        let contexts = vec![
            context("prod eu", "a", None),
            context("prod  eu", "b", None),
            context("prodeu", "c", None),
        ];
        assert_eq!(
            look_alikes(&contexts),
            HashSet::from(["prod eu", "prod  eu"])
        );
    }

    /// However many hidden characters, wherever they are, the twin and the legit name
    /// are both marked and drawn differently, and the escaped form holds only visible
    /// characters.
    #[test]
    fn more_hidden_characters_never_hide_the_marker() {
        use crate::text::{NamePart, escaped_name, is_hidden_in_name, name_parts};
        let extras = [
            "\u{202e}",
            "\u{202e}\u{2066}\u{200f}",
            "\u{200b}",
            "\u{feff}",
            "\u{ad}",
            "\u{2060}",
            "\u{180e}",
            "\u{e0041}",
            "\u{fe0f}",
            "\u{7}\u{1b}\u{9b}",
            "\u{3164}",
            "\u{2800}",
            // Outside Default_Ignorable, drawn as nothing or a bare blank by the webview.
            "\u{fff9}",
            "\u{fffa}\u{fffb}",
            "\u{fffc}",
            "\u{16fe4}",
        ];
        let legit = "prod-eu-west";
        for extra in extras {
            for twin in [
                format!("{extra}{legit}"),
                format!("prod-eu{extra}-west"),
                format!("{legit}{}", extra.repeat(64)),
            ] {
                let contexts = welcome_and(&twin);
                let twins = look_alikes(&contexts);
                assert!(
                    twins.contains(legit) && twins.contains(twin.as_str()),
                    "{twin:?}"
                );
                assert_eq!(twins.len(), 2, "{twin:?}");
                assert_ne!(name_parts(legit), name_parts(&twin), "{twin:?}");
                assert!(
                    name_parts(&twin)
                        .iter()
                        .any(|part| matches!(part, NamePart::Hidden { .. })),
                    "{twin:?}"
                );
                let escaped = escaped_name(&twin);
                assert!(
                    !escaped
                        .chars()
                        .any(|c| is_hidden_in_name(c) || c.is_whitespace()),
                    "{escaped}"
                );
                assert_ne!(escaped, legit);
            }
        }
    }

    fn names(contexts: &[ContextEntry], rows: &[Row]) -> Vec<(String, Group)> {
        rows.iter()
            .map(|row| (contexts[row.index].name.clone(), row.group))
            .collect()
    }

    /// Recent: opened before, most recent first (ties by name); Others: never
    /// opened, by name; the greyed ones (auth not supported) last. The filter reads
    /// the name and the host, in any case.
    #[test]
    fn recent_then_others_and_the_filter_reads_name_and_host() {
        let contexts = vec![
            context("prod-us-east", "api.prod-us-east.example.internal", None),
            context("kind-kwok-bench", "127.0.0.1:6443", Some(7)),
            context("staging-eu", "api.staging-eu.example.internal", Some(3)),
            context("legacy-oidc", "legacy.example.internal:6443", None),
            context("prod-eu-west", "api.prod-eu-west.example.internal", Some(1)),
            context("b-same-day", "b.example", Some(3)),
        ];
        let all = rows(&contexts, "", false);
        assert_eq!(
            names(&contexts, &all),
            vec![
                ("prod-eu-west".to_string(), Group::Recent),
                ("b-same-day".to_string(), Group::Recent),
                ("staging-eu".to_string(), Group::Recent),
                ("kind-kwok-bench".to_string(), Group::Recent),
                ("prod-us-east".to_string(), Group::Others),
                ("legacy-oidc".to_string(), Group::Others),
            ]
        );
        let prod = rows(&contexts, " PROD ", false);
        assert_eq!(
            names(&contexts, &prod),
            vec![
                ("prod-eu-west".to_string(), Group::Recent),
                ("prod-us-east".to_string(), Group::Others),
            ]
        );
        let host = rows(&contexts, "127.0.0", false);
        assert_eq!(names(&contexts, &host)[0].0, "kind-kwok-bench");
        assert!(rows(&contexts, "zzz", false).is_empty());

        // The context open now leads Recent, even before its first session wrote a
        // cache; an open one the app cannot use (greyed) does not count as opened.
        let mut contexts = contexts;
        contexts[0].current = true;
        let all = rows(&contexts, "", false);
        assert_eq!(
            names(&contexts, &all)[..2],
            [
                ("prod-us-east".to_string(), Group::Recent),
                ("prod-eu-west".to_string(), Group::Recent),
            ]
        );
        // A host that never read its kubeconfig opened nothing.
        assert_eq!(
            names(&contexts, &rows(&contexts, "prod-us", true)),
            [("prod-us-east".to_string(), Group::Others)]
        );
        contexts[0].current = false;
        contexts[3].current = true;
        assert_eq!(
            names(&contexts, &rows(&contexts, "oidc", false)),
            [("legacy-oidc".to_string(), Group::Others)]
        );
    }

    /// The picker opens on the open context, else on the kubeconfig's
    /// `current-context`, else on the first row.
    #[test]
    fn the_highlight_starts_on_the_open_context_then_the_current_context() {
        let mut contexts = vec![
            context("a", "a", None),
            context("b", "b", None),
            context("c", "c", None),
        ];
        assert_eq!(default_highlight(&contexts), None);
        contexts[1].kubeconfig_current = true;
        assert_eq!(default_highlight(&contexts).as_deref(), Some("b"));
        contexts[2].current = true;
        assert_eq!(default_highlight(&contexts).as_deref(), Some("c"));
    }

    /// The keys of the picker over three rows: the menu keeps the keys first, Escape
    /// closes it, then the picker when it can (a pinned one cannot); Enter on a greyed
    /// row opens nothing.
    #[test]
    fn the_keys_of_the_picker_and_of_its_menu() {
        use crate::keys::{KeyContext, KeyInput, handle_key};
        use crate::state::Region;
        let table =
            kd_api::view::TableSnapshot::<kd_api::rows::PodRow>::empty(kd_api::view::TableId::Pods);
        let rows = vec![
            RowKey {
                name: "staging-eu".to_string(),
                supported: true,
                open: false,
                env_choice: 0,
            },
            RowKey {
                name: "legacy-oidc".to_string(),
                supported: false,
                open: false,
                env_choice: 0,
            },
        ];
        let press = |ui: &mut UiState, input: KeyInput| {
            handle_key(
                ui,
                &input,
                &KeyContext {
                    table: &table,
                    picker: &rows,
                    picker_files: &[],
                    chain_focus: &[],
                    chain_objects: &[],
                    chain_shown: false,
                    logs: Default::default(),
                    known_chain: false,
                    exec_block: None,
                    dialog_open: false,
                    current_context: None,
                    palette: &[],
                    kind_views: &[],
                    issues: None,
                },
            )
        };
        let command = |letter: &str| KeyInput {
            command: true,
            ..KeyInput::char(letter)
        };
        let mut ui = UiState::default();
        ui.picker.pinned = true;
        let _ = open_picker(&mut ui, None);
        // Pinned: Escape and ⌘O keep it open.
        press(&mut ui, KeyInput::plain(KeyName::Escape));
        press(&mut ui, command("o"));
        assert!(ui.picker.open);
        // ⌘E: the menu of the highlighted row, on its checked item.
        press(&mut ui, command("e"));
        assert_eq!(
            ui.picker.env_menu,
            Some(EnvMenu {
                context: "staging-eu".to_string(),
                cursor: 0,
            })
        );
        // It keeps the keys: letters do not type, ↓ moves, Escape closes it first.
        assert!(press(&mut ui, KeyInput::char("x")).handled);
        press(&mut ui, KeyInput::plain(KeyName::ArrowDown));
        press(&mut ui, KeyInput::plain(KeyName::ArrowDown));
        let outcome = press(&mut ui, KeyInput::plain(KeyName::Enter));
        assert_eq!(
            outcome.effects,
            vec![
                Effect::SetEnvironment {
                    context: "staging-eu".to_string(),
                    env: Some(Env::Staging),
                },
                Effect::Focus(FocusTarget::PickerSearch),
            ]
        );
        assert!(ui.picker.env_menu.is_none() && ui.picker.open);
        press(&mut ui, command("e"));
        press(&mut ui, KeyInput::plain(KeyName::Escape));
        assert!(ui.picker.env_menu.is_none() && ui.picker.open);
        // ⌘O closes it like Escape: the menu first.
        press(&mut ui, command("e"));
        let outcome = press(&mut ui, command("o"));
        assert_eq!(
            outcome.effects,
            vec![Effect::Focus(FocusTarget::PickerSearch)]
        );
        assert!(ui.picker.env_menu.is_none() && ui.picker.open);
        // With the menu open, a click on a row only closes the menu: nothing opens.
        press(&mut ui, command("e"));
        let effects = pick(&mut ui, Some(&rows[0]));
        assert_eq!(effects, vec![Effect::Focus(FocusTarget::PickerSearch)]);
        assert!(ui.picker.env_menu.is_none() && ui.picker.open);
        assert_eq!(
            pick(&mut ui, Some(&rows[0])),
            vec![Effect::PickContext("staging-eu".to_string())]
        );
        // Enter on the greyed row: nothing opens, the field keeps the focus.
        press(&mut ui, KeyInput::plain(KeyName::ArrowDown));
        let outcome = press(&mut ui, KeyInput::plain(KeyName::Enter));
        assert_eq!(
            outcome.effects,
            vec![Effect::Focus(FocusTarget::PickerSearch)]
        );
        assert!(ui.picker.open);
        // Once a context is open it can close: Escape gives the focus back.
        ui.picker.pinned = false;
        ui.picker.return_focus = Region::Table;
        let outcome = press(&mut ui, KeyInput::plain(KeyName::Escape));
        assert!(!ui.picker.open);
        assert_eq!(outcome.effects, vec![Effect::Focus(FocusTarget::Table)]);
    }

    /// The keys of the files box: ↓ from the last row onto the first file, ↓ stops on
    /// the last file, ↑ from the first file back to the last row; ↓ with no row goes to
    /// the files; Enter forgets a forgettable file (the highlight moves on), nothing on
    /// the file of the open context; ⌘E nothing; typing goes back to the rows; Escape
    /// as on the rows.
    #[test]
    fn the_keys_of_the_files_box() {
        use crate::keys::{KeyContext, handle_key};
        let table =
            kd_api::view::TableSnapshot::<kd_api::rows::PodRow>::empty(kd_api::view::TableId::Pods);
        let row = |name: &str| RowKey {
            name: name.to_string(),
            supported: true,
            open: false,
            env_choice: 0,
        };
        let file = |name: &str, forgettable| FileKey {
            path: PathBuf::from(format!("/kube/{name}.yaml")),
            forgettable,
        };
        let rows = vec![row("staging-eu"), row("prod-eu-west")];
        let files = vec![file("a", true), file("b", false), file("c", true)];
        let press = |ui: &mut UiState, input: KeyInput, rows: &[RowKey], files: &[FileKey]| {
            handle_key(
                ui,
                &input,
                &KeyContext {
                    table: &table,
                    picker: rows,
                    picker_files: files,
                    chain_focus: &[],
                    chain_objects: &[],
                    chain_shown: false,
                    logs: Default::default(),
                    known_chain: false,
                    exec_block: None,
                    dialog_open: false,
                    current_context: None,
                    palette: &[],
                    kind_views: &[],
                    issues: None,
                },
            )
        };
        let down = || KeyInput::plain(KeyName::ArrowDown);
        let up = || KeyInput::plain(KeyName::ArrowUp);
        let mut ui = UiState::default();
        ui.picker.pinned = true;
        let _ = open_picker(&mut ui, Some("prod-eu-west".to_string()));
        assert_eq!(footer_hints(&ui.picker, &rows, &files), FooterHints::Rows);
        // ↓ on the last row: onto the first file, revealed.
        let outcome = press(&mut ui, down(), &rows, &files);
        assert_eq!(
            outcome.effects,
            vec![Effect::RevealPickerFile(files[0].path.clone())]
        );
        assert_eq!(file_cursor(&ui.picker, &files), Some(0));
        assert_eq!(footer_hints(&ui.picker, &rows, &files), FooterHints::Forget);
        // ⌘E on a file: nothing.
        let command_e = KeyInput {
            command: true,
            ..KeyInput::char("e")
        };
        let outcome = press(&mut ui, command_e.clone(), &rows, &files);
        assert!(outcome.handled && outcome.effects.is_empty());
        assert!(ui.picker.env_menu.is_none());
        // ↓ ↓ ↓: stops on the last file.
        press(&mut ui, down(), &rows, &files);
        assert_eq!(
            footer_hints(&ui.picker, &rows, &files),
            FooterHints::MoveOnly
        );
        // Enter on the file of the open context: nothing.
        let outcome = press(&mut ui, KeyInput::plain(KeyName::Enter), &rows, &files);
        assert!(outcome.handled && outcome.effects.is_empty());
        assert_eq!(file_cursor(&ui.picker, &files), Some(1));
        press(&mut ui, down(), &rows, &files);
        press(&mut ui, down(), &rows, &files);
        assert_eq!(file_cursor(&ui.picker, &files), Some(2));
        // ↑ ↑ then ↑ from the first file: back to the last row.
        press(&mut ui, up(), &rows, &files);
        press(&mut ui, up(), &rows, &files);
        let outcome = press(&mut ui, up(), &rows, &files);
        assert_eq!(
            outcome.effects,
            vec![Effect::RevealPickerRow("prod-eu-west".to_string())]
        );
        assert_eq!(file_cursor(&ui.picker, &files), None);
        assert_eq!(ui.picker.highlighted.as_deref(), Some("prod-eu-west"));
        // Enter on a forgettable file: the effect, the highlight on the file that takes
        // its place, the refusal of an earlier add gone (it asked for this forget).
        press(&mut ui, down(), &rows, &files);
        let too_many = (
            kd_api::Code::AuthKubeconfigTooManyFiles,
            kd_api::Params::new(),
        );
        ui.picker.file_error = Some(too_many.clone());
        let outcome = press(&mut ui, KeyInput::plain(KeyName::Enter), &rows, &files);
        assert_eq!(
            outcome.effects,
            vec![Effect::ForgetKubeconfigFile(files[0].path.clone())]
        );
        assert_eq!(ui.picker.highlighted_file.as_ref(), Some(&files[1].path));
        assert_eq!(ui.picker.file_error, None);
        // Enter on the file of the open context forgets nothing: the line stays.
        ui.picker.file_error = Some(too_many.clone());
        assert!(
            press(&mut ui, KeyInput::plain(KeyName::Enter), &rows, &files)
                .effects
                .is_empty()
        );
        assert_eq!(ui.picker.file_error, Some(too_many));
        ui.picker.file_error = None;
        // The last one forgotten: the highlight on the new last file; the only one:
        // back to the rows.
        ui.picker.highlighted_file = Some(files[2].path.clone());
        let effects = forget_file(&mut ui, &files[2].path, &files);
        assert_eq!(
            effects,
            vec![Effect::ForgetKubeconfigFile(files[2].path.clone())]
        );
        assert_eq!(ui.picker.highlighted_file.as_ref(), Some(&files[1].path));
        let alone = vec![file("a", true)];
        ui.picker.highlighted_file = Some(alone[0].path.clone());
        let _ = forget_file(&mut ui, &alone[0].path, &alone);
        assert_eq!(ui.picker.highlighted_file, None);
        // A forget of another line (its button) leaves the highlight where it is.
        ui.picker.highlighted_file = Some(files[1].path.clone());
        let _ = forget_file(&mut ui, &files[2].path, &files);
        assert_eq!(ui.picker.highlighted_file.as_ref(), Some(&files[1].path));
        // Typing goes back to the rows.
        set_query(&mut ui, "prod".to_string());
        assert_eq!(file_cursor(&ui.picker, &files), None);
        // No row (a filter that matches nothing): ↓ goes to the files; ↑ on the first
        // file stays there.
        assert_eq!(footer_hints(&ui.picker, &[], &files), FooterHints::MoveOnly);
        press(&mut ui, down(), &[], &files);
        assert_eq!(file_cursor(&ui.picker, &files), Some(0));
        press(&mut ui, up(), &[], &files);
        assert_eq!(file_cursor(&ui.picker, &files), Some(0));
        assert_eq!(footer_hints(&ui.picker, &[], &[]), FooterHints::Nothing);
        // Escape on a file: as on the rows (pinned: it stays).
        press(&mut ui, KeyInput::plain(KeyName::Escape), &rows, &files);
        assert!(ui.picker.open);
        // Hovering a row brings the highlight back to the rows.
        highlight(&mut ui, "staging-eu");
        assert_eq!(file_cursor(&ui.picker, &files), None);
        // Without files, ↓ on the last row stays there, as before.
        let _ = open_picker(&mut ui, Some("prod-eu-west".to_string()));
        let outcome = press(&mut ui, down(), &rows, &[]);
        assert_eq!(
            outcome.effects,
            vec![Effect::RevealPickerRow("prod-eu-west".to_string())]
        );
        // Opening the picker clears the highlight of a file.
        ui.picker.highlighted_file = Some(files[0].path.clone());
        let _ = open_picker(&mut ui, None);
        assert_eq!(ui.picker.highlighted_file, None);
    }

    /// The lines of the files box: the file that adds the context the app has open
    /// cannot be forgotten, unless its host never read its kubeconfig.
    #[test]
    fn the_file_of_the_open_context_is_not_forgettable() {
        let fixture = crate::fixture::welcome_files();
        let keys = file_keys(&fixture.kubeconfig, &fixture.contexts, false);
        assert_eq!(keys.len(), 3);
        assert!(keys.iter().all(|key| key.forgettable));
        let mut contexts = fixture.contexts.clone();
        for context in &mut contexts {
            context.current = context.name == crate::fixture::WELCOME_OPENED_CONTEXT;
        }
        let keys = file_keys(&fixture.kubeconfig, &contexts, false);
        let forgettable: Vec<bool> = keys.iter().map(|key| key.forgettable).collect();
        assert_eq!(forgettable, [false, true, true]);
        // A host that never read its kubeconfig has no context open.
        let keys = file_keys(&fixture.kubeconfig, &contexts, true);
        assert!(keys.iter().all(|key| key.forgettable));
    }

    #[test]
    fn the_checked_environment_is_the_guess_or_the_override() {
        let mut entry = context("prod-eu", "x", None);
        assert_eq!(env_choice(&entry), 0);
        entry.env_guessed = false;
        entry.env = Env::Dev;
        assert_eq!(ENV_CHOICES[env_choice(&entry)], Some(Env::Dev));
        entry.env = Env::Unknown;
        assert_eq!(ENV_CHOICES[env_choice(&entry)], Some(Env::Unknown));
    }
}
