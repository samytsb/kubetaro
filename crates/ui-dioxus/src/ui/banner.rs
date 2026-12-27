//! The one banner slot at the top of the main panel, under the main bar (rules L5 and
//! L6), and the access lines above a table (rule L6).
//!
//! The content comes from [`crate::live::banner`] and [`crate::live::access_lines`];
//! this module only draws it and wires the buttons: "Réessayer", "Annuler" and "Lancer
//! dans un terminal" answer the connection ([`crate::live::banner_command`]), "Copier
//! la commande" copies the command text, "Ajouter un dossier…" opens the folder panel
//! of the system and adds the folder picked to the folders searched for exec plugins
//! ([`add_folder_dialog`]), "Choisir un fichier…" opens the file panel of "Ouvrir un
//! fichier kubeconfig…", then the context picker ([`choose_file_dialog`]), "Choisir…"
//! of the namespace cap line opens the popover of the namespace token (the namespaces
//! picked are watched first, [`crate::lists::open_namespace_menu`]). Every other
//! button is drawn disabled (rule L8).

use std::path::Path;

use dioxus::desktop::DesktopContext;
use dioxus::prelude::*;
use kd_api::view::TableId;
use kd_api::{Code, Params};
use kd_catalog::keys;
use tokio::sync::mpsc::unbounded_channel;

use super::View;
use crate::clipboard;
use crate::keys::focus_back;
use crate::live::{
    AccessLine, BANNER_COMMAND_ID, Banner, BannerAction, BannerButton, access_command_id,
    access_kinds, access_lines, banner_command,
};
use crate::picker::{default_highlight, first_context_of, open_picker};
use crate::protected::Toast;
use crate::source::Source;
use crate::state::CopiedText;

/// The banner of the frame, if any: the exec banner of the last action first (the
/// user just asked for it; it stays until "Fermer"), else the connection's.
pub fn render(view: &View) -> Element {
    if let Some(exec) = super::protected::banner(view) {
        return exec;
    }
    let Some(banner) = crate::live::banner(view.catalog(), &view.frame, &view.data) else {
        return rsx! {};
    };
    banner_element(view, &banner)
}

/// One banner: what happened, the device code and URL, the command, the plugin output,
/// then the buttons and the code.
fn banner_element(view: &View, banner: &Banner) -> Element {
    let class = format!("banner {} on-slab", banner.tone.class());
    let role = if banner.tone == crate::live::Tone::Critical {
        "alert"
    } else {
        "status"
    };
    let command = banner.command.as_ref().map(|command| command.mono.as_str());
    let copied = command.and_then(|command| copied_text(view, BANNER_COMMAND_ID, command));
    rsx! {
        section { class: "{class}", role: role,
            {body(banner, BANNER_COMMAND_ID)}
            div { class: "banner-actions",
                for (index , button) in banner.buttons.iter().enumerate() {
                    {banner_button(view, button, index, command)}
                }
                if let Some(copied) = copied {
                    span { class: "copied", role: "status", "{copied}" }
                }
                if let Some(note) = &banner.note {
                    span { class: "copied", role: "status", "{note}" }
                }
            }
        }
    }
}

/// What a banner says, without its buttons. `command_id` is the id of its command.
pub(super) fn body(banner: &Banner, command_id: &'static str) -> Element {
    let code = banner.code.map(|code| code.as_str());
    rsx! {
        div { class: "banner-body",
            p { class: "banner-title", "{banner.title}" }
            if banner.detail.is_some() || code.is_some() {
                p { class: "banner-detail",
                    if let Some(detail) = &banner.detail {
                        "{detail}"
                    }
                    if let Some(code) = code {
                        code { class: code_class(banner.detail.is_some()), "{code}" }
                    }
                }
            }
            if let Some(device_code) = &banner.device_code {
                p { class: "device-code",
                    "{device_code.before}"
                    code { class: "selectable", "{device_code.mono}" }
                    "{device_code.after}"
                }
            }
            if let Some((url, label)) = &banner.url {
                p { class: "banner-url",
                    if is_web_url(url) {
                        a { href: "{url}", rel: "noreferrer", "{label}" }
                    } else {
                        span { class: "mono selectable", "{label}" }
                    }
                }
            }
            if let Some(command) = &banner.command {
                p { class: "banner-command",
                    "{command.before}"
                    code { id: command_id, class: "selectable", "{command.mono}" }
                    "{command.after}"
                }
            }
            if let Some(hint) = &banner.hint {
                p { class: "banner-detail selectable", "{hint}" }
            }
            if let Some((title, lines)) = &banner.output {
                div { class: "plugin-output",
                    span { class: "plugin-output-title", "{title}" }
                    pre { class: "mono selectable",
                        for (index , line) in lines.iter().enumerate() {
                            span { key: "{index}", "{line}\n" }
                        }
                    }
                }
            }
        }
    }
}

/// The class of the code of a banner: on the line of what to do (`beside`), or alone on it.
pub(super) fn code_class(beside: bool) -> &'static str {
    if beside {
        "banner-code"
    } else {
        "banner-code alone"
    }
}

/// One button of the banner.
fn banner_button(
    view: &View,
    button: &BannerButton,
    index: usize,
    command: Option<&str>,
) -> Element {
    let class = if index == 0 && button.enabled {
        "btn primary"
    } else {
        "btn"
    };
    let action = button.action;
    let command = command.map(str::to_string);
    let click_view = view.clone();
    rsx! {
        button {
            key: "{index}",
            class: class,
            r#type: "button",
            disabled: !button.enabled,
            onclick: move |_| on_banner_action(&click_view, action, command.as_deref()),
            "{button.label}"
        }
    }
}

/// What a banner button does. Disabled buttons never get here. `command`: the one the
/// banner shows.
fn on_banner_action(view: &View, action: BannerAction, command: Option<&str>) {
    if action == BannerAction::Retry {
        // A failure on screen means the host took the last approval answer: its next
        // ask shows the dialog again. The frame reconcile forgets the answer too, but
        // this render may show a newer frame than the one it read.
        view.update(|ui| {
            ui.live.answered_approval = None;
            Vec::new()
        });
    }
    if action == BannerAction::CopyCommand {
        if let Some(command) = command {
            copy_command(view, BANNER_COMMAND_ID, command);
        }
        return;
    }
    if action == BannerAction::AddFolder {
        add_folder_dialog(view);
        return;
    }
    if action == BannerAction::ChooseFile {
        choose_file_dialog(view);
        return;
    }
    // "Réessayer", "Annuler" and "Lancer dans un terminal" (no confirmation: the
    // command is the one shown, it runs in a visible terminal and touches no cluster).
    // A stopped host shows in the sidebar foot. The other buttons are disabled: nothing
    // runs, nothing is written (rule L8).
    if let Some(command) = banner_command(action, view.ui.language) {
        let _ = view.app.source.answer(command);
        view.update(|ui| focus_back(ui));
    }
}

/// "Ajouter un dossier…" (the banner of a plugin not found): the folder panel of the
/// system; the folder picked is added off the UI thread ([`add_off_the_ui_thread`]),
/// then a refusal says why ([`show_added_folder`]). Cancelling changes nothing. Nothing
/// runs here and no cluster is touched: the host tries again at once, and a plugin
/// found in the folder asks for its approval before it runs.
fn add_folder_dialog(view: &View) {
    let title = view.catalog().text(keys::ACTION_ADD_FOLDER);
    let view = view.clone();
    spawn(async move {
        let dialog = rfd::AsyncFileDialog::new().set_title(title);
        if let Some(folder) = dialog.pick_folder().await {
            let refused = add_off_the_ui_thread(&view.app.source, folder.path()).await;
            show_added_folder(&view, refused);
        }
    });
}

/// Adds the folder `path` ([`Source::add_plugin_folder`]: checked, remembered in
/// `preferences.toml`, then the host told) on a thread of its own: the window never
/// waits for the disk. Inline only when that thread cannot start.
async fn add_off_the_ui_thread(source: &Source, path: &Path) -> Option<(Code, Params)> {
    let (done, added) = tokio::sync::oneshot::channel();
    let worker = source.clone();
    let folder = path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("kd-ui-plugin-folder".to_string())
        .spawn(move || {
            let _ = done.send(worker.add_plugin_folder(&folder).err());
        });
    if spawned.is_err() {
        return source.add_plugin_folder(path).err();
    }
    // A thread that stopped before its answer changed nothing it could tell.
    added.await.unwrap_or(None)
}

/// The folder `path` picked in the panel of "Ajouter un dossier…", on the calling
/// thread: added ([`Source::add_plugin_folder`]), then shown ([`show_added_folder`]).
/// The panel does the same with the add off the UI thread; tests call this one.
pub fn folder_picked(view: &View, path: &Path) {
    show_added_folder(view, view.app.source.add_plugin_folder(path).err());
}

/// After "Ajouter un dossier…": a folder added shows nothing here (the banner follows
/// the new attempt of the host); a refused one says why in a toast, with its path and
/// what to do (`auth.plugin_folder_invalid`, `auth.plugin_too_many_folders`).
pub fn show_added_folder(view: &View, refused: Option<(Code, Params)>) {
    if let Some((code, params)) = refused {
        super::protected::show_reason(view, code, params);
    }
}

/// "Choisir un fichier…" (the banner of a kubeconfig the host could not read): the
/// panel of "Ouvrir un fichier kubeconfig…" ([`super::picker::kubeconfig_file_dialog`]:
/// the file picked is opened in the app off the UI thread), then the context picker
/// ([`show_chosen_file`]). Cancelling changes nothing. No command goes to the host and
/// no cluster is touched: the context the user then picks starts a new host.
fn choose_file_dialog(view: &View) {
    super::picker::kubeconfig_file_dialog(view, show_chosen_file);
}

/// The file `path` picked in the panel of "Choisir un fichier…", on the calling thread:
/// opened in the app ([`Source::add_kubeconfig_file`]: read alone, remembered in
/// `preferences.toml`), then the picker ([`show_chosen_file`]). The panel does the same
/// with the add off the UI thread; tests call this one.
pub fn file_chosen(view: &View, path: &Path) {
    let refused = view.app.source.add_kubeconfig_file(path).err();
    show_chosen_file(view, path, refused);
}

/// After "Choisir un fichier…": the context picker opens (Escape closes it: the banner
/// comes back), its highlight on the first context the file `path` adds, else where the
/// context switcher puts it; a refused file shows its line under the box (its code and
/// path, never its text), as after "Ouvrir un fichier kubeconfig…".
pub fn show_chosen_file(view: &View, path: &Path, refused: Option<(Code, Params)>) {
    // The list as read again with the file: the frame of the click is older.
    let frame = view.app.source.frame();
    let highlighted = refused
        .is_none()
        .then(|| first_context_of(&frame.kubeconfig, path))
        .flatten()
        .or_else(|| default_highlight(&frame.contexts));
    view.update(move |ui| {
        let effects = open_picker(ui, highlighted);
        ui.picker.file_error = refused;
        effects
    });
}

/// The access lines of `table` (rights, namespace cap, unreadable type) for the kinds
/// it reads ([`crate::live::access_kinds`]).
pub fn access(view: &View, table: TableId) -> Element {
    let lines = access_lines(view.catalog(), &view.frame, access_kinds(table));
    if lines.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "access", role: "status",
            for (index , line) in lines.iter().enumerate() {
                {access_line(view, line, index)}
            }
        }
    }
}

/// One access line: "Vue limitée à 3 namespaces (droits)", the refusal, the
/// `kubectl auth can-i` command to copy and "à demander à un admin"; or the cap line
/// with "Choisir…", which opens the popover of the namespace token.
fn access_line(view: &View, line: &AccessLine, index: usize) -> Element {
    let id = access_command_id(index);
    let class = if line.unreadable {
        "access-line unreadable"
    } else {
        "access-line"
    };
    let copy_label = view.catalog().text(keys::ACTION_COPY_COMMAND);
    let command = line.command.as_deref();
    let copied = command.and_then(|command| copied_text(view, &id, command));
    let click_view = view.clone();
    let click_id = id.clone();
    let click_text = command.unwrap_or_default().to_string();
    let choose_view = view.clone();
    rsx! {
        div { key: "{index}", class: class,
            b { "{line.text}" }
            if let Some(detail) = &line.detail {
                span { "{detail}" }
            }
            if let Some(command) = &line.command {
                code { id: "{id}", class: "selectable", "{command}" }
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| copy_command(&click_view, &click_id, &click_text),
                    "{copy_label}"
                }
            }
            if let Some(note) = &line.note {
                span { class: "note", "{note}" }
            }
            if let Some(choose) = &line.choose {
                button {
                    class: "btn small",
                    r#type: "button",
                    onclick: move |_| choose_view.update(crate::lists::open_namespace_menu),
                    "{choose}"
                }
            }
            if let Some(copied) = copied {
                span { class: "copied", role: "status", "{copied}" }
            }
        }
    }
}

/// "Copié dans le presse-papiers" next to the `text` of the element `id`, once copied
/// ([`note_copied`]).
pub(super) fn copied_text(view: &View, id: &str, text: &str) -> Option<String> {
    let copied = view.ui.live.copied.as_ref()?;
    (copied.id == id && copied.text == text).then(|| view.catalog().text(keys::TOAST_COPIED))
}

/// Copies the text of the element `id` on every system ([`copy_element`]), then says so next to
/// the button. `text`: what it shows.
pub(super) fn copy_command(view: &View, id: &str, text: &str) {
    let (shown, text) = (id.to_string(), text.to_string());
    copy_element(view, id, move |view| note_copied(view, &shown, &text));
}

/// The command that checks a right, in the element `id`, "Copy the command", then the note that
/// it was copied.
pub(super) fn can_i(view: &View, id: &str, command: String) -> Element {
    let copy_label = view.catalog().text(keys::ACTION_COPY_COMMAND);
    let copied = copied_text(view, id, &command);
    let click_view = view.clone();
    let (click_id, text) = (id.to_string(), command.clone());
    rsx! {
        // One piece of the line, which wraps. The note stays out of it: it comes after the
        // click, and would send the button to the next line under the pointer.
        span { class: "can-i",
            code { id: "{id}", class: "mono selectable", "{command}" }
            button {
                class: "btn small",
                r#type: "button",
                onclick: move |_| copy_command(&click_view, &click_id, &text),
                "{copy_label}"
            }
        }
        if let Some(copied) = copied {
            span { class: "copied", role: "status", "{copied}" }
        }
    }
}

/// Puts `text` in the clipboard, then does `done`, which says so; a copy that fails says that
/// instead ([`copied_or_not`]). macOS takes the text from Rust; elsewhere the webview copies
/// it from the element `id` ([`copy_element`]), which holds it.
pub(super) fn copy_text(view: &View, id: &str, text: &str, done: impl FnOnce(&View) + 'static) {
    if clipboard::COPIES_IN_WEBVIEW {
        copy_element(view, id, done);
    } else {
        copied_or_not(view, clipboard::copy_text(text), done);
    }
}

/// What follows a copy: `done` once the clipboard has the text, else a toast.
pub(super) fn copied_or_not(view: &View, copied: bool, done: impl FnOnce(&View)) {
    if copied {
        done(view);
    } else {
        say_of_copy(view, Toast::CopyFailed);
    }
}

/// "Copié dans le presse-papiers" in a toast: for a copy whose button has no note of its own.
pub(super) fn say_copied(view: &View) {
    say_of_copy(view, Toast::TextCopied);
}

fn say_of_copy(view: &View, toast: Toast) {
    let mut data = view.host_data;
    data.with_mut(|data| data.protected.copy_said(toast));
}

/// The `text` of the element `id` is in the clipboard: its button says so
/// ([`crate::state::CopiedText`]).
pub(super) fn note_copied(view: &View, id: &str, text: &str) {
    let copied = CopiedText {
        id: id.to_string(),
        text: text.to_string(),
    };
    view.update(|ui| {
        ui.live.copied = Some(copied);
        Vec::new()
    });
}

/// Copies the text of the element `id` inside the webview, then does `done` once the webview
/// says that it has it ([`copied_or_not`]): selects its content, then `execCommand('copy')`.
/// `id` is one of the UI's own fixed ids: only the id goes into the script, never the text (it
/// may come from the cluster), and only "true" comes back. The element must be laid out (not
/// `display: none`) and selectable: a copy of nothing would empty the clipboard.
pub(super) fn copy_element(view: &View, id: &str, done: impl FnOnce(&View) + 'static) {
    let script = format!(
        "(function () {{\
           const element = document.getElementById({id:?});\
           if (!element) {{ return false; }}\
           const range = document.createRange();\
           range.selectNodeContents(element);\
           const selection = window.getSelection();\
           selection.removeAllRanges();\
           selection.addRange(range);\
           let copied = false;\
           try {{\
             copied = selection.toString() !== '' && document.execCommand('copy');\
           }} catch (error) {{}}\
           selection.removeAllRanges();\
           return copied;\
         }})();"
    );
    let (answer, mut answered) = unbounded_channel();
    // At once: the element may leave the page with the next drawing. A test has no window.
    if let Some(window) = try_consume_context::<DesktopContext>() {
        let _ = window
            .webview
            .evaluate_script_with_callback(&script, move |said| {
                let _ = answer.send(said == "true");
            });
    }
    let view = view.clone();
    // Not of the component that asks: a menu closes as it copies.
    dioxus::core::spawn_forever(async move {
        let copied = answered.recv().await == Some(true);
        copied_or_not(&view, copied, done);
    });
}

/// Only `http(s)` links are drawn as links (Dioxus opens them in the system browser).
pub(super) fn is_web_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use dioxus::dioxus_core::ScopeId;
    use kd_api::codes::param;
    use kd_api::connection::{ConnectionFailure, ConnectionState};
    use kd_api::view::NamespaceFilter;
    use kd_api::{Command, ConnectionCommand};
    use kd_catalog::Catalog;

    use super::*;
    use crate::source::{Fixture, HostData};
    use crate::state::{Screen, UiState};
    use crate::ui::{App, AppContext, Handles, WashTracker};

    /// The screen 2 fixture, its plugin `kubelogin` not found.
    fn missing_plugin() -> Fixture {
        let mut fixture = crate::fixture::screen_two();
        let params = Params::from([(param::PLUGIN.to_string(), "kubelogin".to_string())]);
        fixture.status.connection.state = ConnectionState::Failed {
            failure: ConnectionFailure::new(Code::AuthPluginNotFound, params),
        };
        fixture
    }

    /// A window whose banner has the command that signs `profile` in again.
    fn signed_out(profile: &str) -> AppContext {
        let mut fixture = crate::fixture::screen_two();
        let mut failure = ConnectionFailure::new(Code::AuthPluginTimeout, Params::new());
        failure.relogin_command = Some(format!("aws sso login --profile {profile}"));
        fixture.status.connection.state = ConnectionState::Failed { failure };
        AppContext {
            source: Source::fixture(fixture),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState::default(),
            downloads: None,
        }
    }

    /// The page, with plain spaces and apostrophes.
    fn page(dom: &VirtualDom) -> String {
        dioxus_ssr::render(dom)
            .replace('\u{a0}', " ")
            .replace("&#39;", "'")
    }

    /// Acts on the window as its handlers do (with the view of this moment), then
    /// renders it again in place and returns the page.
    fn act(dom: &mut VirtualDom, app: &AppContext, action: impl FnOnce(&View)) -> String {
        let state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        let data: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
        dom.in_scope(ScopeId::APP, || {
            let view = View {
                frame: app.source.frame(),
                ui: state.peek().clone(),
                data: data.peek().clone(),
                host_data: data,
                app: app.clone(),
                state,
                handles: Handles::new(),
                wash: Rc::new(RefCell::new(WashTracker::default())),
            };
            action(&view);
        });
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
        page(dom)
    }

    /// The connection commands the fixture recorded.
    fn answers(source: &Source) -> Vec<ConnectionCommand> {
        let Source::Fixture(fixture) = source else {
            panic!("a fixture source");
        };
        fixture
            .sent_commands()
            .into_iter()
            .filter_map(|(_, command)| match command {
                Command::Connection { request } => Some(request),
                _ => None,
            })
            .collect()
    }

    /// The UI state of the window.
    fn ui_of(dom: &VirtualDom) -> UiState {
        let state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        state.peek().clone()
    }

    /// The button `label` of the page, if drawn.
    fn button<'a>(html: &'a str, label: &str) -> Option<&'a str> {
        html.split("<button")
            .find(|button| button.contains(&format!(">{label}<")))
    }

    /// "Choisir un fichier…" over a live host that found no kubeconfig at all (nothing
    /// is read, no plugin runs, no request is made): the file picked is opened in the
    /// app and the picker opens on its first context, which is not drawn open and which
    /// a pick opens even though it is the context of the failure; the file can be
    /// forgotten; a refused file shows its line under the box; Escape gives the banner
    /// back.
    #[test]
    fn a_chosen_file_opens_the_picker_on_its_contexts_and_a_refused_one_says_why() {
        let dir = tempfile::tempdir().expect("temp folder");
        let root = dir.path();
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
        config.context = Some("extra-dev".to_string());
        let source =
            Source::start(kd_shell::HostChoice::Live(Box::new(config))).expect("the live host");
        let not_found = |status: &kd_shell::HostStatus| {
            matches!(
                &status.connection.state,
                ConnectionState::Failed { failure } if failure.code == Code::AuthKubeconfigNotFound
            )
        };
        assert!(source.wait_for(std::time::Duration::from_secs(30), not_found));
        let app = AppContext {
            source: source.clone(),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState::default(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(app.clone());
        dom.rebuild_in_place();
        let html = page(&dom);
        let choose = button(&html, "Choisir un fichier…").expect("the button");
        assert!(!choose.contains("disabled"), "{choose}");

        let extra = root.join("extra.yaml");
        std::fs::write(
            &extra,
            "apiVersion: v1\nkind: Config\nclusters:\n  - name: extra\n    cluster:\n      server: https://extra.k8s.test:6443\ncontexts:\n  - name: extra-dev\n    context:\n      cluster: extra\n      user: u\n  - name: extra-qa\n    context:\n      cluster: extra\n      user: u\nusers:\n  - name: u\n    user:\n      token: kd-witness-extra-token\n",
        )
        .expect("write");
        let html = act(&mut dom, &app, |view| file_chosen(view, &extra));
        let ui = ui_of(&dom);
        assert!(ui.picker.open && !ui.picker.pinned);
        assert_eq!(ui.picker.highlighted.as_deref(), Some("extra-dev"));
        // The rows of the list (the sidebar before them names the context too).
        let row = html
            .split("class=\"wrow")
            .skip(1)
            .find(|row| row.contains(">extra-dev<"))
            .expect("the row of the file");
        // The host never opened `extra-dev`: no "open" class, chip or line.
        assert!(row.starts_with(" on\""), "{row}");
        assert!(
            !row.contains(">ouvert<") && !row.contains("aujourd'hui"),
            "{row}"
        );
        assert!(html.contains("Rien n'est contacté avant votre choix."));
        assert!(!html.contains("extra-dev est ouvert"));
        assert!(html.contains(">extra-qa<") && html.contains("extra.yaml"));
        assert!(!html.contains("wfile-error") && !html.contains("kd-witness"));
        let files = html
            .split("class=\"wfiles\"")
            .nth(1)
            .expect("the files box");
        let files = &files[..files.find("</section>").expect("its end")];
        assert!(
            files.contains("class=\"wforget\"") && !files.contains("disabled"),
            "{files}"
        );
        // Enter on its row opens it (a new host), and its file can be forgotten.
        let frame = source.frame();
        let unread = frame.kubeconfig_unread();
        let rows = crate::picker::rows(&frame.contexts, "", unread);
        let keys = crate::picker::row_keys(&frame.contexts, &rows, unread);
        let dev = keys
            .iter()
            .find(|key| key.name == "extra-dev")
            .expect("its key");
        assert!(!dev.open);
        assert_eq!(
            crate::picker::pick(&mut ui_of(&dom), Some(dev)),
            vec![crate::keys::Effect::PickContext("extra-dev".to_string())]
        );
        let files = crate::picker::file_keys(&frame.kubeconfig, &frame.contexts, unread);
        assert!(files.iter().all(|file| file.forgettable), "{files:?}");

        let missing = root.join("missing.yaml");
        let html = act(&mut dom, &app, |view| file_chosen(view, &missing));
        assert!(ui_of(&dom).picker.open);
        let error = html
            .split("class=\"wfile-error\"")
            .nth(1)
            .expect("the refusal under the box");
        assert!(error.contains("missing.yaml"), "{error}");
        assert!(!html.contains("kd-witness"));

        let html = act(&mut dom, &app, |view| {
            view.update(crate::keys::close_picker)
        });
        assert!(!ui_of(&dom).picker.open);
        assert!(button(&html, "Choisir un fichier…").is_some());

        source.forget_kubeconfig_file(&extra);
        let frame = source.frame();
        assert!(frame.kubeconfig.added.is_empty());
        assert!(frame.contexts.is_empty());
    }

    /// "Choisir un fichier…" on the default kubeconfig, created since the host found
    /// none: a launch source is refused as listed already, but the list is read again,
    /// so the picker lists its contexts and the line under the box is true.
    #[test]
    fn a_default_kubeconfig_created_since_the_launch_is_listed_once_chosen() {
        let dir = tempfile::tempdir().expect("temp folder");
        let root = dir.path();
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
        let home = root.join("home");
        config.home = Some(home.clone());
        config.context = Some("dev".to_string());
        let source =
            Source::start(kd_shell::HostChoice::Live(Box::new(config))).expect("the live host");
        let not_found = |status: &kd_shell::HostStatus| {
            matches!(
                &status.connection.state,
                ConnectionState::Failed { failure } if failure.code == Code::AuthKubeconfigNotFound
            )
        };
        assert!(source.wait_for(std::time::Duration::from_secs(30), not_found));
        assert!(source.frame().contexts.is_empty());
        let app = AppContext {
            source: source.clone(),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState::default(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(app.clone());
        dom.rebuild_in_place();

        let default = home.join(".kube").join("config");
        std::fs::create_dir_all(home.join(".kube")).expect("folder");
        std::fs::write(
            &default,
            "apiVersion: v1\nkind: Config\nclusters:\n  - name: dev\n    cluster:\n      server: https://dev.k8s.test:6443\ncontexts:\n  - name: dev\n    context:\n      cluster: dev\n      user: u\nusers:\n  - name: u\n    user:\n      token: kd-witness-dev-token\n",
        )
        .expect("write");
        let html = act(&mut dom, &app, |view| file_chosen(view, &default));
        let ui = ui_of(&dom);
        assert!(ui.picker.open);
        assert_eq!(
            ui.picker.file_error.as_ref().map(|(code, _)| *code),
            Some(Code::AuthKubeconfigNoNewContexts)
        );
        assert_eq!(ui.picker.highlighted.as_deref(), Some("dev"));
        let frame = source.frame();
        let names: Vec<&str> = frame
            .contexts
            .iter()
            .map(|context| context.name.as_str())
            .collect();
        assert_eq!(names, ["dev"]);
        assert!(frame.kubeconfig.added.is_empty());
        assert!(
            html.contains(">dev<") && html.contains("wfile-error"),
            "{html}"
        );
        assert!(!html.contains("kd-witness"));
    }

    /// "Choisir un fichier…" sends nothing to the host, for a file opened or refused:
    /// the context picked afterwards starts a new host.
    #[test]
    fn a_chosen_file_sends_nothing_to_the_host() {
        let mut fixture = crate::fixture::screen_two();
        fixture.status.connection.state = ConnectionState::Failed {
            failure: ConnectionFailure::new(Code::AuthKubeconfigNotFound, Params::new()),
        };
        let source = Source::fixture(fixture);
        let app = AppContext {
            source: source.clone(),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState::default(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(app.clone());
        dom.rebuild_in_place();
        let path = Path::new("/nonexistent/extra.yaml");
        let Source::Fixture(recorded) = &source else {
            panic!("a fixture source");
        };
        let _ = act(&mut dom, &app, |view| file_chosen(view, path));
        assert!(ui_of(&dom).picker.open);
        assert_eq!(answers(&source), Vec::<ConnectionCommand>::new());
        assert!(recorded.switched_contexts().is_empty());
        // The refused branch, which a fixture never reaches through the add.
        let _ = act(&mut dom, &app, |view| {
            show_chosen_file(
                view,
                path,
                Some((Code::AuthKubeconfigInvalid, Params::new())),
            );
        });
        assert!(ui_of(&dom).picker.open);
        assert_eq!(answers(&source), Vec::<ConnectionCommand>::new());
        assert!(recorded.switched_contexts().is_empty());
    }

    /// A pick of the context of a kubeconfig failure starts a new host; the same pick
    /// while that context is open only closes the picker.
    #[test]
    fn a_pick_after_a_kubeconfig_failure_opens_the_context_again() {
        let picked = |failure: Option<Code>| {
            let mut fixture = crate::fixture::screen_two();
            if let Some(code) = failure {
                fixture.status.connection.state = ConnectionState::Failed {
                    failure: ConnectionFailure::new(code, Params::new()),
                };
            }
            let current = fixture
                .contexts
                .iter()
                .find(|context| context.current)
                .expect("a current context")
                .name
                .clone();
            let source = Source::fixture(fixture);
            let app = AppContext {
                source: source.clone(),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial: UiState::default(),
                downloads: None,
            };
            let mut dom = VirtualDom::new(App).with_root_context(app.clone());
            dom.rebuild_in_place();
            let _ = act(&mut dom, &app, |view| {
                crate::ui::pick_context(view, &current);
            });
            let Source::Fixture(fixture) = &source else {
                panic!("a fixture source");
            };
            (current, fixture.switched_contexts())
        };
        let (current, switched) = picked(Some(Code::AuthKubeconfigInvalid));
        assert_eq!(switched, vec![current]);
        assert_eq!(picked(None).1, Vec::<String>::new());
        assert_eq!(
            picked(Some(Code::AuthPluginNotFound)).1,
            Vec::<String>::new()
        );
    }

    /// A click on "Lancer dans un terminal" (through the handler of the button) sends
    /// the language of the window and nothing else: the host builds the command again.
    /// German, so that a language written in the code fails.
    #[test]
    fn the_terminal_button_sends_the_language_of_the_window_only() {
        let mut fixture = crate::fixture::screen_two();
        let mut failure = ConnectionFailure::new(Code::AuthPluginTimeout, Params::new());
        failure.relogin_command = Some("aws sso login --profile dev".to_string());
        failure.login_in_terminal = true;
        fixture.status.connection.state = ConnectionState::Failed { failure };
        let source = Source::fixture(fixture);
        let app = AppContext {
            source: source.clone(),
            catalog: Catalog::french_utc().with_locale(kd_catalog::Locale::De),
            preferences: None,
            initial: UiState::default(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(app.clone());
        dom.rebuild_in_place();
        let _ = act(&mut dom, &app, |view| {
            on_banner_action(view, BannerAction::RunInTerminal, None);
        });
        assert_eq!(
            answers(&source),
            vec![ConnectionCommand::RunLoginInTerminal {
                language: "de".to_string()
            }]
        );
    }

    /// "Ajouter un dossier…" is enabled for a plugin not found; the folder picked goes to
    /// the host as its path only; a path that is not a folder sends nothing and says why.
    #[test]
    fn a_folder_picked_goes_to_the_host_and_a_refused_one_says_why() {
        let source = Source::fixture(missing_plugin());
        let app = AppContext {
            source: source.clone(),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState::default(),
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(app.clone());
        dom.rebuild_in_place();
        let html = page(&dom);
        let button = html
            .split("<button")
            .find(|button| button.contains(">Ajouter un dossier…<"))
            .expect("the button");
        assert!(!button.contains("disabled"), "{button}");
        // The click itself opens the system panel and sends nothing.
        assert_eq!(
            banner_command(BannerAction::AddFolder, app.catalog.locale()),
            None
        );

        let dir = tempfile::tempdir().expect("temp folder");
        let html = act(&mut dom, &app, |view| folder_picked(view, dir.path()));
        assert_eq!(
            answers(&source),
            vec![ConnectionCommand::AddPluginFolder {
                path: dir.path().display().to_string()
            }]
        );
        assert!(
            !html.contains("class=\"toast on-slab\""),
            "a folder added says nothing"
        );

        let file = dir.path().join("kubelogin");
        std::fs::write(&file, "not a folder").expect("file");
        let html = act(&mut dom, &app, |view| folder_picked(view, &file));
        assert_eq!(answers(&source).len(), 1, "a refused folder sends nothing");
        let toast = html
            .split("class=\"toast on-slab\"")
            .nth(1)
            .expect("the refusal says why");
        assert!(
            toast.contains("non ajouté : ce n'est pas un dossier existant"),
            "{toast}"
        );
        assert!(toast.contains(&format!("{}", file.display())), "{toast}");
        assert!(toast.contains("Choisir un autre dossier"), "{toast}");
    }

    /// "Copié" is about the command that was copied: another one in its place is not in
    /// the clipboard.
    #[test]
    fn another_command_in_the_same_place_is_not_said_copied() {
        let note = ">Copié dans le presse-papiers<";
        let dev = signed_out("dev");
        let mut dom = VirtualDom::new(App).with_root_context(dev.clone());
        dom.rebuild_in_place();
        assert!(!page(&dom).contains(note));
        let html = act(&mut dom, &dev, |view| {
            note_copied(view, BANNER_COMMAND_ID, "aws sso login --profile dev");
        });
        assert!(
            html.contains("--profile dev") && html.contains(note),
            "{html}"
        );
        let other = AppContext {
            initial: ui_of(&dom),
            ..signed_out("qa")
        };
        let mut dom = VirtualDom::new(App).with_root_context(other);
        dom.rebuild_in_place();
        let html = page(&dom);
        assert!(html.contains("--profile qa"), "{html}");
        assert!(!html.contains(note), "{html}");
    }

    /// Nothing is said to be copied before the clipboard has it: here no webview copies.
    #[test]
    fn a_copy_that_failed_says_so() {
        let app = signed_out("dev");
        let mut dom = VirtualDom::new(App).with_root_context(app.clone());
        dom.rebuild_in_place();
        let _ = act(&mut dom, &app, |view| {
            copy_command(view, BANNER_COMMAND_ID, "aws sso login --profile dev");
        });
        let html = act(&mut dom, &app, |_| {});
        assert!(!html.contains(">Copié dans le presse-papiers<"), "{html}");
        assert!(html.contains("Rien n'a été copié"), "{html}");
    }

    /// The tab shown draws a note next to the button that copies its chain, or none: then a
    /// toast says it. One of them, never both.
    #[test]
    fn what_a_page_copied_is_said_once() {
        use crate::fixture;
        use kd_api::chain::NodeRole;
        use kd_api::detail::DetailTab;

        let said = "Copié dans le presse-papiers";
        let toast = format!("class=\"toast on-slab\" role=\"status\">{said}<");
        for (tab, has_cause, copy, in_a_toast) in [
            (DetailTab::Overview, true, Copy::Chain, false),
            (DetailTab::Why, true, Copy::Chain, false),
            (DetailTab::Overview, false, Copy::Chain, true),
            (DetailTab::Events, true, Copy::Chain, true),
            (DetailTab::Overview, true, Copy::Name, true),
            (DetailTab::Overview, false, Copy::Name, true),
            (DetailTab::Why, true, Copy::Name, true),
            (DetailTab::Yaml, false, Copy::Name, true),
        ] {
            let mut chain = fixture::s1_pod_chain();
            let mut detail = fixture::pod_detail();
            detail.key = chain.start.clone();
            let mut initial = fixture::pod_chain_ui(&chain.start);
            initial.detail.as_mut().expect("a detail").tab = tab;
            if !has_cause {
                chain.nodes.retain(|node| node.role != NodeRole::Cause);
            }
            let mut shown = fixture::detail_fixture(detail);
            shown.data.chain = Some(Box::new(chain));
            let app = AppContext {
                source: Source::fixture(shown),
                initial,
                ..signed_out("dev")
            };
            let mut dom = VirtualDom::new(App).with_root_context(app.clone());
            dom.rebuild_in_place();
            assert!(!page(&dom).contains(said), "{tab:?}: nothing was copied");
            let html = act(&mut dom, &app, |view| match copy {
                Copy::Name => say_copied(view),
                Copy::Chain => super::super::detail::say_chain_copied(view),
            });
            let case = format!("{copy:?} on {tab:?}, with a cause: {has_cause}");
            assert_eq!(html.matches(said).count(), 1, "{case}");
            assert_eq!(html.contains(&toast), in_a_toast, "{case}");
        }
    }

    /// What was copied, for a page to say.
    #[derive(Debug, Clone, Copy)]
    enum Copy {
        Name,
        Chain,
    }

    /// A copy that works says so. Only the terminal copies without a word, as every other.
    #[test]
    fn no_copy_is_silent() {
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let mut folders = vec![sources];
        let mut silent = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).expect("the sources") {
                let path = entry.expect("a file").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("a source");
                let calls = source.match_indices("banner::copy_");
                silent.extend(calls.filter_map(|(at, _)| {
                    let call = source[at..].lines().next()?;
                    let is_silent = call.contains("|_| {})");
                    is_silent.then(|| {
                        (
                            path.file_stem().expect("a name").to_owned(),
                            call.to_string(),
                        )
                    })
                }));
            }
        }
        let of: Vec<_> = silent.iter().map(|(file, _)| file.as_os_str()).collect();
        assert_eq!(of, ["shell_panel"], "{silent:?}");
    }

    /// The text of an element out of sight that is copied is selectable and keeps its lines: the
    /// clipboard takes nothing from one that is not.
    #[test]
    fn what_the_webview_copies_can_be_selected() {
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let mut folders = vec![sources];
        let mut copied = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).expect("the sources") {
                let path = entry.expect("a file").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("a source");
                for (at, hidden) in source.match_indices("\"aria-hidden\": \"true\",") {
                    let before = &source[..at];
                    let open = before.rfind("{ ").max(before.rfind("{\n")).unwrap_or(0);
                    let element = &source[open..at];
                    let text = source[at + hidden.len()..].trim_start().starts_with("\"{");
                    if !text || !element.contains("id: ") {
                        continue;
                    }
                    copied += 1;
                    assert!(
                        element.contains("class: \"copy-source selectable\""),
                        "{}: {element}",
                        path.display()
                    );
                }
            }
        }
        assert!(copied >= 9, "{copied}");
    }

    /// The note of a page copied in Markdown goes away with what changes the page.
    #[test]
    fn what_changes_the_page_clears_the_note_of_its_markdown() {
        use crate::compare::{Pick, cancel, pick, toggle_group, toggle_menu};
        use kd_api::compare::{CompareGroup, Side};
        type Change = fn(&mut UiState);
        let changes: [(&str, Change); 9] = [
            ("another screen", |ui| ui.show_screen(Screen::Scans)),
            ("other namespaces", |ui| {
                crate::lists::set_namespace(ui, NamespaceFilter::one("shop"));
            }),
            ("another side", |ui| {
                toggle_menu(ui, Side::Right);
                pick(ui, Pick::Namespace("shop".to_string()), None);
            }),
            ("the other cluster given up", |ui| {
                cancel(ui);
            }),
            ("a group hidden", |ui| {
                toggle_group(ui, CompareGroup::Replicas);
            }),
            ("another version", |ui| {
                crate::upgrade::set_target(ui, kd_api::upgrade::Minor(34));
            }),
            ("another tab of the upgrade", |ui| {
                crate::upgrade::set_tab(ui, crate::upgrade::UpgradeTab::Drain);
            }),
            ("another tab of a detail", |ui| {
                use kd_api::{Kind, ObjectKey, detail::DetailTab};
                let copied = ui.live.copied.take();
                let pod = ObjectKey::namespaced(Kind::Pod, "shop", "api-0");
                crate::keys::open_detail(ui, TableId::Pods, pod, DetailTab::Overview);
                ui.live.copied = copied;
                crate::keys::select_tab(ui, TableId::Pods, DetailTab::Events);
            }),
            ("another tab of the rights", |ui| {
                crate::access::set_tab(ui, crate::access::AccessTab::Account);
            }),
        ];
        for (what, change) in changes {
            let mut ui = UiState::default();
            ui.live.copied = Some(CopiedText {
                id: "markdown".to_string(),
                text: String::new(),
            });
            change(&mut ui);
            assert_eq!(ui.live.copied, None, "{what}");
        }
    }

    /// The note of a page copied in Markdown is about what was read then: another reading, or
    /// more of the same one, is not in the clipboard.
    #[test]
    fn a_page_read_again_is_not_said_copied() {
        use crate::fixture::{compare, compliance, scans, upgrade};
        use crate::ui;
        type Page = (&'static str, Fixture, UiState, fn(&View), fn(&mut HostData));
        let on_scans = || (scans::scans_fixture(scans::report()), scans::scans_ui());
        let on_rules = || {
            let rules = compliance::compliance_fixture(compliance::report());
            (rules, compliance::compliance_ui())
        };
        let on_upgrade = || {
            let report = upgrade::report(upgrade::answer());
            (
                upgrade::upgrade_fixture(Some(report)),
                upgrade::upgrade_ui(),
            )
        };
        let page =
            |name, (fixture, ui), note, change| -> Page { (name, fixture, ui, note, change) };
        let compared = compare::compare_fixture(Some(compare::report()));
        let pages: [Page; 7] = [
            page(
                "the comparison, again",
                (compared, compare::compare_ui()),
                ui::compare::note_copy,
                |data| data.compare.as_mut().expect("its report").read_at = Some(1),
            ),
            page(
                "the images, again",
                on_scans(),
                ui::scans::note_copy,
                |data| data.scans.as_mut().expect("its report").read_at = Some(1),
            ),
            page(
                "one more whole report of an image",
                on_scans(),
                ui::scans::note_copy,
                |data| data.scans.as_mut().expect("its report").images_read.read += 1,
            ),
            page(
                "the rules, again",
                on_rules(),
                ui::compliance::note_copy,
                |data| data.compliance.as_mut().expect("its report").read_at = Some(1),
            ),
            page(
                "one more whole report of a rule",
                on_rules(),
                ui::compliance::note_copy,
                |data| {
                    let report = data.compliance.as_mut().expect("its report");
                    report.reports_read.read += 1;
                },
            ),
            page(
                "the upgrade, again",
                on_upgrade(),
                ui::upgrade::note_copy,
                |data| data.upgrade.as_mut().expect("its report").read_at = Some(1),
            ),
            page(
                "the manifests of the releases",
                on_upgrade(),
                ui::upgrade::note_copy,
                |data| {
                    let report = data.upgrade.as_mut().expect("its report");
                    report.answer = Some(upgrade::manifests_answer());
                },
            ),
        ];
        let said = ">Copié dans le presse-papiers<";
        for (what, fixture, initial, note, change) in pages {
            let app = AppContext {
                source: Source::fixture(fixture),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial,
                downloads: None,
            };
            let mut dom = VirtualDom::new(App).with_root_context(app.clone());
            dom.rebuild_in_place();
            assert!(!self::page(&dom).contains(said), "{what}");
            assert!(act(&mut dom, &app, note).contains(said), "{what}");
            let html = act(&mut dom, &app, |view| {
                let mut data = view.host_data;
                data.with_mut(change);
            });
            assert!(!html.contains(said), "{what}");
        }
    }
}
