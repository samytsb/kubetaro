//! The foot of the sidebar: the entry of the assistant panel, the connection
//! and the identity, the language button and the "⋯" menu; between the entry and the
//! connection, the last notice of the host and the one of a newer version
//! ([`super::new_version`]), when there is one. A notice about a watch goes once its list is
//! live again.
//!
//! - The assistant entry: its icon, "Assistant" and its ⌘J keycap. A click opens
//!   the assistant panel, or closes it; it looks selected while the panel is open. The
//!   keyboard reaches it with ⌘J (not a stop of the sidebar cursor).
//! - Connection (rule L3): "Connected" with a green dot, the identity on the line under
//!   it (the confirmed user, an AWS ARN cut to its resource, or "identité non
//!   confirmée"); while the host starts, connects or waits for a login, its state
//!   sentence with a sync icon and "Annuler" on the line under it; after a failure,
//!   offline or stopped, its sentence with a red or grey dot. A line too long for the
//!   foot ends with an ellipsis; the whole of it is in the tooltip. The context itself
//!   is the switcher's, at the top of the sidebar.
//! - The language button: its icon (the code of the language is its accessible name);
//!   its listbox of the five languages opens upward ([`crate::language`]). It is
//!   locked while a protected action is under way, and stays usable over the dialogs.
//! - "⋯": a small menu with "Réglages de l'assistant…" (its settings dialog,
//!   [`super::assistant_settings`]), "Historique Prometheus…"
//!   ([`super::prometheus_setting`]) and "Rapport de diagnostic…", which opens the
//!   preview of the report ([`super::diagnostic`]), then the switch of the notifications
//!   where the system has them ([`super::notify`]) and the one of the newer versions
//!   ([`super::new_version`]); ↑ and ↓ move between them.
//!
//! In the rail (O9) each of them is an icon, one under the other: the mark of the
//! connection keeps its sentence and the identity in its tooltip, the notice too, and
//! "Annuler" is a button of its own under the mark. Nothing that asks for an answer goes
//! away with the words.
//!
//! Before the first pick (no context open, frame A7): "Non connecté" with a grey dot,
//! the `?` keycap (the shortcuts sheet) and the language button; no "⋯".

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::{Code, ConnectionCommand, Freshness, Params};
use kd_catalog::keys;
use kd_shell::HostStatus;

use super::icons::frame::FrameIcon;
use super::{View, icons};
use crate::keys::{KeyInput, KeyName, focus_back};
use crate::language::{LANGUAGES, button_code, choose, close_menu, opens_menu, toggle_menu};
use crate::live::Indicator;
use crate::shortcuts::Stroke;

/// Whether the notice `code` still says something true: the one of a watch holds until its list
/// is live again or nothing watches it, the one of a clock jump until every list is.
fn still_holds(status: &HostStatus, code: Code, params: &Params) -> bool {
    if code == Code::WatchClockJump {
        return status
            .scopes
            .iter()
            .any(|scope| matches!(scope.freshness, Freshness::PossiblyStale { .. }));
    }
    let Some(kind) = params.get(param::KIND) else {
        return true;
    };
    let namespace = params.get(param::NAMESPACE);
    status.scopes.iter().any(|scope| {
        scope.kind.as_str() == kind.as_str()
            && scope.namespace.as_ref() == namespace
            && !scope.freshness.is_live()
    })
}

/// Drops the notices that are over for good: what they say was true with the status `before`
/// and is not with `now`. A list that is read again later does not bring them back.
pub(super) fn drop_over(notices: &mut Vec<(Code, Params)>, before: &HostStatus, now: &HostStatus) {
    notices.retain(|(code, params)| {
        still_holds(now, *code, params) || !still_holds(before, *code, params)
    });
}

/// The foot.
pub fn render(view: &View) -> Element {
    let inert = super::behind_inert(view);
    let notice = view
        .data
        .notices
        .iter()
        .rev()
        .find(|(code, params)| still_holds(&view.frame.status, *code, params))
        .map(|(code, params)| view.catalog().message(*code, params, view.frame.now));
    rsx! {
        div { class: "foot",
            if !view.frame.no_context() {
                {assistant_entry(view, inert)}
            }
            if let Some(notice) = notice {
                if rail(view) {
                    div { class: "notice", "inert": inert,
                        {FrameIcon::Notice.draw(15)}
                        span { class: "said", "{notice}" }
                    }
                } else {
                    p { class: "notice", "inert": inert, title: "{notice}", "{notice}" }
                }
            }
            if !view.frame.no_context() {
                {super::new_version::notice(view, inert)}
            }
            div { class: "foot-row",
                {connection(view, inert)}
                if view.frame.no_context() {
                    {sheet_button(view, inert)}
                    {language_button(view)}
                } else {
                    {language_button(view)}
                    {more_button(view, inert)}
                }
            }
        }
    }
}

/// Whether the sidebar is a rail of icons now.
fn rail(view: &View) -> bool {
    crate::frame::folded(&view.ui)
}

/// The entry of the assistant panel (⌘J): a click opens it, or closes it. It looks
/// selected while the panel is open.
fn assistant_entry(view: &View, inert: Option<&'static str>) -> Element {
    let label = view.catalog().text(keys::ASSISTANT_TITLE);
    let class = if view.ui.assistant.open {
        "nav assistant active"
    } else {
        "nav assistant"
    };
    let keycap = view.cap(Stroke::Command("J"));
    let click_view = view.clone();
    rsx! {
        div {
            class: class,
            role: "button",
            "aria-expanded": if view.ui.assistant.open { "true" } else { "false" },
            "inert": inert,
            onclick: move |_| click_view.update(crate::assistant::toggle),
            {FrameIcon::Assistant.draw(15)}
            span { class: "nl", "{label}" }
            span { class: "kbd", "{keycap}" }
        }
    }
}

/// What the connection part shows: its mark, its text, the identity and "Annuler".
struct ConnectionLine {
    /// The text after the mark.
    text: String,
    /// The class of the dot; `None` draws the sync icon.
    dot: Option<&'static str>,
    /// The identity once connected, and whether it is a user name (mono).
    identity: Option<(String, bool)>,
    /// "Annuler", when the connection can be cancelled.
    cancel: Option<String>,
}

/// The connection (rule L3).
fn connection_line(view: &View) -> ConnectionLine {
    let catalog = view.catalog();
    if view.frame.no_context() {
        return ConnectionLine {
            text: catalog.text(keys::SIDEBAR_NOT_CONNECTED),
            dot: Some("dot offline"),
            identity: None,
            cancel: None,
        };
    }
    let line = crate::live::status_line(catalog, &view.frame);
    let connected = line.indicator == Indicator::Connected;
    let text = if connected {
        catalog.text(keys::SIDEBAR_CONNECTED)
    } else {
        line.text
    };
    let dot = (line.indicator != Indicator::Progress).then(|| line.indicator.class());
    ConnectionLine {
        text,
        dot,
        identity: line.identity.map(|identity| (identity.text, identity.user)),
        cancel: line.cancel,
    }
}

/// "● Connected" with the identity under it ("alice"), or the state of the connection
/// with "Annuler" under it: each line gets the whole width of the foot. In the rail the
/// lines are the tooltip of the mark, and "Annuler" a cross under it.
fn connection(view: &View, inert: Option<&'static str>) -> Element {
    let line = connection_line(view);
    let title = match &line.identity {
        Some((identity, _)) => format!("{} · {identity}", line.text),
        None => line.text.clone(),
    };
    // The line under the state: the user name (mono) or the identity sentence.
    let identity = line.identity.as_ref().map(|(text, user)| {
        let shown = if *user { short_identity(text) } else { text };
        (shown.to_string(), *user)
    });
    let in_rail = rail(view);
    let cancel_view = view.clone();
    let cancel = move |_| {
        // A stopped host shows in the foot.
        let _ = cancel_view.app.source.answer(ConnectionCommand::Cancel);
        cancel_view.update(|ui| focus_back(ui));
    };
    let (under, beside) = if in_rail {
        (None, line.cancel)
    } else {
        (line.cancel, None)
    };
    rsx! {
        div { class: "conn", "inert": inert, title: (!in_rail).then_some(title),
            match line.dot {
                Some(dot) => rsx! {
                    i { class: dot }
                },
                None => icons::sync(13),
            }
            span { class: "conn-lines",
                span { class: "state", "{line.text}" }
                if let Some((identity, user)) = identity {
                    span { class: if user { "identity mono" } else { "identity" }, "{identity}" }
                }
                if let Some(label) = under {
                    span { class: "conn-act",
                        button {
                            class: "link-btn",
                            r#type: "button",
                            onclick: cancel.clone(),
                            "{label}"
                        }
                    }
                }
            }
        }
        if let Some(label) = beside {
            button {
                class: "conn-cancel",
                r#type: "button",
                "inert": inert,
                title: "{label}",
                "aria-label": "{label}",
                onclick: cancel,
                {FrameIcon::Cancel.draw(15)}
            }
        }
    }
}

/// The `?` keycap before the first pick: it opens the shortcuts sheet, as `?` does.
fn sheet_button(view: &View, inert: Option<&'static str>) -> Element {
    let label = view.catalog().text(keys::SHORTCUTS_TITLE);
    let click_view = view.clone();
    rsx! {
        button {
            class: "kbd sheet-key",
            r#type: "button",
            "inert": inert,
            title: "{label}",
            "aria-label": "{label}",
            onclick: move |_| click_view.update(crate::shortcuts::open_sheet),
            "?"
        }
    }
}

/// The user name as the foot shows it: an AWS ARN (the usual user of an EKS context,
/// `arn:aws:iam::123456789012:role/platform-oncall`) cut to its resource
/// (`role/platform-oncall`), which tells the identities apart; any other name as it is.
/// The tooltip keeps the whole name.
fn short_identity(user: &str) -> &str {
    if !user.starts_with("arn:") {
        return user;
    }
    match user.rsplit_once(':') {
        Some((_, resource)) if !resource.is_empty() => resource,
        _ => user,
    }
}

/// The id of the language listbox (the `aria-controls` of its button); its rows are
/// `<id>-<code>`.
const LANGUAGE_MENU_ID: &str = "kd-language-menu";

/// The language button: its icon; the code of the language shown ("EN") is in its
/// accessible name. It opens the language menu above it.
fn language_button(view: &View) -> Element {
    let label = view.catalog().text(keys::SIDEBAR_LANGUAGE);
    let code = button_code(view.ui.language);
    let open = view.ui.language_menu.open;
    // While a protected action is under way (container chooser, confirmation dialog)
    // the language cannot change: the exec script takes the language of its request.
    let locked = protected_in_progress(view);
    let click_view = view.clone();
    let key_view = view.clone();
    let mut handle = view.handles.language_button;
    rsx! {
        span { class: if open { "lang menu-open" } else { "lang" },
            button {
                class: if open { "lang-btn open" } else { "lang-btn" },
                r#type: "button",
                disabled: locked,
                title: "{label} · {code}",
                "aria-label": "{label}",
                "aria-haspopup": "listbox",
                "aria-expanded": if open { "true" } else { "false" },
                // The listbox exists only while it is open.
                "aria-controls": open.then_some(LANGUAGE_MENU_ID),
                onmounted: move |event| handle.set(Some(event.data())),
                onclick: move |_| click_view.update(toggle_menu),
                onkeydown: move |event: KeyboardEvent| {
                    let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
                    if !key_view.ui.language_menu.open && opens_menu(&input) {
                        // The button opens its menu itself: the window keys do not see
                        // the key (Enter would open the selected row).
                        event.prevent_default();
                        event.stop_propagation();
                        key_view.update(toggle_menu);
                    }
                },
                {FrameIcon::Language.draw(15)}
            }
            if open {
                {language_menu(view, &label)}
            }
        }
    }
}

/// A protected action is under way: an exec waits for its container chooser, the
/// chooser is open, or the confirmation popup of the host is open.
fn protected_in_progress(view: &View) -> bool {
    view.ui.protected.exec_pending.is_some()
        || view.ui.protected.chooser.is_some()
        || view.host_data.read().protected.confirmation.is_some()
}

/// The open language menu: a click catcher over the whole window (a click outside
/// closes the menu), and the listbox of the languages, each under its own name, the
/// current one checked and the keyboard row highlighted. The listbox keeps the focus;
/// the keyboard row is its active descendant.
fn language_menu(view: &View, label: &str) -> Element {
    let cursor = view.ui.language_menu.cursor.min(LANGUAGES.len() - 1);
    let active = format!("{LANGUAGE_MENU_ID}-{}", LANGUAGES[cursor].code());
    let current = view.ui.language;
    let outside_view = view.clone();
    let handles = view.handles;
    rsx! {
        div {
            class: "menu-catcher",
            "aria-hidden": "true",
            onclick: move |_| outside_view.update(close_menu),
        }
        ul {
            id: LANGUAGE_MENU_ID,
            class: "chooser lang-menu on-slab",
            role: "listbox",
            tabindex: "-1",
            "aria-label": "{label}",
            "aria-activedescendant": "{active}",
            onmounted: move |event| {
                super::take_focus(handles, event.data());
            },
            for (index , locale) in LANGUAGES.into_iter().enumerate() {
                li {
                    key: "{locale.code()}",
                    id: "{LANGUAGE_MENU_ID}-{locale.code()}",
                    class: language_row_class(index == cursor, locale == current),
                    role: "option",
                    lang: "{locale.code()}",
                    "aria-selected": if locale == current { "true" } else { "false" },
                    onmouseenter: {
                        let view = view.clone();
                        move |_| {
                            view.update(move |ui| {
                                ui.language_menu.cursor = index;
                                Vec::new()
                            })
                        }
                    },
                    onclick: {
                        let view = view.clone();
                        move |_| view.update(move |ui| choose(ui, locale))
                    },
                    span { class: "check",
                        if locale == current {
                            {icons::check(14)}
                        }
                    }
                    span { class: "name", "{locale.native_name()}" }
                }
            }
        }
    }
}

/// The class of a row of the language menu: the keyboard row is highlighted, the
/// current language is in medium weight.
fn language_row_class(keyboard: bool, current: bool) -> &'static str {
    match (keyboard, current) {
        (true, true) => "option sel current",
        (true, false) => "option sel",
        (false, true) => "option current",
        (false, false) => "option",
    }
}

/// The "⋯" button and its menu: "Créer depuis un YAML…", "Réglages de l'assistant…",
/// "Historique Prometheus…", "Rapport de diagnostic…", the switch of the notifications where
/// the system has them, and the one of the newer versions.
fn more_button(view: &View, inert: Option<&'static str>) -> Element {
    let catalog = view.catalog();
    let label = catalog.text(keys::SIDEBAR_MORE);
    let create = catalog.text(kd_catalog::create::keys::ACTION);
    let diagnostic = catalog.text(keys::SIDEBAR_DIAGNOSTIC);
    let settings = catalog.text(keys::ASSISTANT_SETTINGS_ACTION);
    let open = view.ui.more_menu;
    let toggle_view = view.clone();
    let key_view = view.clone();
    let outside_view = view.clone();
    let create_view = view.clone();
    let open_view = view.clone();
    let settings_view = view.clone();
    let mut handle = view.handles.more_button;
    let mut items = view.handles.more_items;
    let mut index = view.handles.more_index;
    rsx! {
        span { class: if open { "more menu-open" } else { "more" }, "inert": inert,
            button {
                class: if open { "icon-btn more-btn open" } else { "icon-btn more-btn" },
                r#type: "button",
                title: "{label}",
                "aria-label": "{label}",
                "aria-haspopup": "menu",
                "aria-expanded": if open { "true" } else { "false" },
                onmounted: move |event| handle.set(Some(event.data())),
                onclick: move |_| toggle_view.update(toggle_more_menu),
                onkeydown: move |event: KeyboardEvent| {
                    let input = KeyInput::from_dioxus(&event.key(), event.code(), event.modifiers());
                    if !key_view.ui.more_menu && opens_menu(&input) {
                        // The button opens its menu itself (its item takes the focus):
                        // the window keys do not see the key (Enter would open the
                        // selected row).
                        event.prevent_default();
                        event.stop_propagation();
                        key_view.update(toggle_more_menu);
                    }
                },
                {FrameIcon::More.draw(15)}
            }
            if open {
                div {
                    class: "menu-catcher",
                    "aria-hidden": "true",
                    onclick: move |_| outside_view.update(close_more_menu),
                }
                ul { class: "chooser more-menu on-slab", role: "menu", "aria-label": "{label}",
                    li { role: "none",
                        button {
                            class: "option create-open",
                            r#type: "button",
                            role: "menuitem",
                            onmounted: move |event| {
                                let element = event.data();
                                items.write().insert(0, element.clone());
                                index.set(0);
                                spawn(async move {
                                    let _ = element.set_focus(true).await;
                                });
                            },
                            onfocus: move |_| index.set(0),
                            onclick: move |_| {
                                // The text field of the editor takes the focus.
                                create_view
                                    .update(|ui| {
                                        ui.more_menu = false;
                                        crate::create::open(ui)
                                    });
                            },
                            "{create}"
                        }
                    }
                    li { role: "none",
                        button {
                            class: "option assistant-settings-open",
                            r#type: "button",
                            role: "menuitem",
                            onmounted: move |event| {
                                items.write().insert(1, event.data());
                            },
                            onfocus: move |_| index.set(1),
                            onclick: move |_| {
                                // The dialog gives the focus to its first empty field.
                                settings_view
                                    .update(|ui| {
                                        ui.more_menu = false;
                                        vec![crate::keys::Effect::OpenAssistantSettings]
                                    });
                            },
                            "{settings}"
                        }
                    }
                    {super::prometheus_setting::menu_item(view, 2)}
                    li { role: "none",
                        button {
                            class: "option diagnostic-open",
                            r#type: "button",
                            role: "menuitem",
                            onmounted: move |event| {
                                items.write().insert(3, event.data());
                            },
                            onfocus: move |_| index.set(3),
                            onclick: move |_| {
                                open_view
                                    .update(|ui| {
                                        ui.more_menu = false;
                                        Vec::new()
                                    });
                                super::diagnostic::open(&open_view);
                            },
                            "{diagnostic}"
                        }
                    }
                    if let Some(on) = view.ui.notifications {
                        {super::notify::menu_item(view, on)}
                    }
                    if let Some(on) = view.ui.new_version.on {
                        {super::new_version::menu_item(view, on)}
                    }
                }
            }
        }
    }
}

/// Opens the "⋯" menu (the language menu closes), or closes it.
fn toggle_more_menu(ui: &mut crate::state::UiState) -> Vec<crate::keys::Effect> {
    ui.more_menu = !ui.more_menu;
    if ui.more_menu {
        // The picker would hide the dialogs of the menu. Pinned, it is the main panel.
        if !ui.picker.pinned {
            ui.picker = crate::state::PickerState::default();
        }
        ui.language_menu.open = false;
        ui.row_menu = None;
    }
    Vec::new()
}

/// Closes the "⋯" menu; the focus goes back to its button.
fn close_more_menu(ui: &mut crate::state::UiState) -> Vec<crate::keys::Effect> {
    ui.more_menu = false;
    vec![crate::keys::Effect::Focus(
        crate::keys::FocusTarget::MoreButton,
    )]
}

/// The number of items of the "⋯" menu: the switch of the notifications, where the system
/// has them, then the one of the newer versions, end it.
fn more_items(ui: &crate::state::UiState) -> usize {
    super::new_version::more_index(ui) + usize::from(ui.new_version.on.is_some())
}

/// The keys while the "⋯" menu is open; returns whether it was open. Escape or Tab
/// closes it; ↑ and ↓ move between its items; an item takes Enter and Space itself.
pub fn more_menu_key(view: &View, event: &KeyboardEvent, input: &KeyInput) -> bool {
    if !view.state.peek().more_menu {
        return false;
    }
    let items = more_items(&view.state.peek());
    if input.key == KeyName::Escape || input.key == KeyName::Tab {
        event.prevent_default();
        view.update(close_more_menu);
    }
    let step = match input.key {
        KeyName::ArrowDown => Some(1),
        KeyName::ArrowUp => Some(items - 1),
        _ => None,
    };
    if let Some(step) = step {
        event.prevent_default();
        let mut index = view.handles.more_index;
        let next = (*index.peek() + step) % items;
        index.set(next);
        if let Some(item) = view.handles.more_items.read().get(&next).cloned() {
            spawn(async move {
                let _ = item.set_focus(true).await;
            });
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use dioxus::dioxus_core::ScopeId;
    use dioxus::prelude::*;
    use kd_catalog::{Catalog, Locale};

    use crate::fixture;
    use crate::frame::SidebarFold;
    use crate::language::{choose, open_menu};
    use crate::source::Source;
    use crate::state::{Screen, UiState};
    use crate::ui::{App, AppContext};

    /// The "⋯" menu closes a context picker that can close: the dialogs it opens would stay
    /// under it.
    #[test]
    fn the_more_menu_closes_the_context_picker() {
        for pinned in [false, true] {
            let mut ui = UiState::default();
            ui.picker.pinned = pinned;
            let _ = crate::keys::open_picker(&mut ui, None);
            let _ = super::toggle_more_menu(&mut ui);
            assert!(ui.more_menu);
            assert_eq!(ui.picker.open, pinned);
        }
    }

    /// An AWS ARN shows as its resource, the tail that tells two roles apart; other
    /// names as they are.
    #[test]
    fn an_arn_identity_shows_its_resource() {
        use super::short_identity;
        assert_eq!(
            short_identity("arn:aws:iam::123456789012:role/platform-oncall"),
            "role/platform-oncall"
        );
        assert_eq!(
            short_identity("arn:aws:sts::123456789012:assumed-role/oncall/alice"),
            "assumed-role/oncall/alice"
        );
        assert_eq!(short_identity("kind-admin"), "kind-admin");
        assert_eq!(
            short_identity("system:serviceaccount:ci:deployer"),
            "system:serviceaccount:ci:deployer"
        );
        assert_eq!(short_identity("arn:"), "arn:");
    }

    /// ↑ and ↓ go through a switch only where the menu draws it, and the one of the newer
    /// versions takes the place the other one leaves.
    #[test]
    fn the_keys_of_the_more_menu_know_the_switches() {
        use crate::ui::new_version::more_index;
        let mut ui = UiState::default();
        assert_eq!(super::more_items(&ui), 4);
        ui.new_version.on = Some(false);
        assert_eq!((more_index(&ui), super::more_items(&ui)), (4, 5));
        ui.notifications = Some(false);
        assert_eq!((more_index(&ui), super::more_items(&ui)), (5, 6));
        ui.new_version.on = None;
        assert_eq!(super::more_items(&ui), 5);
    }

    /// A login waits: the rail says so in the tooltip of its mark, and "Annuler" is a button
    /// of its own there. The open sidebar has both as text.
    #[test]
    fn the_rail_shows_the_login_and_its_cancel() {
        let page = |fold: SidebarFold| -> String {
            let mut fixture = fixture::screen_two();
            fixture.status.connection.state = kd_api::connection::ConnectionState::Interactive {
                plugin: "aws".to_string(),
                url: Some("https://device.sso.example.internal/".to_string()),
                device_code: Some("KDTX-QRMN".to_string()),
                stderr_tail: Vec::new(),
            };
            let context = AppContext {
                source: Source::fixture(fixture),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial: UiState {
                    screen: Screen::Pods,
                    fold,
                    ..UiState::default()
                },
                downloads: None,
            };
            let mut dom = VirtualDom::new(App).with_root_context(context);
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let rail = page(SidebarFold::Folded);
        assert!(
            rail.contains("<span class=\"state\">Connexion à "),
            "{rail}"
        );
        assert!(rail.contains("KDTX-QRMN"));
        assert!(
            rail.contains(
                "class=\"conn-cancel\" type=\"button\" title=\"Annuler\" aria-label=\"Annuler\""
            ),
            "{rail}"
        );
        assert!(!rail.contains("class=\"conn-act\""));
        let open = page(SidebarFold::Open);
        assert!(open.contains(
            "<span class=\"conn-act\"><button class=\"link-btn\" type=\"button\">Annuler</button>"
        ));
        assert!(!open.contains("class=\"conn-cancel\""));
    }

    /// The foot says what is wrong now: the notice of a watch goes once its list is live again,
    /// the one of a wake-up once every list is, and what was said before shows again.
    #[test]
    fn the_notice_of_a_watch_goes_once_its_list_is_live_again() {
        use kd_api::codes::param;
        use kd_api::{Code, Freshness, Kind, Params};

        let stale = Freshness::PossiblyStale { last_proof: 1_000 };
        let refused = Freshness::Forbidden { at: 1_000 };
        let about = |kind: Kind, namespace: Option<&str>| {
            let mut params = Params::from([(param::KIND.to_string(), kind.as_str().to_string())]);
            if let Some(namespace) = namespace {
                params.insert(param::NAMESPACE.to_string(), namespace.to_string());
            }
            params
        };
        let shown = |notice: (Code, Params), scopes: &[(Kind, Option<&str>, &Freshness)]| {
            let mut fixture = fixture::screen_two();
            fixture.status.scopes = scopes
                .iter()
                .map(|(kind, namespace, freshness)| kd_shell::ScopeState {
                    kind: *kind,
                    namespace: namespace.map(str::to_string),
                    freshness: (*freshness).clone(),
                })
                .collect();
            fixture.data.notices = vec![(Code::WatchEsoAbsent, Params::new()), notice];
            let mut dom = VirtualDom::new(App).with_root_context(AppContext {
                source: Source::fixture(fixture),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial: UiState::default(),
                downloads: None,
            });
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            let notice = html.split("<p class=\"notice\"").nth(1).expect("a notice");
            let text = notice.split('>').nth(1).expect("its text");
            text.trim_end_matches("</p").replace("&#39;", "'")
        };
        let before = "ESO n'est pas installé sur ce cluster";
        let lost = || (Code::WatchUnreachable, about(Kind::Event, None));
        let unreachable = "Serveur injoignable pour les objets Event";
        assert_eq!(shown(lost(), &[(Kind::Event, None, &stale)]), unreachable);
        assert_eq!(
            shown(lost(), &[(Kind::Event, None, &Freshness::Live)]),
            before
        );
        // Another watch is lost: that one says so itself.
        let others = [
            (Kind::Event, None, &Freshness::Live),
            (Kind::ConfigMap, None, &stale),
        ];
        assert_eq!(shown(lost(), &others), before);
        // Nothing watches it any more.
        assert_eq!(
            shown(lost(), &[(Kind::Pod, None, &Freshness::Live)]),
            before
        );

        // A watch of one namespace, and a refusal, which lasts.
        let denied = || (Code::RbacForbidden, about(Kind::Pod, Some("payments")));
        let scopes = [
            (Kind::Pod, Some("web"), &Freshness::Live),
            (Kind::Pod, Some("payments"), &refused),
        ];
        assert_ne!(shown(denied(), &scopes), before);
        let scopes = [
            (Kind::Pod, Some("web"), &refused),
            (Kind::Pod, Some("payments"), &Freshness::Live),
        ];
        assert_eq!(shown(denied(), &scopes), before);

        let woke = || (Code::WatchClockJump, Params::new());
        assert!(shown(woke(), &others).starts_with("Saut d'horloge"));
        assert_eq!(
            shown(woke(), &[(Kind::Pod, None, &Freshness::Live)]),
            before
        );
        // What is about no watch stays.
        let kept = || (Code::StoreIo, Params::new());
        assert_ne!(
            shown(kept(), &[(Kind::Pod, None, &Freshness::Live)]),
            before
        );
    }

    /// A notice that is over goes for good: the same list read again later, or another one, does
    /// not bring it back.
    #[test]
    fn a_notice_that_is_over_does_not_come_back() {
        use kd_api::codes::param;
        use kd_api::{Code, Freshness, Kind, Params};

        let status = |freshness: Freshness| {
            std::sync::Arc::new(kd_shell::HostStatus {
                scopes: vec![kd_shell::ScopeState {
                    kind: Kind::Event,
                    namespace: None,
                    freshness,
                }],
                ..kd_shell::HostStatus::default()
            })
        };
        let stale = || status(Freshness::PossiblyStale { last_proof: 1_000 });
        let live = || status(Freshness::Live);
        let about = Params::from([(param::KIND.to_string(), Kind::Event.as_str().to_string())]);
        let all = vec![
            (Code::StoreIo, Params::new()),
            (Code::WatchUnreachable, about),
            (Code::WatchClockJump, Params::new()),
        ];
        let left = |before: std::sync::Arc<kd_shell::HostStatus>,
                    now: std::sync::Arc<kd_shell::HostStatus>| {
            let mut fixture = fixture::screen_two();
            fixture.status = (*now).clone();
            fixture.data.notices = all.clone();
            let source = Source::fixture(fixture);
            let mut dom = VirtualDom::new(App).with_root_context(AppContext {
                source: source.clone(),
                catalog: Catalog::french_utc(),
                preferences: None,
                initial: UiState::default(),
                downloads: None,
            });
            dom.rebuild_in_place();
            let data: Signal<crate::source::HostData> = dom.in_scope(ScopeId::APP, consume_context);
            let state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
            dom.in_scope(ScopeId::APP, || {
                let mut pump = crate::ui::Pump {
                    state,
                    data,
                    revision: Signal::new(0),
                    handles: crate::ui::Handles::new(),
                    preferences: None,
                    catalog: Catalog::french_utc(),
                    status: before,
                };
                let notify = tokio::sync::Notify::new();
                notify.notify_one();
                spawn(async move {
                    let _ = pump.step(&source, &notify).await;
                });
            });
            let _ = dom.render_immediate_to_vec();
            let data = data.peek();
            data.notices
                .iter()
                .map(|(code, _)| *code)
                .collect::<Vec<_>>()
        };
        let every = [Code::StoreIo, Code::WatchUnreachable, Code::WatchClockJump];
        assert_eq!(left(stale(), live()), [Code::StoreIo]);
        assert_eq!(left(stale(), stale()), every);
        // The notice comes a moment before the status that tells the same.
        assert_eq!(left(live(), live()), every);
        assert_eq!(left(live(), stale()), every);
    }

    /// Text as dioxus-ssr writes it in the page.
    fn esc(text: &str) -> String {
        text.replace('&', "&#38;")
            .replace('<', "&#60;")
            .replace('>', "&#62;")
            .replace('\'', "&#39;")
            .replace('"', "&#34;")
    }

    /// The overview entry of the sidebar in `locale`.
    fn overview_entry(locale: Locale) -> String {
        esc(&Catalog::english_utc()
            .with_locale(locale)
            .text(kd_catalog::overview::keys::NAV))
    }

    /// Changes the UI state of the app with `change`, then renders the window again in
    /// place (a diff, as in the webview).
    fn change(dom: &mut VirtualDom, change: impl FnOnce(&mut UiState) -> Vec<crate::keys::Effect>) {
        let mut state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
        dom.in_runtime(|| {
            state.with_mut(|ui| {
                let _ = change(ui);
            })
        });
        dom.mark_dirty(ScopeId::APP);
        let _ = dom.render_immediate_to_vec();
    }

    /// A language picked in the sidebar foot re-renders the whole window in place:
    /// every text changes at once, with the code in the tooltip of the button and the
    /// `lang` of the root, and every keyed list (the sidebar, the dashboard, the menu
    /// itself) diffs without a hitch. The language button stays reachable, and locked
    /// while an exec is under way.
    #[test]
    fn a_new_language_renders_the_whole_window_again_in_place() {
        let context = AppContext {
            source: Source::fixture(fixture::screen_two()),
            catalog: Catalog::french_utc(),
            preferences: None,
            initial: UiState {
                screen: Screen::Overview,
                sidebar_cursor: Screen::Overview.into(),
                ..UiState::default()
            },
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        let _ = dom.rebuild_to_vec();
        let french = dioxus_ssr::render(&dom);
        assert!(french.contains("class=\"app\" lang=\"fr\""), "{french}");
        assert!(french.contains(&overview_entry(Locale::Fr)));
        assert!(french.contains("title=\"Langue · FR\""));
        assert!(french.contains("aria-label=\"Langue\""));
        assert!(!french.contains("lang-menu"), "the menu is closed");

        // The menu opens: the five languages under their own names, French checked.
        change(&mut dom, open_menu);
        let open = dioxus_ssr::render(&dom);
        assert!(open.contains("class=\"lang menu-open\""));
        assert!(open.contains("aria-controls=\"kd-language-menu\""));
        assert!(!french.contains("aria-controls"));
        for locale in Locale::ALL {
            assert!(open.contains(&esc(locale.native_name())), "{locale}");
        }
        assert!(open.contains("aria-activedescendant=\"kd-language-menu-fr\""));
        assert!(open.contains("class=\"option sel current\""));

        // English is picked: the whole window speaks English.
        change(&mut dom, |ui| choose(ui, Locale::En));
        let english = dioxus_ssr::render(&dom);
        assert!(english.contains("class=\"app\" lang=\"en\""));
        assert!(english.contains("title=\"Language · EN\""));
        assert!(english.contains("aria-label=\"Language\""));
        assert!(english.contains(&overview_entry(Locale::En)));
        assert!(!english.contains("menu-open"));

        // And every other language, back to French.
        for locale in [Locale::Es, Locale::De, Locale::Pt, Locale::Fr] {
            change(&mut dom, open_menu);
            change(&mut dom, |ui| choose(ui, locale));
            let html = dioxus_ssr::render(&dom);
            assert!(
                html.contains(&format!("class=\"app\" lang=\"{locale}\"")),
                "{locale}"
            );
            assert!(html.contains(&overview_entry(locale)), "{locale}");
        }
        assert_eq!(dioxus_ssr::render(&dom), french);

        // An exec under way locks the language: its script takes the language of the
        // request.
        let button = |html: &str| {
            let start = html.find("class=\"lang-btn").unwrap_or_default();
            let end = html[start..]
                .find('>')
                .map_or(html.len(), |end| start + end);
            html[start..end].to_string()
        };
        assert!(!button(&french).contains("disabled"), "{}", button(&french));
        change(&mut dom, |ui| {
            ui.protected.exec_pending = Some(kd_api::ObjectKey::namespaced(
                kd_api::Kind::Pod,
                "payments",
                "api-0",
            ));
            Vec::new()
        });
        let locked = dioxus_ssr::render(&dom);
        assert!(button(&locked).contains("disabled"), "{}", button(&locked));
    }
}
