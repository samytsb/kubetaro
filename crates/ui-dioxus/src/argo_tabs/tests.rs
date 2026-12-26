use kd_api::Kind;

use super::*;
use crate::fixture::argo::{depth, depth_elsewhere, depth_without_health, index, resource};
use crate::fixture::detail_ui;
use crate::protected::fixture::application;
use crate::state::{CLICK_GUARD, Clock};

fn names(rows: &[Row<'_>]) -> Vec<String> {
    rows.iter()
        .map(|row| format!("{} {}", row.resource.kind, row.resource.name))
        .collect()
}

/// The shop open on `tab`, with what the tab draws.
fn open(depth: &ApplicationDepth, tab: DetailTab) -> UiState {
    let mut ui = detail_ui(application(), tab);
    draw(&mut ui, depth);
    ui
}

/// What [`crate::ui::argo_tabs::note`] does before a key.
fn draw(ui: &mut UiState, depth: &ApplicationDepth) {
    let detail = ui.detail.as_mut().expect("a detail");
    detail.argo.drawn = match detail.tab {
        DetailTab::Resources => Drawn::Resources(
            shown(&rows(depth, &Seen::new()), &detail.argo)
                .iter()
                .map(|row| (Named::of(row.resource), row.resource.key.clone()))
                .collect(),
        ),
        _ => Drawn::Versions(
            depth
                .versions
                .iter()
                .map(|version| {
                    let why = refusal(depth, version).map(|code| (code, Params::new()));
                    (version.id, why)
                })
                .collect(),
        ),
    };
}

fn press(ui: &mut UiState, name: KeyName) -> KeyOutcome {
    key(ui, &KeyInput::plain(name), &KindList::default())
}

fn letter(ui: &mut UiState, letter: &str) -> KeyOutcome {
    key(ui, &KeyInput::char(letter), &KindList::default())
}

fn tabs_of(ui: &UiState) -> &ArgoTabs {
    &ui.detail.as_ref().expect("a detail").argo
}

#[test]
fn what_the_app_read_itself_moves_a_row_up_and_never_makes_it_healthy() {
    let depth = depth_without_health();
    let seen = seen(&depth, &index());
    assert_eq!(seen.len(), 2, "the Pod is not one of its resources");
    let rows = rows(&depth, &seen);
    assert_eq!(
        names(&rows)[..4],
        [
            "ExternalSecret shop-db",
            "Deployment old-exporter",
            "Service shop-cache",
            "ConfigMap shop-settings"
        ]
    );
    assert_eq!(rows.iter().filter(|row| row.to_watch()).count(), 4);
    let unknown = rows
        .iter()
        .find(|row| row.resource.kind == "StatefulSet")
        .expect("the StatefulSet");
    assert_eq!(
        (&unknown.state, unknown.severity),
        (&None, Severity::Unknown)
    );
}

#[test]
fn the_state_argo_cd_writes_is_the_one_shown() {
    assert!(seen(&depth(), &index()).is_empty());
    assert!(seen(&depth_elsewhere(), &index()).is_empty());
    let mut far = depth_without_health();
    for resource in &mut far.resources {
        resource.key = None;
    }
    assert!(seen(&far, &index()).is_empty(), "another cluster");
}

#[test]
fn a_state_the_app_holds_without_a_word_is_not_known() {
    let mut depth = ApplicationDepth::default();
    let secret = ObjectKey::namespaced(Kind::Secret, "shop", "db");
    depth.resources = vec![DeployedResource {
        key: Some(secret.clone()),
        ..resource("ConfigMap", "db", "Synced", None)
    }];
    let index = PaletteIndex {
        revision: 1,
        entries: vec![kd_shell::palette::PaletteEntry::new(
            secret,
            String::new(),
            Severity::Unknown,
        )],
    };
    assert!(seen(&depth, &index).is_empty());
}

#[test]
fn every_word_of_the_filter_must_be_there() {
    let depth = depth();
    let rows = rows(&depth, &Seen::new());
    let filtered = |filter: &str, watch: bool| {
        let tabs = ArgoTabs {
            filter: filter.to_string(),
            watch,
            ..ArgoTabs::default()
        };
        names(&shown(&rows, &tabs))
    };
    assert_eq!(filtered("", false).len(), 16);
    assert_eq!(filtered("  ", true).len(), 4);
    assert_eq!(filtered("DEGRADED", false), ["Deployment shop-api"]);
    assert_eq!(filtered("outofsync service", false), ["Service shop-cache"]);
    assert_eq!(filtered("shop-front", true), Vec::<String>::new());
}

#[test]
fn argo_cd_refuses_before_the_app_does() {
    let depth = depth();
    let version = |id| depth.version(id).expect("a version");
    assert_eq!(
        refusal(&depth, version(14)),
        Some(Code::WriteRevisionCurrent)
    );
    assert_eq!(refusal(&depth, version(12)), None);
    let mut auto = depth.clone();
    auto.auto_sync = true;
    assert_eq!(refusal(&auto, version(12)), Some(Code::WriteAutoSync));
    let old = DeployedVersion {
        sources: Vec::new(),
        ..version(12).clone()
    };
    assert_eq!(refusal(&depth, &old), Some(Code::WriteRevisionNoSource));
}

#[test]
fn a_click_names_its_version_and_leaves_the_prune_off() {
    let mut ui = UiState::default();
    let Some(Command::RequestProtectedAction { action }) = request_click(&ui, &application(), 12)
    else {
        panic!("a request");
    };
    assert!(action.has_valid_target());
    assert_eq!(
        action,
        ProtectedAction::RollBackApplication {
            object: application(),
            version: 12,
            prune: false,
        }
    );
    // The second click of the double click that opened the detail asks for nothing.
    ui = open(&depth(), DetailTab::History);
    let opened = std::time::Instant::now();
    ui.clock = Clock::Fixed(opened);
    ui.detail.as_mut().expect("a detail").opened_at = Some(opened);
    assert_eq!(request_click(&ui, &application(), 12), None);
    ui.clock = Clock::Fixed(opened + CLICK_GUARD);
    assert!(request_click(&ui, &application(), 12).is_some());
}

#[test]
fn the_keys_move_over_the_resources_and_open_one() {
    let depth = depth();
    let mut ui = open(&depth, DetailTab::Resources);
    ui.detail
        .as_mut()
        .expect("a detail")
        .argo
        .resources_at
        .height = 3.0 * ROW;
    letter(&mut ui, "j");
    press(&mut ui, KeyName::ArrowDown);
    let at = tabs_of(&ui).resource.clone().expect("a cursor");
    assert_eq!(at.name, "old-exporter");
    // The fourth row is under the area: it scrolls just enough.
    let outcome = letter(&mut ui, "j");
    assert_eq!(outcome.effects, [Effect::ScrollArgo(ROW)]);
    press(&mut ui, KeyName::End);
    assert_eq!(
        tabs_of(&ui).resource.as_ref().map(|at| at.name.as_str()),
        Some("shop-vault")
    );
    press(&mut ui, KeyName::Home);
    letter(&mut ui, "k");
    let outcome = press(&mut ui, KeyName::Enter);
    let opened = depth.resources[0].key.clone();
    assert_eq!(ui.detail.as_ref().map(|detail| detail.key.clone()), opened);
    assert!(outcome.effects.iter().any(|effect| matches!(
        effect,
        Effect::Send {
            command: Command::OpenDetail { .. },
            ..
        }
    )));
}

#[test]
fn nothing_of_another_cluster_opens() {
    let mut ui = open(&depth_elsewhere(), DetailTab::Resources);
    assert_eq!(
        press(&mut ui, KeyName::Enter),
        KeyOutcome::handled(Vec::new())
    );
    // No row has the cursor before a key moves it, to the first one.
    letter(&mut ui, "j");
    assert_eq!(
        tabs_of(&ui).resource.as_ref().map(|at| at.name.as_str()),
        Some("shop-api")
    );
    assert_eq!(
        press(&mut ui, KeyName::Enter),
        KeyOutcome::handled(Vec::new())
    );
    assert_eq!(ui.detail.map(|detail| detail.key), Some(application()));
}

#[test]
fn the_filter_types_every_key_until_it_is_left() {
    let mut ui = open(&depth(), DetailTab::Resources);
    letter(&mut ui, "j");
    let outcome = letter(&mut ui, "/");
    assert_eq!(outcome.effects, [Effect::Focus(FocusTarget::ArgoFilter)]);
    for key in ["j", "2", "h", "/"] {
        assert!(!letter(&mut ui, key).handled, "{key} is typed");
    }
    filter_typed(&mut ui, "front".to_string());
    assert_eq!(tabs_of(&ui).resource, None, "the first row again");
    press(&mut ui, KeyName::Enter);
    assert!(!tabs_of(&ui).filter_focused);
    assert_eq!(tabs_of(&ui).filter, "front");
    letter(&mut ui, "/");
    let outcome = press(&mut ui, KeyName::Escape);
    assert_eq!(outcome.effects, [Effect::Focus(FocusTarget::Detail)]);
    assert_eq!(tabs_of(&ui).filter, "");
    letter(&mut ui, "2");
    assert!(tabs_of(&ui).watch);
    letter(&mut ui, "1");
    assert!(!tabs_of(&ui).watch);
}

#[test]
fn enter_on_a_version_asks_or_says_why_not() {
    let depth = depth();
    let mut ui = open(&depth, DetailTab::History);
    let outcome = press(&mut ui, KeyName::Enter);
    assert!(
        matches!(
            outcome.effects.as_slice(),
            [Effect::ProtectedReason {
                code: Code::WriteRevisionCurrent,
                ..
            }]
        ),
        "the newest is in place"
    );
    letter(&mut ui, "j");
    press(&mut ui, KeyName::ArrowDown);
    assert_eq!(tabs_of(&ui).version, Some(12));
    let outcome = press(&mut ui, KeyName::Enter);
    let [Effect::Send { command, .. }] = outcome.effects.as_slice() else {
        panic!("one request");
    };
    assert_eq!(*command, request(&application(), 12));
    // The filter is the one of the resources.
    assert!(!letter(&mut ui, "/").handled);
    assert_eq!(chosen(&depth, Some(12)).map(|version| version.id), Some(12));
    assert_eq!(chosen(&depth, Some(99)).map(|version| version.id), Some(14));
}

/// The detail of `object` open on `tab`, which draws `drawn`.
fn list(object: ObjectKey, tab: DetailTab, drawn: Drawn) -> UiState {
    let mut ui = detail_ui(object, tab);
    ui.detail.as_mut().expect("a detail").argo.drawn = drawn;
    ui
}

#[test]
fn the_keys_choose_an_analysis_and_enter_does_nothing() {
    let names = ["c", "b", "a"].map(str::to_string).to_vec();
    let rollout = crate::fixture::argo_rollout::rollout();
    let mut ui = list(rollout, DetailTab::Analyses, Drawn::Runs(names));
    assert!(letter(&mut ui, "j").handled);
    assert_eq!(tabs_of(&ui).run.as_deref(), Some("b"));
    press(&mut ui, KeyName::End);
    assert_eq!(tabs_of(&ui).run.as_deref(), Some("a"));
    press(&mut ui, KeyName::ArrowUp);
    assert_eq!(tabs_of(&ui).run.as_deref(), Some("b"));
    assert!(!press(&mut ui, KeyName::Enter).handled);
    // One that is not there any more: the newest again.
    ui.detail.as_mut().expect("a detail").argo.run = Some("z".to_string());
    letter(&mut ui, "j");
    assert_eq!(tabs_of(&ui).run.as_deref(), Some("b"));
}

/// An analysis is higher than the rows of the other lists: a page has fewer of them.
#[test]
fn a_page_of_analyses_skips_none() {
    let names: Vec<String> = (0..30).map(|run| run.to_string()).collect();
    let rollout = crate::fixture::argo_rollout::rollout();
    let mut ui = list(rollout, DetailTab::Analyses, Drawn::Runs(names));
    measured(&mut ui, List::Runs, 10.0 * RUN_ROW);
    press(&mut ui, KeyName::PageDown);
    assert_eq!(tabs_of(&ui).run.as_deref(), Some("9"), "the last one shown");
    press(&mut ui, KeyName::PageDown);
    press(&mut ui, KeyName::PageUp);
    assert_eq!(tabs_of(&ui).run.as_deref(), Some("9"));
}

#[test]
fn the_keys_skip_the_titles_of_the_steps_and_open_an_application() {
    let detail =
        crate::fixture::application_set::detail(crate::fixture::application_set::by_steps());
    let rows = crate::ui::application_set::rows(&detail);
    let places: Vec<usize> = rows.iter().map(|(place, ..)| *place).collect();
    assert_eq!(places, [1, 2, 4, 5, 7]);
    let object = detail.key.clone();
    let mut ui = list(object, DetailTab::Applications, Drawn::Made(rows));
    letter(&mut ui, "j");
    letter(&mut ui, "j");
    let made = tabs_of(&ui).made.clone().expect("an Application");
    assert_eq!(made.1, "tenant-boreal");
    press(&mut ui, KeyName::Enter);
    let open = ui.detail.as_ref().expect("a detail");
    assert_eq!(
        (open.key.name.as_str(), open.tab),
        ("tenant-boreal", DetailTab::Overview)
    );
}

#[test]
fn an_application_the_set_deleted_leaves_the_keys_on_the_first_one() {
    let detail =
        crate::fixture::application_set::detail(crate::fixture::application_set::by_steps());
    let rows = crate::ui::application_set::rows(&detail);
    let first = rows[0].1.1.clone();
    let mut ui = list(
        detail.key.clone(),
        DetailTab::Applications,
        Drawn::Made(rows),
    );
    ui.detail.as_mut().expect("a detail").argo.made = Some((None, "gone".to_string()));
    press(&mut ui, KeyName::Enter);
    assert_eq!(ui.detail.as_ref().expect("a detail").key.name, first);
}
