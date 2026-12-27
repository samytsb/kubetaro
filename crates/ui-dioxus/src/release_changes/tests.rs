use kd_api::helm_change::HelmProgram;

use super::*;
use crate::actions::{ObjectAction, block, of_held};
use crate::edit::{discard, hold_leave, keep_editing, leaving};
use crate::fixture::helm::{detail, detail_over_list, release, summary};
use crate::fixture::helm_change::{
    CHANGE, LATEST, base, operation, rollback, rollback_review, upgrade, upgrade_review, values,
    versions, view,
};
use crate::source::Source;

fn escape() -> KeyInput {
    KeyInput::plain(KeyName::Escape)
}

/// The page of the release, with nothing prepared.
fn opened() -> UiState {
    detail_over_list(None).1
}

/// The page with `wanted` started, and a host that nobody answers.
fn started(wanted: Wanted) -> (ReleaseChanges, UiState) {
    let host = ReleaseChanges::default();
    let mut ui = opened();
    let table = ui.active_table();
    start(&mut ui, table, release(), wanted);
    follow(&host, &mut ui, Some(&detail()));
    (host, ui)
}

fn shown(ui: &UiState) -> &ChangeUi {
    change(ui).expect("a change on the page")
}

/// The editor of an upgrade, as the host answers; `kept`: whether its chart can be used again.
fn editing(kept: KeptChart) -> (ReleaseChanges, UiState) {
    let (host, mut ui) = started(Wanted::Upgrade);
    let step = ChangeStep::Editing { problem: None };
    host.draw_view(view(ChangeGoal::Upgrade, step, kept));
    follow(&host, &mut ui, Some(&detail()));
    (host, ui)
}

/// "Abandonner" in the dialog.
fn abandon(ui: &mut UiState) {
    let (leave, _) = discard(ui).expect("a change is held");
    *ui = leave.next;
}

fn typed(ui: &mut UiState) {
    input(ui, values().replace("replicas: 4", "replicas: 6"));
}

#[test]
fn it_counts_the_lines_that_changed() {
    assert_eq!(changed_lines("a\nb\nc", "a\nb\nc"), 0);
    assert_eq!(changed_lines("a\nb\nc", "a\nB\nc"), 1);
    assert_eq!(changed_lines("a\nb\nc", "a\nc"), 1);
    assert_eq!(changed_lines("a\nc", "a\nb\nc"), 1);
    assert_eq!(changed_lines("a\nb\nc\nd", "A\nb\nc\nD"), 2);
    assert_eq!(changed_lines("", "a\nb"), 2);
    // A text too long to be compared line by line counts what is between.
    let long = |first: &str| format!("{first}\n{}{first}", "same\n".repeat(1_100));
    assert_eq!(changed_lines(&long("a"), &long("b")), 1_102);
}

#[test]
fn a_release_has_its_actions_once_helm_is_found() {
    let (fixture, _) = detail_over_list(None);
    let host = fixture.releases.clone();
    let source = Source::fixture(fixture);
    let offered = || of_held(&source.frame(), None, &release());
    assert_eq!(offered(), [ObjectAction::CopyName]);
    host.draw_program(HelmProgram::Missing);
    assert_eq!(offered(), [ObjectAction::CopyName]);
    host.draw_program(HelmProgram::Found);
    let all = [
        ObjectAction::Upgrade,
        ObjectAction::Rollback,
        ObjectAction::CopyName,
    ];
    assert_eq!(offered(), all);
    // One change at a time.
    let blocked = |action| {
        block(&source.frame(), &Default::default(), &release(), action).map(|(code, _)| code)
    };
    assert_eq!(blocked(ObjectAction::Upgrade), None);
    host.draw_operation(operation(ChangeGoal::Upgrade, OperationState::Running));
    for action in [ObjectAction::Upgrade, ObjectAction::Rollback] {
        assert_eq!(blocked(action), Some(kd_api::Code::ProtectedReleaseBusy));
    }
    assert_eq!(blocked(ObjectAction::CopyName), None);
}

#[test]
fn a_roll_back_starts_from_the_last_revision_that_worked() {
    assert_eq!(default_target(&summary()), Some(12));
    let mut history = summary();
    history.history.truncate(2);
    // The only older one failed: it can still be read, and the page shows its status.
    assert_eq!(default_target(&history), Some(13));
    history.history.truncate(1);
    assert_eq!(default_target(&history), None);

    let (host, ui) = started(Wanted::Rollback { to: None });
    let asked = host.view().expect("the host reads it");
    assert_eq!(
        (asked.from, asked.goal),
        (LATEST, ChangeGoal::Rollback { to: 12 })
    );
    assert_eq!(asked.step, ChangeStep::Reading);
    assert_eq!(shown(&ui).view.as_ref(), Some(&asked));
}

#[test]
fn another_revision_is_compared_when_it_is_picked() {
    let (host, mut ui) = started(Wanted::Rollback { to: Some(12) });
    let before = host.view().map(|view| view.id);
    pick_revision(&mut ui, 12);
    follow(&host, &mut ui, Some(&detail()));
    assert_eq!(host.view().map(|view| view.id), before, "the same one");
    pick_revision(&mut ui, 11);
    follow(&host, &mut ui, Some(&detail()));
    let asked = host.view().expect("the host reads it");
    assert_eq!(asked.goal, ChangeGoal::Rollback { to: 11 });
}

#[test]
fn a_newer_revision_starts_the_page_again_unless_something_was_typed() {
    let mut newer = detail();
    if let DetailSummary::Resource(shown) = &mut newer.summary
        && let Some(history) = shown.release.as_mut()
    {
        let mut last = history.history[0].clone();
        last.revision = LATEST + 1;
        history.history.insert(0, last);
    }
    let (host, mut ui) = editing(KeptChart::Whole);
    follow(&host, &mut ui, Some(&newer));
    assert_eq!(host.view().map(|view| view.from), Some(LATEST + 1));
    let (host, mut ui) = editing(KeptChart::Whole);
    typed(&mut ui);
    follow(&host, &mut ui, Some(&newer));
    assert_eq!(host.view().map(|view| view.from), Some(LATEST));
    assert_eq!(shown(&ui).draft.lines, 1);
}

#[test]
fn the_editor_starts_from_the_values_and_from_a_chart_it_can_use() {
    let (_, ui) = editing(KeptChart::Whole);
    let draft = &shown(&ui).draft;
    assert_eq!(draft.text.as_str(), values());
    assert_eq!(draft.chart(), Some(ChartSource::Kept));
    assert!(!draft.changed());
    // Its dependencies are not in the release: the versions are looked for at once.
    let (host, mut ui) = editing(KeptChart::Depends(vec!["redis".to_string()]));
    assert_eq!(shown(&ui).draft.source, SourceKind::Repository);
    assert_eq!(shown(&ui).draft.chart(), None);
    assert!(shown(&ui).todo.is_empty());
    host.draw_versions(versions());
    follow(&host, &mut ui, Some(&detail()));
    assert!(shown(&ui).versions.found.is_some());
}

#[test]
fn a_chart_is_one_of_the_four_and_complete() {
    let mut draft = DraftUi::start(&Arc::new(base(KeptChart::Whole)));
    draft.source = SourceKind::Address;
    assert_eq!(draft.chart(), None);
    draft.reference = "  oci://registry.example.io/web ".to_string();
    draft.version = " 4.3.0 ".to_string();
    let address = ChartSource::Address {
        reference: "oci://registry.example.io/web".to_string(),
        version: "4.3.0".to_string(),
    };
    assert_eq!(draft.chart(), Some(address));
    assert!(draft.changed());
    draft.source = SourceKind::Local;
    assert_eq!(draft.chart(), None);
    draft.path = Some("/work/web".into());
    assert_eq!(draft.chart(), Some(ChartSource::Local("/work/web".into())));
}

#[test]
fn what_was_typed_prints_nowhere() {
    let (_, mut ui) = editing(KeptChart::Whole);
    input(&mut ui, "password: kd-typed-witness".to_string());
    set(&mut ui, |draft| {
        draft.reference = "https://me:kd-typed-witness@charts.example.io".to_string();
        draft.path = Some("/work/kd-typed-witness".into());
    });
    let printed = format!("{ui:?}");
    assert!(!printed.contains("kd-typed-witness"));
    assert!(!printed.contains(crate::fixture::helm::WITNESS));
}

#[test]
fn restoring_gives_the_values_back_and_keeps_the_chart() {
    let (_, mut ui) = editing(KeptChart::Whole);
    typed(&mut ui);
    choose(&mut ui, SourceKind::Repository);
    set(&mut ui, |draft| {
        draft.picked = Some(("example/web".to_string(), "4.3.0".to_string()));
    });
    assert_eq!(shown(&ui).draft.lines, 1);
    restore(&mut ui);
    let draft = &shown(&ui).draft;
    assert_eq!((draft.lines, draft.text.as_str()), (0, values().as_str()));
    assert!(draft.picked.is_some() && draft.changed());
}

#[test]
fn nothing_is_typed_while_helm_simulates() {
    let (host, mut ui) = editing(KeptChart::Whole);
    host.draw_view(upgrade(ChangeStep::Checking));
    follow(&host, &mut ui, Some(&detail()));
    typed(&mut ui);
    choose(&mut ui, SourceKind::Local);
    assert!(!shown(&ui).draft.changed());
    assert_eq!(shown(&ui).draft.source, SourceKind::Kept);
}

#[test]
fn leaving_what_was_typed_asks_first() {
    let (host, mut ui) = editing(KeptChart::Whole);
    typed(&mut ui);
    // Another screen: held.
    let before = ui.clone();
    let mut next = ui.clone();
    next.detail = None;
    assert!(hold_leave(&before, &mut next, &mut Vec::new()));
    assert_eq!(leaving(&next), Some(&release()));
    keep_editing(&mut next);
    assert_eq!(leaving(&next), None);
    assert_eq!(shown(&next).draft.lines, 1);
    // The upgrade of another release: what it starts is kept for after the answer.
    let mut next = ui.clone();
    let table = next.active_table();
    let other = kd_api::helm::release_key("data", "clickhouse");
    start(&mut next, table, other.clone(), Wanted::Upgrade);
    assert!(hold_leave(&before, &mut next, &mut Vec::new()));
    abandon(&mut next);
    assert_eq!(next.detail.as_ref().map(|open| &open.key), Some(&other));
    assert!(change(&next).is_some());
    // Escape gives the focus back first, then asks.
    focused(&mut ui, true);
    key(&mut ui, &escape());
    assert_eq!(leaving(&ui), None);
    key(&mut ui, &escape());
    assert_eq!(leaving(&ui), Some(&release()));
    abandon(&mut ui);
    assert!(change(&ui).is_none());
    follow(&host, &mut ui, Some(&detail()));
    assert_eq!(host.view(), None, "the host forgot the values");
}

#[test]
fn cancelling_does_not_ask() {
    let (_, mut ui) = editing(KeptChart::Whole);
    typed(&mut ui);
    let before = ui.clone();
    let mut effects = cancel(&mut ui);
    assert!(!hold_leave(&before, &mut ui, &mut effects));
    assert!(change(&ui).is_none());
}

#[test]
fn starting_again_keeps_what_was_typed() {
    let (_, mut ui) = editing(KeptChart::Whole);
    typed(&mut ui);
    let table = ui.active_table();
    start(&mut ui, table, release(), Wanted::Upgrade);
    assert_eq!(shown(&ui).draft.lines, 1);
    start(&mut ui, table, release(), Wanted::Rollback { to: None });
    assert_eq!(leaving(&ui), Some(&release()));
    abandon(&mut ui);
    assert_eq!(shown(&ui).wanted, Wanted::Rollback { to: None });
}

/// The host gives a change its number when the work starts, before its review.
#[test]
fn the_first_object_that_changes_is_unfolded() {
    type Draw = fn(ChangeStep) -> ChangeView;
    let cases: [(Wanted, Draw, [ChangeStep; 2]); 2] = [
        (
            Wanted::Upgrade,
            upgrade,
            [
                ChangeStep::Checking,
                ChangeStep::Reviewed(Arc::new(upgrade_review())),
            ],
        ),
        (
            Wanted::Rollback { to: Some(12) },
            rollback,
            [
                ChangeStep::Reading,
                ChangeStep::Reviewed(Arc::new(rollback_review())),
            ],
        ),
    ];
    for (wanted, draw, [before, reviewed]) in cases {
        let (host, mut ui) = started(wanted);
        host.draw_view(draw(before));
        follow(&host, &mut ui, Some(&detail()));
        host.draw_view(draw(reviewed.clone()));
        follow(&host, &mut ui, Some(&detail()));
        assert_eq!(shown(&ui).open, [0], "{wanted:?}");
        // What the user folds stays folded while it is on screen.
        toggle(&mut ui, 1);
        toggle(&mut ui, 0);
        host.draw_view(draw(reviewed));
        follow(&host, &mut ui, Some(&detail()));
        assert_eq!(shown(&ui).open, [1], "{wanted:?}");
    }
}

#[test]
fn escape_goes_back_to_the_editor_from_what_changes() {
    let (host, mut ui) = editing(KeptChart::Whole);
    typed(&mut ui);
    let review = ChangeStep::Reviewed(Arc::new(upgrade_review()));
    host.draw_view(upgrade(review));
    follow(&host, &mut ui, Some(&detail()));
    key(&mut ui, &escape());
    assert_eq!(shown(&ui).todo, [Ask::Back]);
    host.draw_view(upgrade(ChangeStep::Editing { problem: None }));
    follow(&host, &mut ui, Some(&detail()));
    assert!(shown(&ui).edits());
    assert_eq!(shown(&ui).draft.lines, 1);
}

#[test]
fn the_popup_is_asked_only_for_what_was_shown() {
    let (host, mut ui) = editing(KeptChart::Whole);
    assert_eq!(request(&ui), None);
    let review = ChangeStep::Reviewed(Arc::new(upgrade_review()));
    host.draw_view(upgrade(review));
    follow(&host, &mut ui, Some(&detail()));
    let Some(Command::RequestProtectedAction { action }) = request(&ui) else {
        panic!("the popup of the upgrade");
    };
    assert_eq!(
        action,
        crate::fixture::helm_change::action(ChangeGoal::Upgrade, false)
    );
    let (host, mut ui) = started(Wanted::Rollback { to: Some(12) });
    let review = ChangeStep::Reviewed(Arc::new(rollback_review()));
    host.draw_view(rollback(review));
    follow(&host, &mut ui, Some(&detail()));
    let Some(Command::RequestProtectedAction { action }) = request(&ui) else {
        panic!("the popup of the roll back");
    };
    let goal = ChangeGoal::Rollback { to: 12 };
    assert_eq!(action, crate::fixture::helm_change::action(goal, false));
}

#[test]
fn the_page_gives_its_place_back_once_helm_runs() {
    let (host, mut ui) = editing(KeptChart::Whole);
    // What the host does when `helm` starts.
    host.forget();
    follow(&host, &mut ui, Some(&detail()));
    assert!(change(&ui).is_none());
}

#[test]
fn an_end_is_told_once_and_a_failure_stays_on_its_page() {
    let told = |toast: Option<Toast>| match toast {
        Some(Toast::Release { text, .. }) => Some(text),
        _ => None,
    };
    let host = ReleaseChanges::default();
    let mut ui = opened();
    host.draw_operation(operation(ChangeGoal::Upgrade, OperationState::Running));
    assert_eq!(tell(&host, &mut ui), None);
    host.draw_operation(operation(ChangeGoal::Upgrade, OperationState::Done));
    assert_eq!(told(tell(&host, &mut ui)), Some(keys::TOAST_UPGRADED));
    assert!(host.operations().is_empty());
    assert_eq!(tell(&host, &mut ui), None);

    let failed = || OperationState::Failed {
        problem: ChangeProblem::Said(None),
        reverted: false,
    };
    // Its page shows it: no toast.
    host.draw_operation(operation(ChangeGoal::Upgrade, failed()));
    assert_eq!(tell(&host, &mut ui), None);
    assert_eq!(host.operations().len(), 1);
    host.close(CHANGE);
    assert_eq!(tell(&host, &mut ui), None);
    assert!(ui.changes_told.is_empty());
    // Another page: a toast, once, and the page of the release still has it.
    ui.detail = None;
    host.draw_operation(operation(ChangeGoal::Rollback { to: 12 }, failed()));
    assert_eq!(told(tell(&host, &mut ui)), Some(keys::TOAST_FAILED));
    assert_eq!(tell(&host, &mut ui), None);
    assert_eq!(host.operations().len(), 1);
}

/// One toast shows at a time: of the changes that end together, the failure is the one told.
#[test]
fn a_success_never_hides_a_failure() {
    let ended = |id: ChangeId, name: &str, state: OperationState| ReleaseOperation {
        id,
        release: kd_api::helm::release_key("data", name),
        ..operation(ChangeGoal::Upgrade, state)
    };
    // The host lists them by the name of the release.
    for (worked, failed) in [("a", "b"), ("b", "a")] {
        let host = ReleaseChanges::default();
        let mut ui = opened();
        host.draw_operation(ended(1, worked, OperationState::Done));
        let problem = ChangeProblem::Said(None);
        let state = OperationState::Failed {
            problem,
            reverted: false,
        };
        host.draw_operation(ended(2, failed, state));
        let Some(Toast::Release { text, name, .. }) = tell(&host, &mut ui) else {
            panic!("a toast");
        };
        assert_eq!((text, name.as_str()), (keys::TOAST_FAILED, failed));
        assert_eq!(tell(&host, &mut ui), None, "each is told once");
        assert_eq!(host.operations().len(), 1, "the failure stays on its page");
    }
}

#[test]
fn another_page_drops_the_change() {
    let (host, mut ui) = editing(KeptChart::Whole);
    ui.detail = crate::fixture::detail_ui(
        kd_api::helm::release_key("data", "clickhouse"),
        DetailTab::Overview,
    )
    .detail;
    follow(&host, &mut ui, Some(&detail()));
    assert_eq!(host.view(), None);
}
