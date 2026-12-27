use kd_api::issues::{IssueArea, IssueReason, IssueSeverity};
use kd_api::view::NamespaceFilter;

use super::*;
use crate::fixture::changes::{
    CHANGES_NOW, api_failure, around_list, at, change_list, changes_ui, object,
};
use crate::keys::handle_key;
use crate::state::Region;

const MINUTE: i64 = 60_000;

/// Presses `key` on the page, as the window does: its rows are there for the key.
fn press(ui: &mut UiState, list: &ChangeList, key: KeyInput) -> KeyOutcome {
    let pods = crate::fixture::screen_two_pods();
    let kinds = crate::fixture::issues_view().kinds;
    ui.changes.stops = stops(Some(list), &ui.changes);
    let outcome = handle_key(
        ui,
        &key,
        &KeyContext {
            table: &pods,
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
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: None,
            namespace_token: true,
            kinds: &kinds,
        },
    );
    ui.changes.stops = Vec::new();
    outcome
}

fn named(name: KeyName) -> KeyInput {
    KeyInput {
        key: name,
        ..KeyInput::char("")
    }
}

fn texts(list: &ChangeList) -> Vec<(String, String)> {
    let catalog = Catalog::french_utc();
    list.changes()
        .map(|change| {
            let plain = |parts: &[Part]| joined(parts).replace('\u{a0}', " ");
            (
                plain(&what(&catalog, change)),
                plain(&more(&catalog, change)),
            )
        })
        .collect()
}

#[test]
fn a_row_says_what_happened_and_one_detail() {
    let texts = texts(&change_list());
    let texts: Vec<(&str, &str)> = texts
        .iter()
        .map(|(what, more)| (what.as_str(), more.as_str()))
        .collect();
    assert_eq!(
        texts,
        [
            ("db n'est plus prêt", "SecretSyncedError"),
            ("api : 3 Pods en échec", "CrashLoopBackOff"),
            ("api passe à la version 12", "image 2.4.0, avant 2.3.9"),
            (
                "checkout synchronisée",
                "révision 3f2a91c0d4e5, automatique"
            ),
            ("redis est rétabli", "après 6m"),
            ("redis : 1 Pod en échec", "OOMKilled"),
            ("search-synonyms supprimé", "avant 13:38"),
            (
                "aws-node a une nouvelle version",
                "image v1.19.2, avant v1.19.0"
            ),
            ("payments-tls a été modifié", ""),
            ("legacy-cron supprimé", ""),
            ("search-api a une nouvelle version", "mêmes images"),
            ("stripe-keys est de nouveau prêt", "après 22m"),
            ("stripe-keys n'est plus prêt", "SecretSyncedError"),
            (
                "ingest : synchro en échec",
                "révision b81c0d4e5f60, lancée à la main"
            ),
            (
                "storefront passe à la version 87",
                "image 2026.12.24-1, avant 2026.12.23-4"
            ),
            (
                "3 ConfigMaps supprimés",
                "storefront-env-7c9f, storefront-env-81aa, nginx-conf-55d2"
            ),
            ("batch-runner est rétabli", "après 41m"),
            ("batch-runner : 12 Pods en échec", "ImagePullBackOff"),
        ]
    );
}

#[test]
fn the_parts_of_a_row_have_their_tone() {
    let catalog = Catalog::french_utc();
    let list = change_list();
    let rows: Vec<&Change> = list.changes().collect();
    let tones = |parts: Vec<Part>| -> Vec<(String, Tone)> {
        parts
            .into_iter()
            .map(|part| (part.text.replace('\u{a0}', " "), part.tone))
            .collect()
    };
    let text = |text: &str, tone| (text.to_string(), tone);
    assert_eq!(
        tones(what(&catalog, rows[1])),
        [
            text("api", Tone::Name),
            text(" : 3 Pods en échec", Tone::Bad)
        ]
    );
    // The number of the version is not the name of the object.
    let version = tones(what(&catalog, rows[2]));
    assert_eq!(version[0], text("api", Tone::Name));
    assert!(version[1..].iter().all(|(_, tone)| *tone == Tone::Plain));
    assert_eq!(
        tones(more(&catalog, rows[2])),
        [
            text("image ", Tone::Plain),
            text("2.4.0", Tone::Mono),
            text(", avant ", Tone::Was),
            text("2.3.9", Tone::Was),
        ]
    );
    assert_eq!(
        more_title(&catalog, rows[2]),
        "image registry.example.com/checkout/api:2.4.0, avant registry.example.com/checkout/api:2.3.9"
    );
}

#[test]
fn two_images_are_told_apart_with_as_little_as_it_takes() {
    let short = |image: &str, before: Option<&str>| {
        let (image, before) = short_images(image, before);
        (image, before.unwrap_or_default())
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(short("a/api:2", Some("a/api:1")), pair("2", "1"));
    // Another repository, no tag, a new container.
    assert_eq!(short("b/api:2", Some("a/web:1")), pair("api:2", "web:1"));
    assert_eq!(short("a/api", Some("a/api:1")), pair("api", "api:1"));
    assert_eq!(short("a/api:2", None), pair("api:2", ""));
    // The port of a registry is not a tag; a digest is short.
    assert_eq!(short("host:5000/api", None), pair("api", ""));
    let digest = "a/api:2@sha256:0123456789abcdef0123";
    assert_eq!(short(digest, Some("a/api:1")), pair("0123456789ab", "1"));
}

#[test]
fn a_revision_is_short_when_it_is_a_commit() {
    let commit = "3f2a91c0d4e5f60718293a4b5c6d7e8f90a1b2c3";
    assert_eq!(short_revision(commit), "3f2a91c0d4e5");
    assert_eq!(short_revision("1.42.0"), "1.42.0");
}

/// One title per day with its count; the gap that crosses midnight is in the day of its
/// end, and says the date of its start.
#[test]
fn the_rows_are_by_day_with_the_gaps_between_them() {
    let catalog = Catalog::french_utc();
    let list = change_list();
    let items = items(&catalog, &list, None);
    let days: Vec<(usize, &str, u64)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            Item::Day(title, count) => Some((index, title.as_str(), *count)),
            _ => None,
        })
        .collect();
    assert_eq!(
        days,
        [(0, "Aujourd'hui", 14), (17, "Hier, jeudi 24 décembre", 4)]
    );
    assert!(matches!(items[16], Item::Gap(_)), "{:?}", items[16]);
    let gaps: Vec<String> = list
        .gaps()
        .map(|gap| joined(&gap_text(&catalog, gap, list.at)).replace('\u{a0}', " "))
        .collect();
    let closed = "rien n'a été vu, l'app était fermée ou sur un autre cluster";
    assert_eq!(
        gaps,
        [
            format!("12:10 à 13:38 : {closed}"),
            format!("24/12 19:20 à 08:52 : {closed}")
        ]
    );
    let lasts = ChangeGap {
        from: at(0, 14, 0),
        to: None,
        reason: GapReason::Offline,
    };
    assert_eq!(
        joined(&gap_text(&catalog, &lasts, list.at)).replace('\u{a0}', " "),
        "Depuis 14:00 : rien n'a été vu, sans connexion au cluster"
    );
}

/// A tab keeps the gaps: what was not seen is not known for any kind.
#[test]
fn a_tab_holds_its_changes_and_every_gap() {
    let catalog = Catalog::french_utc();
    let list = change_list();
    let counts: Vec<usize> = TABS
        .into_iter()
        .map(|tab| tab_changes(&list, tab).count())
        .collect();
    assert_eq!(counts, [18, 5, 2, 5, 6]);
    let items = items(&catalog, &list, Some(ChangeGroup::ArgoCd));
    let gaps = items.iter().filter(|item| matches!(item, Item::Gap(_)));
    assert_eq!(gaps.count(), 2);
}

#[test]
fn nothing_changed_is_only_said_of_a_time_watched_to_its_end() {
    let catalog = Catalog::french_utc();
    let said = |list: &ChangeList, tab| nothing(&catalog, list, tab);
    assert_eq!(said(&change_list(), None), None);
    let mut list = change_list();
    list.lines.clear();
    assert_eq!(
        said(&list, None).as_deref(),
        Some("Aucun changement vu pour le moment"),
        "followed since 15:10 only"
    );
    list.followed_since = None;
    assert_eq!(
        said(&list, None).as_deref(),
        Some("Rien n'a changé depuis 24 heures")
    );
    list.query.range = ChangeRange::Week;
    assert_eq!(
        said(&list, None).as_deref(),
        Some("Rien n'a changé depuis 7 jours")
    );
    // Another tab has something.
    let mut list = change_list();
    list.followed_since = None;
    list.lines.truncate(2);
    assert_eq!(
        said(&list, Some(ChangeGroup::ArgoCd)).as_deref(),
        Some("Rien de ce type sur cette période")
    );
    // Around a failure, the failure alone is nothing else.
    let mut list = around_list();
    assert_eq!(said(&list, None), None);
    list.lines.retain(
        |line| matches!(line, ChangeLine::Change(change) if Some(change.id) == list.current),
    );
    assert_eq!(
        said(&list, None).as_deref(),
        Some("Rien d'autre n'a changé de 13:04 à 14:06")
    );
}

#[test]
fn the_end_of_the_list_says_what_is_before_it() {
    let catalog = Catalog::french_utc();
    let mut list = change_list();
    assert_eq!(
        ending(&catalog, &list),
        ["Suivi depuis le 24 décembre à 15:10. L'app n'a rien enregistré avant."]
    );
    list.external_secrets_only_before = Some(at(0, 9, 0));
    assert_eq!(
        ending(&catalog, &list)[0],
        "Avant 09:00, une version plus ancienne de l'app n'enregistrait que les ExternalSecrets."
    );
    // Rows were left out: what is before them is not where the history starts.
    list.cut = true;
    let end = ending(&catalog, &list);
    assert_eq!(end.len(), 1);
    assert!(
        end[0].starts_with("Seuls les 18 derniers changements"),
        "{end:?}"
    );
    assert_eq!(
        ending(&catalog, &around_list()),
        ["De 13:04 à 14:06, dans checkout."]
    );
}

#[test]
fn the_keys_move_over_the_changes_and_open_their_object() {
    let list = change_list();
    let mut ui = changes_ui();
    let on = |ui: &UiState| current(&list, &ui.changes).map(|id| (id.record, id.end));
    assert_eq!(on(&ui), Some((20, false)), "the first row");
    press(&mut ui, &list, KeyInput::char("j"));
    let outcome = press(&mut ui, &list, named(KeyName::ArrowDown));
    assert_eq!(on(&ui), Some((18, false)));
    assert_eq!(outcome.effects, [Effect::RevealIssue("chg-18".to_string())]);
    press(&mut ui, &list, KeyInput::char("k"));
    assert_eq!(on(&ui), Some((19, false)));
    press(&mut ui, &list, named(KeyName::End));
    assert_eq!(on(&ui), Some((6, false)));
    press(&mut ui, &list, KeyInput::char("j"));
    assert_eq!(on(&ui), Some((6, false)), "stops at the end");
    press(&mut ui, &list, named(KeyName::Home));
    press(&mut ui, &list, KeyInput::char("j"));
    let outcome = press(&mut ui, &list, named(KeyName::Enter));
    assert!(outcome.handled);
    let opened = ui.detail.as_ref().map(|detail| detail.key.clone());
    assert_eq!(opened, Some(api_failure().object));

    // What is gone does not open.
    let mut ui = changes_ui();
    ui.changes.tab = Some(ChangeGroup::Versions);
    ui.changes.selected = Some(ChangeId {
        record: 12,
        end: false,
    });
    let outcome = press(&mut ui, &list, named(KeyName::Enter));
    assert!(outcome.handled && outcome.effects.is_empty() && ui.detail.is_none());
}

/// The keys of a Pod (`s`, ⌘⌫) never reach the Pods list hidden behind the page.
#[test]
fn no_key_of_the_page_acts_on_the_hidden_list() {
    let list = change_list();
    for key in [
        KeyInput::char("s"),
        KeyInput {
            command: true,
            ..named(KeyName::Backspace)
        },
        KeyInput::char("x"),
    ] {
        let mut ui = changes_ui();
        let outcome = press(&mut ui, &list, key.clone());
        assert!(outcome.effects.is_empty(), "{key:?}: {outcome:?}");
        assert!(ui.detail.is_none() && ui.pods.pending_checks.is_empty());
    }
}

#[test]
fn the_tabs_and_the_period_have_their_keys() {
    let list = change_list();
    let mut ui = changes_ui();
    for (key, tab) in ["1", "2", "3", "4", "5"].into_iter().zip(TABS) {
        press(&mut ui, &list, KeyInput::char(key));
        assert_eq!(ui.changes.tab, tab, "{key}");
    }
    // AZERTY: the key gives "é" without Shift.
    let azerty = KeyInput {
        digit: Some(2),
        ..KeyInput::char("é")
    };
    press(&mut ui, &list, azerty);
    assert_eq!(ui.changes.tab, Some(ChangeGroup::Versions));
    press(&mut ui, &list, KeyInput::char("p"));
    assert_eq!(ui.changes.range, ChangeRange::Week);
    press(&mut ui, &list, KeyInput::char("p"));
    assert_eq!(ui.changes.range, ChangeRange::Hour);
    // From the sidebar the digits show the tabs too.
    ui.focus = Region::Sidebar;
    press(&mut ui, &list, KeyInput::char("4"));
    assert_eq!(ui.changes.tab, Some(ChangeGroup::Pods));
    // G then C, from another screen.
    let mut ui = UiState::default();
    press(&mut ui, &list, KeyInput::char("g"));
    press(&mut ui, &list, KeyInput::char("c"));
    assert_eq!(ui.screen, Screen::Changes);
}

/// The page around a failure: its row is the current one, Escape and the entry of the page
/// show the whole page, and ⌘[ comes back to it from the object it opened.
#[test]
fn the_page_around_a_failure_goes_back_to_the_whole_one() {
    let list = around_list();
    let mut ui = UiState {
        namespace: NamespaceFilter::one("web"),
        ..UiState::default()
    };
    ui.changes.tab = Some(ChangeGroup::ArgoCd);
    open_around(&mut ui, api_failure());
    assert_eq!((ui.screen, ui.changes.tab), (Screen::Changes, None));
    assert_eq!(
        current(&list, &ui.changes).map(|id| id.record),
        Some(19),
        "the failure"
    );
    // Neither tabs nor period there.
    press(&mut ui, &list, KeyInput::char("2"));
    press(&mut ui, &list, KeyInput::char("p"));
    assert_eq!((ui.changes.tab, ui.changes.range), (None, ChangeRange::Day));

    let back = KeyInput {
        command: true,
        ..KeyInput::char("[")
    };
    press(&mut ui, &list, named(KeyName::Enter));
    assert!(ui.detail.is_some());
    press(&mut ui, &list, back);
    assert_eq!(ui.screen, Screen::Changes);
    assert_eq!(ui.changes.focus, Some(api_failure()));

    assert!(press(&mut ui, &list, named(KeyName::Escape)).handled);
    assert_eq!(ui.changes.focus, None);
    assert_eq!(ui.namespace, NamespaceFilter::one("web"), "never changed");
    open_around(&mut ui, api_failure());
    crate::keys::go_to(&mut ui, Screen::Changes);
    assert_eq!(ui.changes.focus, None, "the entry of the sidebar");
}

/// The list of the whole page is never shown around a failure, nor the other way round.
#[test]
fn a_list_answers_its_own_question() {
    let (whole, around) = (change_list(), around_list());
    let mut ui = ChangesUi::default();
    assert!(shown(Some(&whole), &ui).is_some());
    assert!(shown(Some(&around), &ui).is_none());
    // The time of the failure is the one the host found.
    ui.focus = Some(ChangeFocus {
        at: CHANGES_NOW,
        ..api_failure()
    });
    assert!(shown(Some(&whole), &ui).is_none());
    assert!(shown(Some(&around), &ui).is_some());
    assert!(stops(None, &ui).is_empty());
}

#[test]
fn the_host_is_asked_once_and_told_when_the_page_is_left() {
    let mut ui = changes_ui();
    ui.namespace = NamespaceFilter::one("checkout");
    let wanted = query(&ui);
    let (command, sent) = subscription(None, 3, wanted.clone()).expect("a first question");
    let Command::SubscribeChanges { query: asked } = command else {
        panic!("{command:?}");
    };
    assert_eq!(asked.namespaces, ["checkout"]);
    assert_eq!(subscription(sent.as_ref(), 3, wanted.clone()), None);
    // Another engine, another period.
    assert!(subscription(sent.as_ref(), 4, wanted).is_some());
    set_range(&mut ui, ChangeRange::Hour);
    assert!(subscription(sent.as_ref(), 3, query(&ui)).is_some());
    // Left: once.
    ui.show_screen(Screen::Pods);
    assert_eq!(
        subscription(sent.as_ref(), 3, query(&ui)),
        Some((Command::UnsubscribeChanges, None))
    );
    assert_eq!(subscription(None, 3, query(&ui)), None);
}

/// The failure of a Pod is the one of its workload; a Pod that is well has none, even when
/// others of its workload fail.
#[test]
fn a_detail_that_fails_leads_to_its_failure() {
    let mut detail = crate::fixture::pod_detail();
    detail.metadata.owner = Some(kd_api::detail::OwnerView {
        kind: "ReplicaSet".to_string(),
        name: "api-7c9f8d".to_string(),
    });
    detail.metadata.labels = vec![("pod-template-hash".to_string(), "7c9f8d".to_string())];
    let namespace = detail.key.namespace.clone().expect("a namespace");
    let deployment = object("Deployment", &namespace, "api");
    let failure = failure_of_detail(&detail, true, None).expect("it fails");
    assert_eq!(failure.object, deployment);

    let mut issues = IssueList::empty(CHANGES_NOW);
    issues.open.push(crate::fixture::issue(
        "Deployment",
        deployment,
        IssueReason::CrashLoopBackOff,
        IssueSeverity::Critical,
        IssueArea::Workloads,
        3,
        10,
    ));
    let since = issues.open[0].since;
    let failure = failure_of_detail(&detail, true, Some(&issues)).expect("it fails");
    assert_eq!(Some(failure.at), since, "since the problem says");

    if let DetailStatus::Pod { severity, .. } = &mut detail.header.status {
        *severity = Severity::Healthy;
    }
    assert_eq!(failure_of_detail(&detail, false, Some(&issues)), None);

    // A StatefulSet names its Pods, a Pod alone is its own failure.
    detail.metadata.owner = Some(kd_api::detail::OwnerView {
        kind: "StatefulSet".to_string(),
        name: "redis".to_string(),
    });
    let failure = failure_of_detail(&detail, true, None).expect("it fails");
    assert_eq!(failure.object, object("StatefulSet", &namespace, "redis"));
    detail.metadata.owner = None;
    let failure = failure_of_detail(&detail, true, None).expect("it fails");
    assert_eq!(failure.object, detail.key);
    assert!(failure.at > MINUTE);
}

/// The problems of these kinds come from a reading of some minutes ago: the detail is newer.
#[test]
fn a_certificate_that_is_well_again_has_no_failure() {
    let key = crate::fixture::certificate("web");
    let mut detail = crate::fixture::resource_detail(key.clone(), Vec::new(), None);
    let mut issues = IssueList::empty(CHANGES_NOW);
    issues.open.push(crate::fixture::issue(
        "Certificate",
        key,
        IssueReason::CertificateNotReady,
        IssueSeverity::Critical,
        IssueArea::CertManager,
        1,
        10,
    ));
    for (severity, fails) in [
        (Severity::Healthy, false),
        (Severity::Warning, true),
        (Severity::Failing, true),
    ] {
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            summary.severity = severity;
        }
        let failure = failure_of_detail(&detail, false, Some(&issues));
        assert_eq!(failure.is_some(), fails, "{severity:?}");
    }
}
