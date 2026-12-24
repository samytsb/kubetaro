//! The detail drawer, without drawing ([`crate::ui::detail`] draws it): the detail of
//! one object on the right of the list shown, the one layer of the detail.
//!
//! # Rules
//!
//! - A click on a row opens the drawer on it and the focus stays on the list; Enter,
//!   `d` or a double click opens it with the focus in it, `l` on a Pod on its logs. From
//!   1 280 px it is docked beside the list
//!   ([`kd_tokens::layout::DRAWER_DOCKED_MIN_WIDTH`]); below, it lies over the list.
//!   Escape closes it and gives the focus back to the list.
//! - While it is open, a new selection of the list (j/k, a click) moves it there
//!   ([`follow`]): the Overview and Events tabs stay, any other tab goes back to the
//!   Overview (the logs, the YAML and the chain each cost a request). A Pod of the Pods
//!   list and an ExternalSecret of the External Secrets list have their detail built by
//!   the core from its own state: asked at once. Any other object is a request to the
//!   cluster: asked once the selection rests for [`FOLLOW_DEBOUNCE`] ([`take_due`]), so
//!   that j/k pressed fast send one request, for the row where they stop. A click and
//!   Enter ask at once.
//! - "⤢" or `z` gives the drawer the whole main panel and back ([`toggle_wide`]); the
//!   list is not drawn under a wide drawer.
//! - Its left edge drags its width ([`start_resize`]), within the bounds of
//!   [`kd_tokens::layout::drawer_width`], for the session.
//! - What opens an object from elsewhere (the palette, the Issues screen, a node of a
//!   chain, a related object, a link of a message, the dashboard) shows its own list
//!   first when it has one, its row selected once the list holds it, then opens the
//!   drawer on it ([`open_object`]). A Secret is the exception: its drawer opens over
//!   the screen shown (unless that is the Secrets list already), because the Secrets
//!   list reads the Secrets of every namespace (metadata only), a read the user did not
//!   ask for; its drawer reads that Secret alone.
//! - Every guard of the detail stays: the protected buttons ignore clicks for
//!   [`crate::state::CLICK_GUARD`] after the drawer opened or moved
//!   ([`crate::state::UiState::detail_click_guarded`]); a drawer over the list ignores
//!   the clicks that follow the click on its row for as long
//!   ([`crate::state::UiState::drawer_click_origin`]).

use std::time::Instant;

use kd_api::detail::DetailTab;
use kd_api::view::TableId;
use kd_api::{Command, ObjectKey};

use crate::keys::{Effect, NavTable, focus_region, open_drawer, select_row, select_tab};
use crate::state::{DetailUi, DrawerDrag, FOLLOW_DEBOUNCE, Region, Screen, ShowPending, UiState};

/// Whether the core builds the detail of the rows of `table` from its own state,
/// without a request to the cluster: the drawer asks for it at once on every move.
/// Only the Pods and External Secrets lists, whose rows the engine holds; a row of a
/// generic table has its detail read from the cluster by the generic browser.
pub fn detail_from_state(table: TableId) -> bool {
    matches!(table, TableId::Pods | TableId::ExternalSecrets)
}

/// The selection of `table` moved to `key` while the drawer is open: the drawer moves
/// to it (nothing when it shows it already). `wait`: a key moved it, so a detail read
/// from the cluster waits for the selection to rest ([`FOLLOW_DEBOUNCE`]); a click
/// asks at once. The focus stays where it is; the history does not grow.
pub fn follow(ui: &mut UiState, table: TableId, key: &ObjectKey, wait: bool) -> Vec<Effect> {
    let Some(previous) = ui.detail.as_ref() else {
        return Vec::new();
    };
    if &previous.key == key {
        return Vec::new();
    }
    let now = ui.clock.now();
    // Overview and Events read what the app holds; the other tabs would each ask again.
    let tab = match previous.tab {
        DetailTab::Events => DetailTab::Events,
        _ => DetailTab::Overview,
    };
    let mut effects = Vec::new();
    // The log session of the object left stops with it.
    if previous.logs.container.is_some() {
        effects.push(Effect::Send {
            table,
            command: Command::StopLogs,
        });
    }
    let mut detail = DetailUi::new(key.clone(), DetailTab::Overview, previous.return_focus);
    detail.wide = previous.wide;
    detail.saved_chain = previous.saved_chain.clone();
    // A new object under the pointer: its protected buttons wait for the guard again.
    detail.opened_at = Some(now);
    if !wait || detail_from_state(table) {
        effects.push(Effect::Send {
            table,
            command: Command::OpenDetail { key: key.clone() },
        });
    } else {
        detail.due = Some((now + FOLLOW_DEBOUNCE, table));
    }
    ui.detail = Some(detail);
    // The notes and the pending copy of the object left go with it.
    ui.chain.copied = None;
    ui.chain_copy_pending = None;
    ui.row_menu = None;
    effects.extend(select_tab(ui, table, tab));
    effects
}

/// A click on the row `key` (row `index` of `view`): the row is selected and the
/// drawer opens on it, or moves to it, asking at once; the focus stays on the list.
pub fn click_row(
    ui: &mut UiState,
    view: &dyn NavTable,
    index: usize,
    key: ObjectKey,
) -> Vec<Effect> {
    let table = view.table_id();
    let mut effects = if ui.detail.is_some() {
        // A new row asks at once; the row shown sends the request it still waits for.
        let mut effects = follow(ui, table, &key, false);
        effects.extend(send_due_now(ui));
        effects
    } else {
        open_drawer(ui, table, key.clone(), DetailTab::Overview, false)
    };
    // The drawer shows the row already: the selection does not move it again.
    effects.extend(select_row(ui, view, index, key));
    effects
}

/// When the `OpenDetail` of a drawer that followed the selection of a generic list is
/// due ([`DetailUi::due`]): the UI wakes then.
pub fn due_end(ui: &UiState) -> Option<Instant> {
    ui.detail.as_ref()?.due.map(|(at, _)| at)
}

/// The `OpenDetail` the drawer waits to send, once its pause is over, with the table
/// whose generation it carries; it is sent once.
pub fn take_due(ui: &mut UiState) -> Option<(TableId, Command)> {
    let now = ui.clock.now();
    let detail = ui.detail.as_mut()?;
    let (at, table) = detail.due?;
    if now < at {
        return None;
    }
    detail.due = None;
    Some((
        table,
        Command::OpenDetail {
            key: detail.key.clone(),
        },
    ))
}

/// The `OpenDetail` a waiting drawer sends now (Enter, a click on its row): the user
/// stopped there.
pub fn send_due_now(ui: &mut UiState) -> Vec<Effect> {
    let Some(detail) = ui.detail.as_mut() else {
        return Vec::new();
    };
    match detail.due.take() {
        Some((_, table)) => vec![Effect::Send {
            table,
            command: Command::OpenDetail {
                key: detail.key.clone(),
            },
        }],
        None => Vec::new(),
    }
}

/// "⤢" or `z`: the drawer takes the whole main panel, or goes back beside the list. A
/// list that goes away gives the focus to the drawer.
pub fn toggle_wide(ui: &mut UiState) -> Vec<Effect> {
    let Some(detail) = ui.detail.as_mut() else {
        return Vec::new();
    };
    detail.wide = !detail.wide;
    if detail.wide && ui.focus == Region::Table {
        return focus_region(ui, Region::Detail);
    }
    Vec::new()
}

/// A press on the left edge of the drawer at `x` (client x): the drag starts from the
/// width shown.
pub fn start_resize(ui: &mut UiState, x: f64) {
    ui.drawer_drag = Some(DrawerDrag {
        start_x: x,
        start_width: ui.drawer_width(),
    });
}

/// The pointer of a drag moved to `x`: the drawer grows as its edge moves left, within
/// its bounds ([`kd_tokens::layout::drawer_width`]).
pub fn resize_to(ui: &mut UiState, x: f64) {
    let Some(drag) = ui.drawer_drag else {
        return;
    };
    let wanted = drag.start_width + (drag.start_x - x) as f32;
    ui.drawer_width = Some(kd_tokens::layout::drawer_width(
        Some(wanted),
        ui.window.width as f32,
        crate::frame::sidebar_width(ui),
    ));
}

/// The drag ends (the button released, the pointer left the window): the width stays.
pub fn end_resize(ui: &mut UiState) {
    ui.drawer_drag = None;
}

/// Shows the list `list` of `key` when it is not the list shown (as its sidebar entry
/// does), and selects the row of `key` once the list holds it, without clearing its
/// filters ([`crate::palette::resolve_show_pending`]). Nothing without a list.
pub fn show_list_of(ui: &mut UiState, list: Option<Screen>, key: &ObjectKey) -> Vec<Effect> {
    let Some(screen) = list else {
        return Vec::new();
    };
    let effects = if ui.screen == screen {
        Vec::new()
    } else {
        crate::keys::go_to(ui, screen)
    };
    ui.show_pending = Some(ShowPending {
        key: key.clone(),
        screen,
        since: ui.clock.now(),
        cleared: true,
    });
    effects
}

/// Opens the drawer on `key` and `tab` from elsewhere (the palette, the Issues screen, a
/// node of a chain, a related object, a link of a message, the dashboard): its list
/// `list` ([`crate::palette::list_screen`]) shows first with its row selected
/// ([`show_list_of`]), then the drawer opens with the focus. A Secret opens over the
/// screen shown unless it is its list already: going to the generic Secrets page would
/// start a list and watch of the Secrets of every namespace (metadata only) that the
/// user never asked for, so only the read of that Secret is sent.
pub fn open_object(
    ui: &mut UiState,
    list: Option<Screen>,
    key: ObjectKey,
    tab: DetailTab,
) -> Vec<Effect> {
    let list = list.filter(|screen| key.kind != kd_api::Kind::Secret || ui.screen == *screen);
    let mut effects = show_list_of(ui, list, &key);
    let table = table_of(&key);
    effects.extend(crate::keys::open_detail(ui, table, key, tab));
    effects
}

/// The table whose generation a command about `key` carries: the Pods and External
/// Secrets lists for their objects, the generic browser for any other.
pub fn table_of(key: &ObjectKey) -> TableId {
    match key.kind {
        kd_api::Kind::Pod => TableId::Pods,
        kd_api::Kind::ExternalSecret => TableId::ExternalSecrets,
        _ => TableId::Resources,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Clock;
    use kd_api::Kind;
    use kd_api::resources::ResourceId;
    use std::time::Duration;

    fn deployment(name: &str) -> ObjectKey {
        ObjectKey::namespaced(
            Kind::Resource(ResourceId::of("apps", "deployments")),
            "payments",
            name,
        )
    }

    fn opened(t0: Instant) -> UiState {
        let mut ui = UiState {
            clock: Clock::Fixed(t0),
            ..UiState::default()
        };
        let _ = open_drawer(
            &mut ui,
            TableId::Resources,
            deployment("a"),
            DetailTab::Overview,
            false,
        );
        ui
    }

    fn opens(effects: &[Effect]) -> usize {
        effects
            .iter()
            .filter(|effect| {
                matches!(
                    effect,
                    Effect::Send {
                        command: Command::OpenDetail { .. },
                        ..
                    }
                )
            })
            .count()
    }

    /// j/k pressed fast over a generic list send one `OpenDetail`, for the row where
    /// they stop, once it rests; a Pod of the Pods list is asked at once.
    #[test]
    fn a_generic_drawer_asks_once_where_the_selection_rests() {
        let t0 = Instant::now();
        let mut ui = opened(t0);
        let mut sent = 0;
        for (step, name) in ["b", "c", "d"].into_iter().enumerate() {
            ui.clock = Clock::Fixed(t0 + Duration::from_millis(60 * step as u64));
            sent += opens(&follow(
                &mut ui,
                TableId::Resources,
                &deployment(name),
                true,
            ));
            assert_eq!(take_due(&mut ui), None, "nothing while the keys come");
        }
        assert_eq!(sent, 0);
        ui.clock = Clock::Fixed(t0 + Duration::from_millis(120) + FOLLOW_DEBOUNCE);
        assert_eq!(
            take_due(&mut ui),
            Some((
                TableId::Resources,
                Command::OpenDetail {
                    key: deployment("d")
                }
            ))
        );
        assert_eq!(take_due(&mut ui), None, "sent once");
        assert_eq!(due_end(&ui), None);

        let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        assert_eq!(opens(&follow(&mut ui, TableId::Pods, &pod, true)), 1);
        assert_eq!(due_end(&ui), None);
        // A click asks at once.
        assert_eq!(
            opens(&follow(
                &mut ui,
                TableId::Resources,
                &deployment("e"),
                false
            )),
            1
        );
    }

    #[test]
    fn following_keeps_the_overview_and_events_and_restarts_the_click_guard() {
        let t0 = Instant::now();
        let mut ui = opened(t0);
        let _ = select_tab(&mut ui, TableId::Resources, DetailTab::Events);
        ui.clock = Clock::Fixed(t0 + Duration::from_secs(2));
        assert!(!ui.detail_click_guarded());
        let _ = follow(&mut ui, TableId::Resources, &deployment("b"), true);
        let detail = ui.detail.clone().expect("the drawer moved");
        assert_eq!(detail.tab, DetailTab::Events);
        assert!(
            ui.detail_click_guarded(),
            "a new object: the guard runs again"
        );
        let _ = select_tab(&mut ui, TableId::Resources, DetailTab::Yaml);
        let _ = follow(&mut ui, TableId::Resources, &deployment("c"), true);
        assert_eq!(
            ui.detail.as_ref().map(|detail| detail.tab),
            Some(DetailTab::Overview),
            "the YAML is a request: the Overview shows"
        );
        assert_eq!(
            ui.history.len(),
            1,
            "the opening is a place, the moves are not"
        );
    }

    /// Opening an object from elsewhere shows its list first, except a Secret: its
    /// drawer opens over the screen shown and asks for that Secret alone, never for the
    /// Secrets list of every namespace. From the Secrets list itself, its row is
    /// selected as for any kind.
    #[test]
    fn a_secret_opened_from_elsewhere_lies_over_the_screen_shown() {
        let secrets = Screen::Kind(ResourceId::of("", "secrets"));
        let secret = ObjectKey::namespaced(Kind::Secret, "payments", "db-credentials");
        let mut ui = UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        };
        let effects = open_object(&mut ui, Some(secrets), secret.clone(), DetailTab::Overview);
        assert_eq!(
            ui.screen,
            Screen::ExternalSecrets,
            "no move to the Secrets list"
        );
        assert!(ui.show_pending.is_none());
        let sent: Vec<&Command> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send { command, .. } => Some(command),
                _ => None,
            })
            .collect();
        assert_eq!(
            sent,
            [&Command::OpenDetail {
                key: secret.clone()
            }],
            "the read of the Secret alone"
        );
        assert_eq!(ui.detail.as_ref().map(|detail| &detail.key), Some(&secret));
        // From the Secrets list, its row is selected.
        let mut ui = UiState {
            screen: secrets,
            ..UiState::default()
        };
        let _ = open_object(&mut ui, Some(secrets), secret.clone(), DetailTab::Overview);
        assert_eq!(
            ui.show_pending.as_ref().map(|pending| &pending.key),
            Some(&secret)
        );
        // Another kind shows its list first.
        let mut ui = UiState {
            screen: Screen::ExternalSecrets,
            ..UiState::default()
        };
        let deployments = Screen::Kind(ResourceId::of("apps", "deployments"));
        let effects = open_object(
            &mut ui,
            Some(deployments),
            deployment("a"),
            DetailTab::Overview,
        );
        assert_eq!(ui.screen, deployments);
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::Send {
                command: Command::OpenKind { .. },
                ..
            }
        )));
    }

    #[test]
    fn full_width_and_a_drag_of_the_edge_stay_within_bounds() {
        let mut ui = opened(Instant::now());
        let _ = toggle_wide(&mut ui);
        assert!(ui.list_covered());
        assert_eq!(ui.focus, Region::Detail, "the list went away");
        let _ = toggle_wide(&mut ui);
        assert!(!ui.list_covered());
        // A window with room for the widest drawer beside the list.
        ui.window.width = 2560.0;
        start_resize(&mut ui, 800.0);
        resize_to(&mut ui, 700.0);
        assert_eq!(ui.drawer_width(), 660.0, "100 px to the left: 100 px wider");
        resize_to(&mut ui, -2000.0);
        assert_eq!(ui.drawer_width(), kd_tokens::layout::DRAWER_MAX_WIDTH);
        resize_to(&mut ui, 5000.0);
        assert_eq!(ui.drawer_width(), kd_tokens::layout::DRAWER_MIN_WIDTH);
        end_resize(&mut ui);
        resize_to(&mut ui, 0.0);
        assert_eq!(
            ui.drawer_width(),
            kd_tokens::layout::DRAWER_MIN_WIDTH,
            "no drag, no change"
        );
    }
}
