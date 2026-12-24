//! The keys of the lists and of the detail drawer (Triage, frames A2 and A3), on the
//! reducer with the screen 2 fixture: `1` to `4` show the saved views; Enter opens the
//! drawer on the row with the focus in it, j/k move the selection and the drawer
//! follows (a generic kind asks the cluster once, where the selection rests); Escape
//! closes the drawer and gives the focus back to the list; `z` gives the drawer the
//! whole panel and back; `w` opens the Why tab of the row; ⌘⌫ and `⇧F` ask for the
//! object of the drawer.

use std::time::{Duration, Instant};

use kd_api::detail::DetailTab;
use kd_api::rows::{ExternalSecretRow, PodRow};
use kd_api::view::{ListView, TableId, TableSnapshot};
use kd_api::{Command, Kind, ObjectKey};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::{
    Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, NavTable, handle_key,
};
use kd_ui_dioxus::state::{Clock, FOLLOW_DEBOUNCE, Region, Screen, UiState};

/// The screen 2 view without its published selection.
fn pods() -> TableSnapshot<PodRow> {
    let mut view = fixture::screen_two_pods();
    view.selected = None;
    view
}

/// The ESO view without its published selection.
fn external_secrets() -> TableSnapshot<ExternalSecretRow> {
    let mut view = fixture::eso_external_secrets();
    view.selected = None;
    view
}

/// A generic table of Deployments: its rows read their detail from the cluster.
struct Deployments(Vec<ObjectKey>, kd_api::view::TableChecks);

impl Deployments {
    fn new() -> Self {
        let id = kd_api::resources::ResourceId::of("apps", "deployments");
        Deployments(
            ["api", "web", "worker", "cron"]
                .into_iter()
                .map(|name| ObjectKey::namespaced(Kind::Resource(id), "shop", name))
                .collect(),
            Default::default(),
        )
    }
}

impl NavTable for Deployments {
    fn table_id(&self) -> TableId {
        TableId::Resources
    }
    fn row_count(&self) -> usize {
        self.0.len()
    }
    fn key_at(&self, index: usize) -> Option<ObjectKey> {
        self.0.get(index).cloned()
    }
    fn index_of(&self, key: &ObjectKey) -> Option<usize> {
        self.0.iter().position(|row| row == key)
    }
    fn published_selection(&self) -> Option<&ObjectKey> {
        None
    }
    fn view_gen(&self) -> u64 {
        1
    }
    fn context_gen(&self) -> u64 {
        1
    }
    fn checks(&self) -> &kd_api::view::TableChecks {
        &self.1
    }
}

fn press_on(ui: &mut UiState, table: &dyn NavTable, input: KeyInput) -> KeyOutcome {
    handle_key(
        ui,
        &input,
        &KeyContext {
            table,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            edit_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
            namespace_token: false,
            kinds: &kd_api::resources::KindList::default(),
        },
    )
}

fn press(ui: &mut UiState, view: &TableSnapshot<PodRow>, input: KeyInput) -> KeyOutcome {
    press_on(ui, view, input)
}

fn key(name: KeyName) -> KeyInput {
    KeyInput::plain(name)
}

fn sent(outcome: &KeyOutcome) -> Vec<Command> {
    outcome
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn opens(outcome: &KeyOutcome) -> Vec<ObjectKey> {
    sent(outcome)
        .into_iter()
        .filter_map(|command| match command {
            Command::OpenDetail { key } => Some(key),
            _ => None,
        })
        .collect()
}

fn row(view: &TableSnapshot<PodRow>, index: usize) -> ObjectKey {
    view.rows.get(index).expect("a row").key.clone()
}

fn shown(ui: &UiState) -> Option<(&ObjectKey, DetailTab)> {
    ui.detail.as_ref().map(|detail| (&detail.key, detail.tab))
}

#[test]
fn digits_show_the_saved_views_of_the_list() {
    let view = pods();
    let mut ui = UiState::default();
    // `2` is the second view of the Pods list, "Failing"; `4` the fourth.
    let outcome = press(&mut ui, &view, KeyInput::char("2"));
    assert!(outcome.handled);
    assert_eq!(
        sent(&outcome),
        vec![Command::SetView {
            table: TableId::Pods,
            view: ListView::Failing
        }]
    );
    assert_eq!(ui.pods.view, ListView::Failing);
    press(&mut ui, &view, KeyInput::char("4"));
    assert_eq!(ui.pods.view, ListView::Restarting);
    // The same view again sends nothing; `1` is "All".
    assert!(sent(&press(&mut ui, &view, KeyInput::char("4"))).is_empty());
    press(&mut ui, &view, KeyInput::char("1"));
    assert_eq!(ui.pods.view, ListView::All);
    // AZERTY: the physical digit key, whatever it produces without Shift.
    let azerty = KeyInput {
        digit: Some(3),
        ..KeyInput::char("\"")
    };
    press(&mut ui, &view, azerty);
    assert_eq!(ui.pods.view, ListView::Pending);

    // A list with fewer views takes the key and does nothing.
    let eso = external_secrets();
    let mut ui = UiState {
        screen: Screen::ExternalSecrets,
        ..UiState::default()
    };
    let outcome = press_on(&mut ui, &eso, KeyInput::char("4"));
    assert!(outcome.handled && outcome.effects.is_empty());
    assert_eq!(ui.external_secrets.view, ListView::All);
    press_on(&mut ui, &eso, KeyInput::char("3"));
    assert_eq!(ui.external_secrets.view, ListView::Late);

    // In the filter field the digits type; ⌘2 stays the region of the table.
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("/"));
    assert!(!press(&mut ui, &view, KeyInput::char("2")).handled);
    assert_eq!(ui.pods.view, ListView::All);
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::command_digit(2));
    assert_eq!(ui.pods.view, ListView::All);
    assert_eq!(ui.focus, Region::Table);
}

/// j/k alone select rows without a request; Enter opens the drawer of the row with the
/// focus in it; from then on j/k (in the list or in the drawer) move the selection and
/// the drawer follows, a Pod asked at once (the core builds it from its own state).
#[test]
fn enter_opens_the_drawer_and_j_k_move_it_with_the_selection() {
    let view = pods();
    let mut ui = UiState::default();
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert!(ui.detail.is_none(), "a selection alone opens nothing");
    assert_eq!(
        sent(&outcome),
        vec![Command::Select {
            table: TableId::Pods,
            key: Some(row(&view, 0)),
        }]
    );
    assert!(outcome.effects.contains(&Effect::RevealRow {
        table: TableId::Pods,
        index: 0
    }));
    let outcome = press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(opens(&outcome), vec![row(&view, 0)]);
    assert_eq!(shown(&ui), Some((&row(&view, 0), DetailTab::Overview)));
    assert_eq!(ui.focus, Region::Detail);
    assert!(!ui.list_covered(), "the list stays beside the drawer");
    // j in the drawer: the next row, the drawer on it, the focus stays in the drawer.
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert!(sent(&outcome).contains(&Command::Select {
        table: TableId::Pods,
        key: Some(row(&view, 1)),
    }));
    assert_eq!(opens(&outcome), vec![row(&view, 1)]);
    assert_eq!(shown(&ui), Some((&row(&view, 1), DetailTab::Overview)));
    assert_eq!(ui.focus, Region::Detail);
    // j/k in the list too (⌘2), the focus left there.
    press(&mut ui, &view, KeyInput::command_digit(2));
    assert_eq!(ui.focus, Region::Table);
    let outcome = press(&mut ui, &view, KeyInput::char("k"));
    assert_eq!(opens(&outcome), vec![row(&view, 0)]);
    assert_eq!(shown(&ui), Some((&row(&view, 0), DetailTab::Overview)));
    assert_eq!(ui.focus, Region::Table);
    assert_eq!(ui.chain.start, None, "no chain asked for on j/k");
    assert_eq!(ui.history.len(), 1, "following adds no place to ⌘[");
}

/// On a generic list each row is a cluster read: j/k pressed fast send one `OpenDetail`,
/// for the row where they stop, once the selection rests; Enter there sends it at once.
#[test]
fn a_generic_drawer_asks_once_where_the_selection_rests() {
    let view = Deployments::new();
    let t0 = Instant::now();
    let mut ui = UiState {
        clock: Clock::Fixed(t0),
        ..UiState::default()
    };
    ui.show_screen(Screen::Kind(kd_api::resources::ResourceId::of(
        "apps",
        "deployments",
    )));
    press_on(&mut ui, &view, KeyInput::char("j"));
    let outcome = press_on(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(opens(&outcome), vec![view.0[0].clone()]);
    // Three rows down from the drawer, fast: no read yet.
    for step in 1..=3u64 {
        ui.clock = Clock::Fixed(t0 + Duration::from_millis(40 * step));
        let outcome = press_on(&mut ui, &view, KeyInput::char("j"));
        assert!(opens(&outcome).is_empty(), "j {step}: no read per key");
    }
    assert_eq!(ui.detail.as_ref().map(|d| &d.key), Some(&view.0[3]));
    assert_eq!(
        kd_ui_dioxus::drawer::take_due(&mut ui),
        None,
        "still moving"
    );
    // The selection rests: one read, for the row where it stopped, once.
    ui.clock = Clock::Fixed(t0 + Duration::from_millis(120) + FOLLOW_DEBOUNCE);
    assert_eq!(
        kd_ui_dioxus::drawer::take_due(&mut ui),
        Some((
            TableId::Resources,
            Command::OpenDetail {
                key: view.0[3].clone()
            }
        ))
    );
    assert_eq!(kd_ui_dioxus::drawer::take_due(&mut ui), None);
    // In the list (⌘2), up one, then Enter at once: the read goes with the Enter.
    press_on(&mut ui, &view, KeyInput::command_digit(2));
    let outcome = press_on(&mut ui, &view, KeyInput::char("k"));
    assert!(opens(&outcome).is_empty());
    let outcome = press_on(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(opens(&outcome), vec![view.0[2].clone()]);
    assert_eq!(kd_ui_dioxus::drawer::take_due(&mut ui), None);
}

#[test]
fn escape_closes_the_drawer_and_gives_the_focus_back_to_the_list() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    ui.pods.filter_draft = "api".to_string();
    press(&mut ui, &view, key(KeyName::Enter));
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert!(outcome.handled);
    assert!(ui.detail.is_none());
    assert_eq!(sent(&outcome), vec![Command::CloseDetail]);
    assert!(outcome.effects.contains(&Effect::Focus(FocusTarget::Table)));
    assert_eq!(ui.focus, Region::Table);
    assert_eq!(
        ui.pods.displayed_selection(None),
        Some(row(&view, 0)),
        "the row stays selected"
    );
    assert_eq!(
        ui.pods.filter_draft, "api",
        "the filter is cleared only after"
    );
    // The drawer open with the focus in the list: Escape closes the drawer first.
    press(&mut ui, &view, key(KeyName::Enter));
    press(&mut ui, &view, KeyInput::command_digit(2));
    let outcome = press(&mut ui, &view, key(KeyName::Escape));
    assert_eq!(sent(&outcome), vec![Command::CloseDetail]);
    assert_eq!(ui.pods.filter_draft, "api");
    // Then the filter.
    press(&mut ui, &view, key(KeyName::Escape));
    assert_eq!(ui.pods.filter_draft, "");
}

/// `z` (the "⤢" of the drawer) gives the drawer the whole main panel and back, from the
/// drawer and from the list (whose focus then goes to the drawer, the list gone).
#[test]
fn z_gives_the_drawer_the_whole_panel_and_back() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    assert!(
        !press(&mut ui, &view, KeyInput::char("z")).handled,
        "no drawer"
    );
    press(&mut ui, &view, key(KeyName::Enter));
    assert!(press(&mut ui, &view, KeyInput::char("z")).handled);
    assert!(ui.list_covered());
    assert!(!ui.available_regions().contains(&Region::Table));
    press(&mut ui, &view, KeyInput::char("z"));
    assert!(!ui.list_covered());
    // From the list.
    press(&mut ui, &view, KeyInput::command_digit(2));
    let outcome = press(&mut ui, &view, KeyInput::char("z"));
    assert!(ui.list_covered());
    assert_eq!(ui.focus, Region::Detail);
    assert!(
        outcome
            .effects
            .contains(&Effect::Focus(FocusTarget::Detail))
    );
    // Wide, the list is not drawn: j does not move its selection.
    let outcome = press(&mut ui, &view, KeyInput::char("j"));
    assert!(opens(&outcome).is_empty());
    assert_eq!(shown(&ui).map(|(key, _)| key.clone()), Some(row(&view, 0)));
    // Escape closes it; the next drawer opens beside the list.
    press(&mut ui, &view, key(KeyName::Escape));
    assert!(!ui.list_covered());
    press(&mut ui, &view, key(KeyName::Enter));
    assert!(ui.detail.is_some() && !ui.list_covered());
}

/// `w` opens the drawer of the row on its Why tab (a Pod, an ExternalSecret), which asks
/// for its chain; `l` on a Pod opens its logs. A generic list has no chain.
#[test]
fn w_and_l_open_the_drawer_on_its_why_and_its_logs() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    let first = row(&view, 0);
    let outcome = press(&mut ui, &view, KeyInput::char("w"));
    assert!(sent(&outcome).contains(&Command::RequestChain {
        start: first.clone()
    }));
    assert_eq!(shown(&ui), Some((&first, DetailTab::Why)));
    assert!(ui.chain_shown());
    press(&mut ui, &view, key(KeyName::Escape));
    press(&mut ui, &view, KeyInput::char("l"));
    assert_eq!(shown(&ui), Some((&first, DetailTab::Logs)));
    assert!(
        ui.detail
            .as_ref()
            .is_some_and(|detail| detail.logs.start_pending),
        "the logs open once the detail is there"
    );
    // A generic list has no chain: `w` does nothing there.
    let deployments = Deployments::new();
    let mut ui = UiState::default();
    ui.show_screen(Screen::Kind(kd_api::resources::ResourceId::of(
        "apps",
        "deployments",
    )));
    press_on(&mut ui, &deployments, KeyInput::char("j"));
    assert!(!press_on(&mut ui, &deployments, KeyInput::char("w")).handled);
    assert!(ui.detail.is_none());
}

/// ⌘⌫ and `⇧F` act on the object of the drawer when it has the focus, as on its row:
/// they only ask the host.
#[test]
fn command_backspace_and_shift_f_ask_for_the_object_of_the_drawer() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    press(&mut ui, &view, key(KeyName::Enter));
    assert_eq!(ui.focus, Region::Detail);
    let first = row(&view, 0);
    let delete = KeyInput {
        command: true,
        ..KeyInput::plain(KeyName::Backspace)
    };
    let forward = KeyInput {
        shift: true,
        ..KeyInput::char("F")
    };
    assert_eq!(
        sent(&press(&mut ui, &view, delete)),
        vec![kd_ui_dioxus::protected::delete_request(&first)]
    );
    assert_eq!(
        sent(&press(&mut ui, &view, forward)),
        vec![Command::RequestPortForward {
            object: first,
            remote_port: None,
            local_port: None,
        }]
    );
    assert_eq!(ui.focus, Region::Detail, "the focus stays in the drawer");
}

/// An overlay that a change closes without saying where the focus goes gives it back
/// to the region of the state (the window then falls back on `.app` when that element
/// is gone): the focus never stays on an element that left the page.
#[test]
fn an_overlay_closed_without_a_focus_move_gives_the_focus_back() {
    use kd_ui_dioxus::ui::refocus_after_overlay;
    let before = UiState {
        more_menu: true,
        ..UiState::default()
    };
    let mut after = before.clone();
    after.more_menu = false;
    let mut effects = Vec::new();
    refocus_after_overlay(&before, &after, &mut effects);
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::Table)]);
    // A change that says where the focus goes keeps it.
    let mut effects = vec![Effect::Focus(FocusTarget::Sidebar)];
    refocus_after_overlay(&before, &after, &mut effects);
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::Sidebar)]);
    // The issue pane closed by a screen switch: the region of the state.
    let mut before = fixture::issues_ui();
    before.window.width = 1440.0;
    before.focus = Region::Chain;
    assert!(before.pane_visible());
    let mut after = before.clone();
    after.show_screen(Screen::Overview);
    let mut effects = Vec::new();
    refocus_after_overlay(&before, &after, &mut effects);
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::Table)]);
    // Nothing closed: nothing added.
    let mut effects = Vec::new();
    refocus_after_overlay(&after, &after, &mut effects);
    assert!(effects.is_empty());
    // The scale dialog closed (its field held the focus; a refusal of the host is a
    // toast, with no popup to take it): the region of the state too.
    let mut before = UiState::default();
    let _ = kd_ui_dioxus::protected::open_scale(
        &mut before,
        &kd_ui_dioxus::protected::fixture::deployment(),
    );
    let mut after = before.clone();
    after.protected.scale = None;
    let mut effects = Vec::new();
    refocus_after_overlay(&before, &after, &mut effects);
    assert_eq!(effects, vec![Effect::Focus(FocusTarget::Table)]);
}

/// The column chooser opens beside a drawer (`c` in the rows): the list and its filter
/// row stay drawn. Under a wide drawer the list is gone, and so is its chooser.
#[test]
fn c_opens_the_column_chooser_beside_a_drawer() {
    let view = pods();
    let mut ui = UiState::default();
    press(&mut ui, &view, KeyInput::char("j"));
    press(&mut ui, &view, key(KeyName::Enter));
    press(&mut ui, &view, KeyInput::command_digit(2));
    assert!(ui.detail.is_some() && ui.focus == Region::Table);
    assert!(press(&mut ui, &view, KeyInput::char("c")).handled);
    assert!(
        ui.columns.menu.is_some(),
        "the chooser opens beside the drawer"
    );
    ui.columns.menu = None;
    // Wide, the list is not drawn: no chooser.
    press(&mut ui, &view, KeyInput::char("z"));
    assert!(ui.list_covered());
    kd_ui_dioxus::columns::open_menu(&mut ui);
    assert_eq!(ui.columns.menu, None);
}

/// A Pod drawer over a screen without its list (Issues: `s` or the row menu on an
/// issue; the dashboard): j/k in the drawer never walk the hidden Pods list, and
/// Escape in the content region closes the drawer first, as in a list.
#[test]
fn a_drawer_over_issues_or_the_dashboard_stays_put_and_escape_closes_it() {
    let view = pods();
    for screen in [Screen::Issues, Screen::Overview] {
        let mut ui = UiState::default();
        ui.show_screen(screen);
        let pod = row(&view, 1);
        kd_ui_dioxus::keys::open_detail(&mut ui, TableId::Pods, pod.clone(), DetailTab::Overview);
        assert_eq!(ui.focus, Region::Detail);
        for name in ["j", "k"] {
            let outcome = press(&mut ui, &view, KeyInput::char(name));
            assert!(sent(&outcome).is_empty(), "{screen:?} {name}: nothing sent");
            assert_eq!(
                shown(&ui),
                Some((&pod, DetailTab::Overview)),
                "{screen:?} {name}: the drawer stays on its Pod"
            );
        }
        // In the content region (⌘2), Escape closes the drawer and keeps the focus there.
        press(&mut ui, &view, KeyInput::command_digit(2));
        assert_eq!(ui.focus, Region::Table);
        let outcome = press(&mut ui, &view, key(KeyName::Escape));
        assert!(outcome.handled && ui.detail.is_none(), "{screen:?}");
        assert_eq!(sent(&outcome), vec![Command::CloseDetail], "{screen:?}");
        assert_eq!(ui.focus, Region::Table, "{screen:?}");
    }
}
