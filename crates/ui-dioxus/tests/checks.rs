//! The checked rows on the reducer (V10): what a click, `x`, ⇧↑ ⇧↓, ⌘A and Escape change,
//! what the list draws until the core answers, and which objects ⌘⌫, the bar and the menu
//! of a row act on. The current row and the checked rows never get confused.

use kd_api::group::GroupAction;
use kd_api::rows::PodRow;
use kd_api::view::{CheckChange, TableId, TableSnapshot};
use kd_api::{Command, ObjectKey};
use kd_ui_dioxus::actions::ObjectAction;
use kd_ui_dioxus::checks::{self, HeaderBox, RowPress};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::{Effect, KeyContext, KeyInput, KeyName, KeyOutcome, handle_key};
use kd_ui_dioxus::state::{Region, UiState};

/// The Pods list, no row selected, none checked.
fn view() -> TableSnapshot<PodRow> {
    let mut view = fixture::screen_two_pods();
    view.selected = None;
    view.checks = Default::default();
    view
}

fn press_in(
    ui: &mut UiState,
    view: &TableSnapshot<PodRow>,
    input: KeyInput,
    dialog_open: bool,
) -> KeyOutcome {
    handle_key(
        ui,
        &input,
        &KeyContext {
            table: view,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: false,
            chain_steps: &[],
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            edit_block: None,
            dialog_open,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
            namespace_token: false,
            kinds: &kd_api::resources::KindList::default(),
        },
    )
}

fn press(ui: &mut UiState, view: &TableSnapshot<PodRow>, input: KeyInput) -> Vec<Effect> {
    press_in(ui, view, input, false).effects
}

fn shift(key: KeyName) -> KeyInput {
    KeyInput {
        shift: true,
        ..KeyInput::plain(key)
    }
}

fn command(key: KeyName) -> KeyInput {
    KeyInput {
        command: true,
        ..KeyInput::plain(key)
    }
}

fn command_a() -> KeyInput {
    command(KeyName::Char("a".to_string()))
}

fn key_of(view: &TableSnapshot<PodRow>, index: usize) -> ObjectKey {
    view.rows.get(index).expect("a row").key.clone()
}

/// The indexes of the rows drawn checked.
fn drawn(ui: &UiState, view: &TableSnapshot<PodRow>) -> Vec<usize> {
    let checks = ui.pods.checks(&view.checks);
    (0..view.rows.len())
        .filter(|index| checks.contains(&key_of(view, *index)))
        .collect()
}

fn current(ui: &UiState, view: &TableSnapshot<PodRow>) -> Option<ObjectKey> {
    ui.pods.displayed_selection(view.selected.as_ref())
}

/// The core applies every change among `effects` and publishes a view; the UI reads it.
/// Returns what the UI then sends.
fn answer(
    ui: &mut UiState,
    view: &mut TableSnapshot<PodRow>,
    effects: &[Effect],
) -> Option<Effect> {
    for effect in effects {
        let Effect::Send {
            command: Command::CheckRows { serial, change, .. },
            ..
        } = effect
        else {
            continue;
        };
        let checks = &mut view.checks;
        checks.serial = *serial;
        match change {
            CheckChange::Check { keys } => {
                keys.iter()
                    .for_each(|key| checks.keys.insert_mut(key.clone()));
            }
            CheckChange::Uncheck { keys } => {
                keys.iter().for_each(|key| {
                    checks.keys.remove_mut(key);
                });
            }
            CheckChange::Shown { checked } => {
                for row in view.rows.iter() {
                    if *checked {
                        checks.keys.insert_mut(row.key.clone());
                    } else {
                        checks.keys.remove_mut(&row.key);
                    }
                }
            }
            CheckChange::Clear => checks.keys = Default::default(),
        }
        checks.all_shown = view.rows.iter().all(|row| checks.keys.contains(&row.key));
    }
    view.view_gen += 1;
    kd_ui_dioxus::group::reconcile(ui, view)
}

/// The Pods list with the rows at `indexes` checked, the core up to date, and the row at
/// `selected` current.
fn checked(indexes: &[usize], selected: Option<usize>) -> (UiState, TableSnapshot<PodRow>) {
    let mut view = view();
    for index in indexes {
        view.checks.keys.insert_mut(key_of(&view, *index));
    }
    view.selected = selected.map(|index| key_of(&view, index));
    let mut ui = UiState::default();
    ui.pods.viewport_height = 700.0;
    (ui, view)
}

/// The commands among `effects`, less the checks.
fn asked(effects: &[Effect]) -> Vec<Command> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } if !matches!(command, Command::CheckRows { .. }) => {
                Some(command.clone())
            }
            _ => None,
        })
        .collect()
}

fn group_request(action: GroupAction) -> Command {
    Command::RequestGroupAction {
        table: TableId::Pods,
        action,
    }
}

const BOX: RowPress = RowPress {
    on_box: true,
    command: false,
    shift: false,
};

const WITH_COMMAND: RowPress = RowPress {
    on_box: false,
    command: true,
    shift: false,
};

const WITH_SHIFT: RowPress = RowPress {
    on_box: false,
    command: false,
    shift: true,
};

/// A click on the row at `index`; the core answers.
fn click(ui: &mut UiState, view: &mut TableSnapshot<PodRow>, index: usize, press: RowPress) {
    let key = key_of(view, index);
    let effects = checks::click(ui, view, index, key, press).expect("a click that checks");
    assert!(
        effects.iter().all(|effect| matches!(
            effect,
            Effect::Send {
                command: Command::CheckRows { .. },
                ..
            }
        )),
        "a click that checks does nothing else: {effects:?}"
    );
    answer(ui, view, &effects);
}

#[test]
fn a_box_a_command_click_and_a_shift_click_check_and_leave_the_current_row() {
    let (mut ui, mut view) = checked(&[], Some(9));
    click(&mut ui, &mut view, 2, BOX);
    click(&mut ui, &mut view, 5, WITH_COMMAND);
    assert_eq!(drawn(&ui, &view), [2, 5]);
    // From the last row toggled, either way; the rows between take its state.
    click(&mut ui, &mut view, 7, WITH_SHIFT);
    assert_eq!(drawn(&ui, &view), [2, 5, 6, 7]);
    click(&mut ui, &mut view, 6, BOX);
    click(&mut ui, &mut view, 4, WITH_SHIFT);
    assert_eq!(drawn(&ui, &view), [2, 7], "unchecked from an unchecked row");
    assert_eq!(current(&ui, &view), Some(key_of(&view, 9)));
    assert!(ui.detail.is_none(), "no drawer opens");
    // Without a first row, it is a toggle.
    let (mut ui, mut view) = checked(&[], None);
    click(&mut ui, &mut view, 7, WITH_SHIFT);
    assert_eq!(drawn(&ui, &view), [7]);
    // A plain click selects, as ever.
    let key = key_of(&view, 1);
    assert_eq!(
        checks::click(&mut ui, &view, 1, key, RowPress::default()),
        None
    );
}

#[test]
fn x_toggles_the_current_row_once_per_press() {
    let (mut ui, mut view) = checked(&[], None);
    assert!(
        press(&mut ui, &view, KeyInput::char("x")).is_empty(),
        "no current row"
    );
    view.selected = Some(key_of(&view, 3));
    let effects = press(&mut ui, &view, KeyInput::char("x"));
    assert_eq!(drawn(&ui, &view), [3], "drawn before the core answers");
    answer(&mut ui, &mut view, &effects);
    assert!(ui.pods.pending_checks.is_empty());
    let held = KeyInput {
        repeat: true,
        ..KeyInput::char("x")
    };
    assert!(press(&mut ui, &view, held).is_empty());
    assert_eq!(drawn(&ui, &view), [3], "a key held down does not flicker");
    let effects = press(&mut ui, &view, KeyInput::char("x"));
    answer(&mut ui, &mut view, &effects);
    assert!(drawn(&ui, &view).is_empty());
}

#[test]
fn the_shift_arrows_check_as_they_go_and_uncheck_as_they_come_back() {
    let (mut ui, mut view) = checked(&[], Some(4));
    for (key, rows, reached) in [
        (KeyName::ArrowDown, &[4, 5][..], 5),
        (KeyName::ArrowDown, &[4, 5, 6], 6),
        (KeyName::ArrowUp, &[4, 5], 5),
        (KeyName::ArrowUp, &[4], 4),
        (KeyName::ArrowUp, &[3, 4], 3),
        (KeyName::ArrowDown, &[4], 4),
    ] {
        let effects = press(&mut ui, &view, shift(key));
        assert_eq!(drawn(&ui, &view), rows);
        assert_eq!(current(&ui, &view), Some(key_of(&view, reached)));
        answer(&mut ui, &mut view, &effects);
        assert_eq!(drawn(&ui, &view), rows, "the core holds what was drawn");
    }
    // The end of the list: nothing moves, nothing is checked.
    let last = view.rows.len() - 1;
    let (mut ui, view) = checked(&[], Some(last));
    assert!(press(&mut ui, &view, shift(KeyName::ArrowDown)).is_empty());
    assert!(drawn(&ui, &view).is_empty());
}

#[test]
fn command_a_checks_every_row_shown_and_the_box_of_the_header_follows() {
    let (mut ui, mut view) = checked(&[1], Some(0));
    assert_eq!(ui.pods.checks(&view.checks).header(), HeaderBox::Some);
    let effects = press(&mut ui, &view, command_a());
    assert_eq!(drawn(&ui, &view).len(), view.rows.len(), "at once");
    assert_eq!(ui.pods.checks(&view.checks).header(), HeaderBox::All);
    answer(&mut ui, &mut view, &effects);
    assert_eq!(ui.pods.checks(&view.checks).header(), HeaderBox::All);
    let effects = checks::toggle_shown(&mut ui, &view);
    answer(&mut ui, &mut view, &effects);
    assert_eq!(ui.pods.checks(&view.checks).header(), HeaderBox::None);
    assert!(drawn(&ui, &view).is_empty());
}

#[test]
fn escape_goes_back_to_the_list_then_clears_the_checks_then_the_filter() {
    let (mut ui, mut view) = checked(&[1, 2], Some(1));
    ui.detail = fixture::detail_ui(key_of(&view, 1), kd_api::detail::DetailTab::Overview).detail;
    ui.focus = Region::Table;
    ui.pods.filter_draft = "api".to_string();
    // From the detail, back to the list, the rows still checked.
    press(&mut ui, &view, KeyInput::plain(KeyName::Escape));
    assert!(ui.detail.is_none());
    assert_eq!(drawn(&ui, &view).len(), 2, "one step at a time");
    let effects = press(&mut ui, &view, KeyInput::plain(KeyName::Escape));
    assert!(drawn(&ui, &view).is_empty());
    answer(&mut ui, &mut view, &effects);
    assert!(view.checks.keys.is_empty(), "the hidden rows too");
    assert_eq!(ui.pods.filter_draft, "api");
    press(&mut ui, &view, KeyInput::plain(KeyName::Escape));
    assert!(ui.pods.filter_draft.is_empty());
}

#[test]
fn no_key_checks_a_row_under_a_dialog_from_the_drawer_or_from_the_filter() {
    let keys = || [KeyInput::char("x"), command_a(), shift(KeyName::ArrowDown)];
    for input in keys() {
        let (mut ui, view) = checked(&[], Some(1));
        press_in(&mut ui, &view, input.clone(), true);
        assert!(drawn(&ui, &view).is_empty(), "a dialog: {input:?}");
        ui.detail =
            fixture::detail_ui(key_of(&view, 1), kd_api::detail::DetailTab::Overview).detail;
        ui.focus = Region::Detail;
        press(&mut ui, &view, input.clone());
        assert!(drawn(&ui, &view).is_empty(), "the drawer: {input:?}");
        ui.focus = Region::Table;
        ui.pods.filter_focused = true;
        press(&mut ui, &view, input.clone());
        assert!(drawn(&ui, &view).is_empty(), "the filter: {input:?}");
    }
}

#[test]
fn a_change_the_core_never_applies_is_given_up_with_the_action_that_waited() {
    let (mut ui, mut view) = checked(&[1, 2], Some(1));
    let effects = press(&mut ui, &view, KeyInput::char("x"));
    assert_eq!(effects.len(), 1);
    assert_eq!(drawn(&ui, &view), [2]);
    ui.pods.check_anchor = None;
    let three = key_of(&view, 3);
    checks::toggle(&mut ui, &view, three);
    assert!(
        kd_ui_dioxus::group::request(&mut ui, &view, GroupAction::Delete).is_empty(),
        "not asked while the core holds something else than the list draws"
    );
    for _ in 0..20 {
        assert_eq!(answer(&mut ui, &mut view, &[]), None, "never asked");
    }
    assert_eq!(drawn(&ui, &view), [1, 2], "the published set is the truth");
    assert_eq!(ui.protected.group.wanted, None);
}

#[test]
fn command_backspace_hits_the_group_only_from_a_checked_row() {
    let delete = command(KeyName::Backspace);
    let group = group_request(GroupAction::Delete);
    // The current row is checked, or there is none: the group.
    for selected in [Some(2), None] {
        let (mut ui, view) = checked(&[1, 2], selected);
        assert_eq!(
            asked(&press(&mut ui, &view, delete.clone())),
            std::slice::from_ref(&group)
        );
    }
    // It is not checked: that row alone, whatever is checked.
    let single = |index: usize, ui: &mut UiState, view: &TableSnapshot<PodRow>| {
        let asked = asked(&press(ui, view, delete.clone()));
        let key = key_of(view, index);
        assert!(
            matches!(asked.as_slice(), [Command::RequestProtectedAction { action }]
                if action.object() == &key),
            "{asked:?}"
        );
    };
    let (mut ui, view) = checked(&[1, 2], Some(5));
    single(5, &mut ui, &view);
    // One row checked is no group: the current row, checked or not.
    let (mut ui, view) = checked(&[1], Some(5));
    single(5, &mut ui, &view);
    let (mut ui, view) = checked(&[1], Some(1));
    single(1, &mut ui, &view);
    // From the drawer: its object, even when it is one of the checked rows.
    let (mut ui, view) = checked(&[1, 2], Some(1));
    ui.detail = fixture::detail_ui(key_of(&view, 1), kd_api::detail::DetailTab::Overview).detail;
    ui.focus = Region::Detail;
    single(1, &mut ui, &view);
}

#[test]
fn a_group_action_waits_for_the_checks_the_list_already_draws() {
    let (mut ui, mut view) = checked(&[1, 2], Some(1));
    let three = key_of(&view, 3);
    let effects = checks::toggle(&mut ui, &view, three);
    let delete = command(KeyName::Backspace);
    assert!(asked(&press(&mut ui, &view, delete)).is_empty());
    let sent = answer(&mut ui, &mut view, &effects).expect("asked once the core holds the three");
    assert_eq!(asked(&[sent]), [group_request(GroupAction::Delete)]);
    assert_eq!(answer(&mut ui, &mut view, &[]), None, "once");
}

#[test]
fn the_menu_is_the_one_of_the_group_only_on_a_checked_row() {
    let menu = |checked_rows: &[usize], selected: usize| {
        let (mut ui, view) = checked(checked_rows, Some(selected));
        press(&mut ui, &view, shift(KeyName::F10));
        let menu = ui.row_menu.clone().expect("the menu of the current row");
        assert_eq!(menu.key, key_of(&view, selected));
        let effects = kd_ui_dioxus::row_menu::run(&mut ui, ObjectAction::Delete, &view);
        assert!(ui.row_menu.is_none());
        (menu.group, asked(&effects))
    };
    let (group, asked) = menu(&[1, 2], 2);
    assert!(group);
    assert_eq!(asked, [group_request(GroupAction::Delete)]);
    for (rows, selected) in [(&[1, 2][..], 5), (&[1], 1), (&[], 1)] {
        let (group, asked) = menu(rows, selected);
        assert!(!group, "{rows:?} {selected}");
        assert!(
            matches!(asked.as_slice(), [Command::RequestProtectedAction { .. }]),
            "{asked:?}"
        );
    }
}

#[test]
fn the_menu_of_a_group_closes_when_its_rows_are_not_checked_any_more() {
    let (mut ui, mut view) = checked(&[1, 2], Some(1));
    press(&mut ui, &view, shift(KeyName::F10));
    assert!(ui.row_menu.is_some());
    let gone = key_of(&view, 2);
    view.checks.keys.remove_mut(&gone);
    answer(&mut ui, &mut view, &[]);
    assert!(ui.row_menu.is_none(), "its first line would count two");
}

#[test]
fn the_names_are_copied_in_the_order_of_the_list_the_hidden_ones_last() {
    let (mut ui, mut view) = checked(&[4, 1], None);
    let hidden = ObjectKey::namespaced(kd_api::Kind::Pod, "a", "a-hidden\u{202e}");
    view.checks.keys.insert_mut(hidden);
    view.checks.hidden = 1;
    let effects = kd_ui_dioxus::group::run(&mut ui, &view, ObjectAction::CopyName);
    let [Effect::CopyNames(names)] = effects.as_slice() else {
        panic!("one copy: {effects:?}");
    };
    let names: Vec<&str> = names.lines().collect();
    assert_eq!(names.len(), 3);
    assert_eq!(names[0], key_of(&view, 1).name);
    assert_eq!(names[1], key_of(&view, 4).name);
    assert!(names[2].starts_with("a-hidden") && !names[2].contains('\u{202e}'));
}

#[test]
fn a_key_leaves_the_current_row_above_the_bar() {
    // Ten rows of 34 px are seen; the bar covers the last two.
    let (mut ui, view) = checked(&[0, 1], Some(6));
    ui.pods.viewport_height = 340.0;
    let effects = press(&mut ui, &view, KeyInput::char("j"));
    let revealed = effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::RevealRow {
                table: TableId::Pods,
                index: 7
            }
        )
    });
    assert!(revealed, "{effects:?}");
    // The row under the bar when the first check makes it come.
    let (mut ui, view) = checked(&[], Some(9));
    ui.pods.viewport_height = 340.0;
    let effects = press(&mut ui, &view, KeyInput::char("x"));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::RevealRow { index: 9, .. }))
    );
}
