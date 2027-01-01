//! Tests of the Issues screen without a webview: the words of a row, the keyboard, the
//! subscription, what each gesture sends, the stats of the healthy strip, and the
//! "Check the permission" parser and command builder.

use std::time::Instant;

use kd_api::issues::{IssueArea, IssueReason, IssueSeverity, ReplicaCount, VolumeFill};
use kd_api::overview::{NodeCounts, Reading};
use kd_api::resources::{KindList, ResourceId, argo};
use kd_api::view::TableId;
use kd_api::volume_usage::{Filled, VolumeLimit};
use kd_api::{Code, Command, Kind, ObjectKey};
use kd_catalog::Catalog;

use super::*;
use crate::fixture;
use crate::keys::{Effect, FocusTarget, KeyContext, KeyInput, KeyName, KeyOutcome, handle_key};
use crate::source::IssueNarrowing;
use crate::state::{Clock, Region, Screen, UiState};

/// Presses `input` on the Issues screen over `list`, through the reducer of the window.
fn press(ui: &mut UiState, list: &IssueList, input: KeyInput) -> KeyOutcome {
    let pods = fixture::screen_two_pods();
    handle_key(
        ui,
        &input,
        &KeyContext {
            table: &pods,
            picker: &[],
            picker_files: &[],
            chain_focus: &[],
            chain_objects: &[],
            chain_shown: true,
            chain_steps: &[],
            logs: Default::default(),
            known_chain: false,
            exec_block: None,
            edit_block: None,
            dialog_open: false,
            current_context: None,
            palette: &[],
            kind_views: &[],
            issues: Some(list),
            namespace_token: false,
            kinds: &KindList::default(),
        },
    )
}

/// The commands among `effects`.
fn sent(effects: &[Effect]) -> Vec<Command> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { command, .. } => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// The Issues screen on the list of the fixture, as the app opens it.
fn screen() -> (UiState, IssueList) {
    let mut ui = fixture::issues_ui();
    ui.clock = Clock::Fixed(Instant::now());
    (ui, fixture::issue_list())
}

fn id_of(list: &IssueList, index: usize) -> IssueId {
    list.open[index].id.clone()
}

// ---------------------------------------------------------------- words

#[test]
fn every_reason_has_its_title_sentence() {
    let catalog = Catalog::english_utc();
    let list = fixture::issue_list();
    let now = list.at;
    let titles: Vec<String> = list
        .open
        .iter()
        .chain(&list.watching)
        .map(|issue| title(&catalog, issue, now))
        .collect();
    assert_eq!(
        titles,
        [
            "AWS denies the aws-sm-checkout SecretStore",
            "checkout-api is crash-looping",
            "payments-admin-tls cannot renew",
            "spark-worker cannot be scheduled",
            "search-indexer is OutOfSync",
            "analytics-tls expires in 20d",
            "analytics-api is Progressing",
        ]
    );
    let french = Catalog::french_utc();
    assert_eq!(
        title(&french, &list.open[0], now),
        "AWS refuse le SecretStore aws-sm-checkout"
    );
    assert_eq!(
        title(&french, &list.open[1], now),
        "checkout-api redémarre en boucle"
    );
    // The other reasons, one by one.
    let key = ObjectKey::namespaced(Kind::Pod, "web", "api");
    let make = |reason: IssueReason| {
        let mut issue = fixture::issue(
            "Deployment",
            key.clone(),
            reason,
            IssueSeverity::Critical,
            IssueArea::Workloads,
            1,
            5,
        );
        issue.cause.state = Some("CreateContainerConfigError".to_string());
        issue.facts.replicas = Some(ReplicaCount {
            desired: 6,
            available: 2,
        });
        issue
    };
    let cases = [
        (
            IssueReason::CannotStart,
            "api cannot start: CreateContainerConfigError",
        ),
        (IssueReason::ImagePull, "api cannot pull its image"),
        (
            IssueReason::DeploymentUnavailable,
            "api has 4 unavailable replicas",
        ),
        (IssueReason::ExternalSecretFailing, "api cannot sync"),
        (IssueReason::ClaimPending, "api is waiting for a volume"),
        (IssueReason::ApplicationDegraded, "api is Degraded"),
        (IssueReason::CertificateExpired, "api expired"),
        (IssueReason::StuckDeletion, "api is stuck in Terminating"),
        (IssueReason::Unknown, "Deployment api has a problem"),
    ];
    for (reason, expected) in cases {
        assert_eq!(title(&catalog, &make(reason), now), expected, "{reason:?}");
    }
    let mut full = make(IssueReason::VolumeNearlyFull);
    for (limit, used, expected) in [
        (VolumeLimit::Bytes, 942, "api is 94% full"),
        (
            VolumeLimit::Inodes,
            899,
            "api is nearly out of inodes (89% used)",
        ),
        (VolumeLimit::Bytes, 1_000, "api is 100% full"),
    ] {
        let filled = Filled { used, total: 1_000 };
        full.facts.volume = Some(VolumeFill { limit, filled });
        assert_eq!(title(&catalog, &full, now), expected);
    }
    let mut node = make(IssueReason::NodeNotReady);
    node.cause.state = None;
    assert_eq!(title(&catalog, &node, now), "Node api is NotReady");
    // One failure is not said to go on: what repeats has the title of the crash loop.
    let mut failed = make(IssueReason::ContainerFailed);
    failed.cause.key.name = "too-big".to_string();
    failed.cause.state = Some("OutOfcpu".to_string());
    assert_eq!(
        title(&french, &failed, now),
        "too-big est en échec\u{a0}: OutOfcpu"
    );
    // A store without a known provider name keeps its key; the not-ready store.
    let mut store = list.open[0].clone();
    store.facts.provider = Some("webhook".to_string());
    assert_eq!(
        title(&catalog, &store, now),
        "webhook denies the aws-sm-checkout SecretStore"
    );
    store.reason = IssueReason::SecretStoreNotReady;
    assert_eq!(
        title(&catalog, &store, now),
        "The aws-sm-checkout SecretStore is not ready"
    );
    // A merged issue whose cause is no issue of its own: the rule sentence of the chain.
    let mut merged = make(IssueReason::ChainCause);
    merged.facts.chain_rule = Some(kd_api::Code::RuleStoreNotReady);
    assert_eq!(
        title(&catalog, &merged, now),
        catalog.message(kd_api::Code::RuleStoreNotReady, &kd_api::Params::new(), now)
    );
}

#[test]
fn rows_say_their_area_their_affected_and_their_age() {
    let catalog = Catalog::english_utc();
    let list = fixture::issue_list();
    let store = &list.open[0];
    assert_eq!(area(&catalog, store.area), "External Secrets");
    assert_eq!(area(&catalog, IssueArea::ArgoCd), "Argo CD");
    assert_eq!(affected_chip(&catalog, &store.affected), "6 affected");
    assert_eq!(
        affected_text(&catalog, &store.affected),
        "6 objects · 3 Pods can't start"
    );
    // Objects on the path of a chain only: no breakdown.
    assert_eq!(affected_text(&catalog, &list.open[2].affected), "2 objects");
    assert_eq!(age(store, list.at), "2h 41m");
    assert_eq!(qualified(&store.cause.key), "checkout/aws-sm-checkout");
    assert_eq!(duration(6 * 60_000), "6m");
    assert_eq!(duration(2 * 3_600_000), "2h");
    assert_eq!(duration(19 * 3_600_000 + 5 * 60_000), "19h");
    assert_eq!(duration(3 * 86_400_000), "3d");
    assert_eq!(duration(-5), "0m");
    assert_eq!(kind_word("Pod", 3), "Pods");
    assert_eq!(kind_word("Pod", 1), "Pod");
    assert_eq!(kind_word("Ingress", 2), "Ingresses");
    let resolved = &list.resolved[0];
    assert_eq!(
        resolved_times(&catalog, resolved, list.at),
        (
            "cleared at 21:27".to_string(),
            Some("lasted 1h 12m".to_string())
        )
    );
    assert_eq!(
        since(&catalog, store, list.at).as_deref(),
        Some("since 19:06")
    );
    assert_eq!(
        eyebrow(&catalog, store, None, list.at),
        "Critical · since 19:06 · 2h 41m"
    );
    assert_eq!(
        eyebrow(&catalog, &list.open[4], None, list.at),
        "Needs attention · seen since 20:13 · 1h 34m"
    );
    assert_eq!(
        eyebrow(&catalog, &resolved.issue, Some(resolved), list.at),
        "Resolved · cleared at 21:27 · lasted 1h 12m"
    );
    assert_eq!(
        not_read(
            &catalog,
            &[Unread {
                source: Some(IssueSource::Applications),
                refused: true
            }]
        ),
        "Can't read Argo CD Applications: forbidden"
    );
}

/// On one line, two sources have their name and the others are counted: the words that say what
/// became of them are never too far to be read.
#[test]
fn one_line_names_two_sources_and_counts_the_others() {
    use IssueSource as S;
    let line = |catalog: &Catalog, refused: &[S], failed: &[Option<S>]| {
        let of = |source, refused| Unread { source, refused };
        let mut unread: Vec<Unread> = refused.iter().map(|own| of(Some(*own), true)).collect();
        unread.extend(failed.iter().map(|own| of(*own, false)));
        not_read_short(catalog, &unread, |_| true)
    };
    let english = Catalog::english_utc();
    let some = [S::Nodes, S::Deployments, S::Applications];
    let events = [None, Some(S::Pods), Some(S::SecretStores)];
    for (refused, failed, said) in [
        (&some[..0], &events[..0], ""),
        (
            &some[..2],
            &events[..0],
            "Can't read Nodes, Deployments: forbidden",
        ),
        (
            &some[..1],
            &events[..1],
            "Can't read Nodes: forbidden · Can't read Events",
        ),
        (
            &some[..3],
            &events[..0],
            "Can't read Nodes, Deployments and 1 other: forbidden",
        ),
        (
            &some[..0],
            &events[..3],
            "Can't read Events, Pods and 1 other",
        ),
        (
            &some[..1],
            &events[..3],
            "Can't read Nodes: forbidden · Can't read Events and 2 others",
        ),
        // The others are not all refused: nothing says so.
        (
            &some[..3],
            &events[..1],
            "Can't read Nodes, Deployments: forbidden · and 2 others",
        ),
    ] {
        assert_eq!(line(&english, refused, failed), said);
    }
    // One name where two are too long.
    let some = some.map(|source| Unread {
        source: Some(source),
        refused: true,
    });
    for (unread, said) in [
        (&some[..3], "Can't read Nodes and 2 others: forbidden"),
        (&some[..2], "Can't read Nodes and 1 other: forbidden"),
        (&some[..1], "Can't read Nodes: forbidden"),
    ] {
        assert_eq!(not_read_short(&english, unread, |_| false), said);
    }
    // In German too the word comes before the end of the one line that a long title leaves:
    // 470 px, in letters of 14.5 px (`.hero.tall .hero-cause`).
    let german = Catalog::new(kd_catalog::Locale::De);
    let long = [S::PersistentVolumeClaims, S::Applications, S::Certificates];
    let said = line(&german, &long, &[]);
    let word = "nicht lesbar";
    let end = said.to_lowercase().find(word).expect("the word") + word.len();
    let width = crate::text::ui_text_width(&said[..end], 14.5, crate::text::Weight::Regular);
    assert!(width <= 470.0, "{width}: {said}");
}

// ---------------------------------------------------------------- list and keys

#[test]
fn the_open_tab_has_its_groups_and_the_first_issue_is_highlighted() {
    let (ui, list) = screen();
    assert_eq!(ui.issues.selected, Some(id_of(&list, 0)));
    assert_eq!(
        stops(&list, &ui.issues),
        vec![
            Stop::Header(IssueGroup::Critical),
            Stop::Issue(id_of(&list, 0)),
            Stop::Issue(id_of(&list, 1)),
            Stop::Header(IssueGroup::NeedsAttention),
            Stop::Issue(id_of(&list, 2)),
            Stop::Issue(id_of(&list, 3)),
            Stop::Issue(id_of(&list, 4)),
        ]
    );
    assert!(ui.pane_visible(), "the pane is docked at 1 440 px");
    let mut narrow = ui.clone();
    narrow.window.width = 1_100.0;
    assert!(!narrow.pane_visible(), "a drawer waits for a selection");
}

#[test]
fn moving_folding_and_the_tabs_send_nothing() {
    let (mut ui, list) = screen();
    let mut effects = Vec::new();
    // j: the next row; k twice: the header, then it stays there.
    for (key, expected) in [
        ("j", Stop::Issue(id_of(&list, 1))),
        ("j", Stop::Header(IssueGroup::NeedsAttention)),
        ("j", Stop::Issue(id_of(&list, 2))),
        ("k", Stop::Header(IssueGroup::NeedsAttention)),
    ] {
        let outcome = press(&mut ui, &list, KeyInput::char(key));
        assert!(outcome.handled, "{key}");
        effects.extend(outcome.effects);
        let at = ui
            .issues
            .header
            .map(Stop::Header)
            .or_else(|| ui.issues.selected.clone().map(Stop::Issue));
        assert_eq!(at, Some(expected), "{key}");
    }
    // The pane keeps the last issue highlighted while the cursor is on a header.
    assert_eq!(ui.issues.selected, Some(id_of(&list, 2)));
    // Enter on a header folds it; → unfolds it; ← on a row folds its group.
    effects.extend(press(&mut ui, &list, KeyInput::plain(KeyName::Enter)).effects);
    assert!(ui.issues.folded.contains(&IssueGroup::NeedsAttention));
    effects.extend(press(&mut ui, &list, KeyInput::plain(KeyName::ArrowRight)).effects);
    assert!(!ui.issues.folded.contains(&IssueGroup::NeedsAttention));
    effects.extend(press(&mut ui, &list, KeyInput::plain(KeyName::Home)).effects);
    effects.extend(press(&mut ui, &list, KeyInput::plain(KeyName::ArrowDown)).effects);
    effects.extend(press(&mut ui, &list, KeyInput::plain(KeyName::ArrowLeft)).effects);
    assert!(ui.issues.folded.contains(&IssueGroup::Critical));
    assert_eq!(ui.issues.header, Some(IssueGroup::Critical));
    // The tabs: `2` Watching, `3` Resolved today, `1` Open; each highlights its first, and
    // gives the keyboard to the rows (the ring is not left on the tab that was clicked).
    let picked = press(&mut ui, &list, KeyInput::char("2")).effects;
    assert_eq!(picked, [Effect::Focus(FocusTarget::Table)]);
    effects.extend(picked);
    assert_eq!(ui.issues.tab, IssueTab::Watching);
    assert_eq!(ui.issues.selected, Some(list.watching[0].id.clone()));
    effects.extend(press(&mut ui, &list, KeyInput::char("3")).effects);
    assert_eq!(ui.issues.tab, IssueTab::Resolved);
    assert_eq!(ui.issues.selected, Some(list.resolved[0].issue.id.clone()));
    effects.extend(press(&mut ui, &list, KeyInput::char("1")).effects);
    assert_eq!(ui.issues.tab, IssueTab::Open);
    // A click on a row, a click on a header: the same functions, nothing sent.
    select(&mut ui, id_of(&list, 3));
    set_folded(&mut ui, IssueGroup::Critical, false);
    set_tab(&mut ui, IssueTab::Watching, Some(&list));
    assert!(
        sent(&effects).is_empty(),
        "moving, folding, the tabs send nothing: {effects:?}"
    );
    // Only scrolls and focus moves.
    assert!(
        effects
            .iter()
            .all(|effect| matches!(effect, Effect::RevealIssue(_) | Effect::Focus(_)))
    );
}

/// Enter and `w` on an object that does not go away: the detail of that object, on what keeps
/// it, whatever its kind; no chain asked for.
#[test]
fn enter_and_w_open_a_stuck_object_on_its_why() {
    for key in [KeyInput::plain(KeyName::Enter), KeyInput::char("w")] {
        let (mut ui, mut list) = screen();
        let claim = crate::fixture::deletion::claim_held().object;
        list.open[0].reason = IssueReason::StuckDeletion;
        list.open[0].cause.key = claim.clone();
        list.open[0].chain = None;
        select(&mut ui, id_of(&list, 0));
        let outcome = press(&mut ui, &list, key);
        assert_eq!(
            sent(&outcome.effects),
            vec![Command::OpenDetail { key: claim.clone() }]
        );
        let detail = ui.detail.as_ref().expect("its detail");
        assert_eq!((&detail.key, detail.tab), (&claim, DetailTab::Why));
        assert!(detail.tabs().contains(&DetailTab::Why));
    }
}

#[test]
fn enter_opens_the_cause_and_w_asks_for_the_detail_of_an_application() {
    let (mut ui, list) = screen();
    // Enter: the detail of the cause, as from its list.
    let outcome = press(&mut ui, &list, KeyInput::plain(KeyName::Enter));
    assert_eq!(
        sent(&outcome.effects),
        vec![Command::OpenDetail {
            key: list.open[0].cause.key.clone()
        }]
    );
    assert!(matches!(
        outcome.effects.first(),
        Some(Effect::Send {
            table: TableId::Resources,
            ..
        })
    ));
    assert_eq!(
        ui.detail.as_ref().map(|detail| &detail.key),
        Some(&list.open[0].cause.key)
    );
    // Escape: back to the Issues screen, the detail closes.
    let outcome = press(&mut ui, &list, KeyInput::plain(KeyName::Escape));
    assert_eq!(sent(&outcome.effects), vec![Command::CloseDetail]);
    assert_eq!(ui.screen, Screen::Issues);
    // `w` on a crash loop: the pane takes the focus, nothing sent.
    let (mut ui, _) = screen();
    select(&mut ui, id_of(&list, 1));
    let outcome = press(&mut ui, &list, KeyInput::char("w"));
    assert!(sent(&outcome.effects).is_empty());
    assert_eq!(ui.focus, Region::Chain);
    // `w` on the OutOfSync Application: its detail, once, as the Why tab of its detail
    // does.
    let (mut ui, _) = screen();
    let app = list.open[4].cause.key.clone();
    select(&mut ui, id_of(&list, 4));
    let outcome = press(&mut ui, &list, KeyInput::char("w"));
    assert_eq!(
        sent(&outcome.effects),
        vec![Command::OpenDetail { key: app.clone() }]
    );
    assert_eq!(ui.issues.why, Some(app.clone()));
    // `w` again: back to the one-node "Why?"; a third time: nothing asked again.
    assert!(sent(&press(&mut ui, &list, KeyInput::char("w")).effects).is_empty());
    assert_eq!(ui.issues.why, None);
    assert!(sent(&press(&mut ui, &list, KeyInput::char("w")).effects).is_empty());
    // Moving to another issue sends nothing; the pane shows the one-node "Why?".
    assert!(sent(&press(&mut ui, &list, KeyInput::char("k")).effects).is_empty());
    assert_eq!(ui.issues.why, None);
    // Leaving the screen closes the detail `w` asked for.
    let effects = crate::keys::go_to(&mut ui, Screen::Pods);
    assert_eq!(sent(&effects), vec![Command::CloseDetail]);
    // Leaving without it sends nothing.
    let (mut ui, _) = screen();
    assert!(sent(&crate::keys::go_to(&mut ui, Screen::Overview)).is_empty());
}

#[test]
fn the_highlight_follows_the_list() {
    let (mut ui, mut list) = screen();
    select(&mut ui, id_of(&list, 1));
    ui.issues.cursor = Some(crate::chain::ChainFocus::Node(2));
    // The list changes order: the highlight stays on its issue.
    list.open.swap(0, 1);
    reconcile(&mut ui, Some(&list));
    assert_eq!(ui.issues.selected, Some(list.open[0].id.clone()));
    assert!(ui.issues.cursor.is_some(), "the same issue keeps its pane");
    // It merges into another one: the highlight follows it there (and scrolls to it).
    let gone = list.open.remove(0);
    list.counts.critical -= 1;
    let into = list.open[2].id.clone();
    list.open[2].members.push(gone.id.clone());
    let moved = reconcile(&mut ui, Some(&list));
    assert_eq!(ui.issues.selected, Some(into.clone()));
    assert_eq!(moved.as_deref(), Some(into.as_str()));
    assert_eq!(ui.issues.cursor, None, "another issue starts its pane over");
    let order: Vec<&str> = ui.issues.order.iter().map(|id| id.as_str()).collect();
    let expected: Vec<&str> = list.open.iter().map(|issue| issue.id.as_str()).collect();
    assert_eq!(order, expected, "the order of the last list is recorded");
    assert_eq!(order.len(), 4);
    // It resolves: the next one takes its place, and the list keeps its scroll.
    ui.issues.cursor = Some(crate::chain::ChainFocus::Node(2));
    list.open.remove(2);
    list.counts.needs_attention -= 1;
    assert_eq!(reconcile(&mut ui, Some(&list)), None);
    assert_eq!(ui.issues.selected, Some(list.open[2].id.clone()));
    assert_eq!(ui.issues.cursor, None);
    // A group empties while the cursor is on its header and the highlighted issue stays
    // (in another group): the header cursor goes.
    let attention = list
        .open
        .iter()
        .find(|issue| issue.severity == IssueSeverity::NeedsAttention)
        .map(|issue| issue.id.clone())
        .expect("a Needs attention issue");
    select(&mut ui, attention.clone());
    ui.issues.header = Some(IssueGroup::Critical);
    list.open
        .retain(|issue| issue.severity != IssueSeverity::Critical);
    list.counts.critical = 0;
    assert_eq!(reconcile(&mut ui, Some(&list)), None);
    assert_eq!(ui.issues.header, None);
    assert_eq!(ui.issues.selected, Some(attention));
    assert_eq!(groups(&list), vec![IssueGroup::NeedsAttention]);
    // An empty tab: nothing highlighted, no pane.
    list.open.clear();
    list.counts.needs_attention = 0;
    reconcile(&mut ui, Some(&list));
    assert_eq!(ui.issues.selected, None);
    assert!(!ui.pane_visible());
}

/// Resolves the issues `gone` of the Open tab (as the host sends it: out of the list,
/// the counts follow).
fn resolve(list: &mut IssueList, gone: &[IssueId]) {
    for id in gone {
        let at = list
            .open
            .iter()
            .position(|issue| &issue.id == id)
            .expect("an open issue");
        let issue = list.open.remove(at);
        match issue.severity {
            IssueSeverity::Critical => list.counts.critical -= 1,
            _ => list.counts.needs_attention -= 1,
        }
    }
}

#[test]
fn the_highlight_goes_to_the_issue_that_takes_its_place() {
    // The open order: store, crash (Critical), renew, spark, sync (Needs attention).
    let (_, list) = screen();
    let [store, crash, renew, spark, sync] = std::array::from_fn(|index| id_of(&list, index));
    let highlight = |id: &IssueId| {
        let (mut ui, _) = screen();
        select(&mut ui, id.clone());
        ui.issues.cursor = Some(crate::chain::ChainFocus::Node(1));
        ui
    };
    // renew resolves: the next row (spark), no scroll, a new pane.
    let mut ui = highlight(&renew);
    let mut next = list.clone();
    resolve(&mut next, std::slice::from_ref(&renew));
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, Some(spark.clone()));
    assert_eq!(ui.issues.cursor, None, "another issue starts its pane over");
    // sync, the last row, resolves: the previous row.
    let mut ui = highlight(&sync);
    let mut next = list.clone();
    resolve(&mut next, std::slice::from_ref(&sync));
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, Some(spark.clone()));
    // renew and spark resolve together: the first survivor after them.
    let mut ui = highlight(&renew);
    let mut next = list.clone();
    resolve(&mut next, &[renew.clone(), spark.clone()]);
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, Some(sync.clone()));
    // crash, the last Critical, resolves: the first Needs attention, across the border.
    let mut ui = highlight(&crash);
    let mut next = list.clone();
    resolve(&mut next, std::slice::from_ref(&crash));
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, Some(renew.clone()));
    // The same with Needs attention folded: the previous visible row.
    let mut ui = highlight(&crash);
    set_folded(&mut ui, IssueGroup::NeedsAttention, true);
    assert_eq!(reconcile(&mut ui, Some(&list)), None, "nothing changed");
    assert_eq!(ui.issues.selected, Some(crash.clone()));
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, Some(store.clone()));
    // A merge still wins, and scrolls to the issue it merged into.
    let mut ui = highlight(&renew);
    let mut next = list.clone();
    resolve(&mut next, std::slice::from_ref(&renew));
    next.open
        .iter_mut()
        .find(|issue| issue.id == sync)
        .expect("sync")
        .members
        .push(renew.clone());
    assert_eq!(
        reconcile(&mut ui, Some(&next)).as_deref(),
        Some(sync.as_str())
    );
    assert_eq!(ui.issues.selected, Some(sync.clone()));
    // No recorded order (a state built without a list): the first issue, scrolled to.
    let (mut ui, _) = screen();
    ui.issues = IssuesUi {
        tab: IssueTab::Open,
        folded: ui.issues.folded.clone(),
        selected: Some(renew.clone()),
        ..IssuesUi::default()
    };
    let mut next = list.clone();
    resolve(&mut next, std::slice::from_ref(&renew));
    assert_eq!(
        reconcile(&mut ui, Some(&next)).as_deref(),
        Some(store.as_str())
    );
    assert_eq!(ui.issues.selected, Some(store.clone()));
    // A tab shown before any list: no recorded order either.
    let (mut ui, _) = screen();
    set_tab(&mut ui, IssueTab::Watching, None);
    assert!(ui.issues.order.is_empty());
    set_tab(&mut ui, IssueTab::Open, None);
    ui.issues.selected = Some(renew.clone());
    assert_eq!(
        reconcile(&mut ui, Some(&next)).as_deref(),
        Some(store.as_str())
    );
    // An empty tab: nothing highlighted, nothing to scroll to.
    let mut ui = highlight(&renew);
    let mut next = list.clone();
    resolve(
        &mut next,
        &[store.clone(), crash, renew.clone(), spark, sync],
    );
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, None);
    // The same rule on Watching: the first watched issue resolves, the next one.
    let (mut ui, _) = screen();
    set_tab(&mut ui, IssueTab::Watching, Some(&list));
    let watched: Vec<IssueId> = list.watching.iter().map(|issue| issue.id.clone()).collect();
    assert_eq!(ui.issues.selected, Some(watched[0].clone()));
    assert_eq!(ui.issues.order, watched);
    let mut next = list.clone();
    next.watching.remove(0);
    next.counts.watching -= 1;
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, Some(watched[1].clone()));
    // ... and the last one, the previous one.
    let mut ui = highlight(&store);
    set_tab(&mut ui, IssueTab::Watching, Some(&list));
    select(&mut ui, watched[1].clone());
    let mut next = list.clone();
    next.watching.remove(1);
    next.counts.watching -= 1;
    assert_eq!(reconcile(&mut ui, Some(&next)), None);
    assert_eq!(ui.issues.selected, Some(watched[0].clone()));
}

#[test]
fn a_group_cut_from_the_list_keeps_its_header_and_says_how_many_more() {
    let (_, mut list) = screen();
    // The host sent the Critical issues only (an older host, or a cut list).
    list.open
        .retain(|issue| issue.severity == IssueSeverity::Critical);
    list.counts.needs_attention = 413;
    assert_eq!(
        groups(&list),
        vec![IssueGroup::Critical, IssueGroup::NeedsAttention]
    );
    assert_eq!(group_more(&list, IssueGroup::NeedsAttention), 413);
    assert_eq!(group_more(&list, IssueGroup::Critical), 0);
    // Resolved today: more resolved than sent.
    list.counts.resolved = 120;
    assert_eq!(resolved_more(&list), 120 - list.resolved.len() as u32);
}

#[test]
fn a_group_folded_with_the_mouse_keeps_the_cursor_near_it() {
    // A click on the header of the group of the highlighted row folds it: the row is
    // no stop any more, the cursor counts from the header of its group. k goes to the
    // row above that header, j stays on it (the last stop).
    let (mut ui, list) = screen();
    select(&mut ui, id_of(&list, 3));
    set_folded(&mut ui, IssueGroup::NeedsAttention, true);
    press(&mut ui, &list, KeyInput::char("k"));
    assert_eq!(ui.issues.header, None);
    assert_eq!(
        ui.issues.selected,
        Some(id_of(&list, 1)),
        "the row above the header"
    );
    let (mut ui, list) = screen();
    select(&mut ui, id_of(&list, 3));
    set_folded(&mut ui, IssueGroup::NeedsAttention, true);
    press(&mut ui, &list, KeyInput::char("j"));
    assert_eq!(
        ui.issues.header,
        Some(IssueGroup::NeedsAttention),
        "the folded header is the last stop"
    );
}

#[test]
fn escape_after_another_detail_asks_again_only_for_a_full_why_on_screen() {
    let (mut ui, list) = screen();
    let app = list.open[4].cause.key.clone();
    // `w` on the OutOfSync Application: its detail.
    select(&mut ui, id_of(&list, 4));
    assert_eq!(
        sent(&press(&mut ui, &list, KeyInput::char("w")).effects),
        vec![Command::OpenDetail { key: app.clone() }]
    );
    // Another issue: its detail opens (Enter), Escape closes it: the pane shows that
    // issue, not the Application, so nothing is asked again.
    select(&mut ui, id_of(&list, 1));
    let outcome = press(&mut ui, &list, KeyInput::plain(KeyName::Enter));
    assert_eq!(
        sent(&outcome.effects),
        vec![Command::OpenDetail {
            key: list.open[1].cause.key.clone()
        }]
    );
    let outcome = press(&mut ui, &list, KeyInput::plain(KeyName::Escape));
    assert_eq!(sent(&outcome.effects), vec![Command::CloseDetail]);
    // The host holds no detail any more: leaving the screen has nothing to close.
    assert!(sent(&crate::keys::go_to(&mut ui, Screen::Pods)).is_empty());
    // While the full "Why?" is on screen, a detail opened over it (⌘K, a node) and
    // closed asks for the Application again.
    let (mut ui, list) = screen();
    select(&mut ui, id_of(&list, 4));
    press(&mut ui, &list, KeyInput::char("w"));
    let other = list.open[1].cause.key.clone();
    crate::keys::open_detail(
        &mut ui,
        TableId::Resources,
        other,
        kd_api::detail::DetailTab::Overview,
    );
    let outcome = press(&mut ui, &list, KeyInput::plain(KeyName::Escape));
    assert_eq!(
        sent(&outcome.effects),
        vec![Command::CloseDetail, Command::OpenDetail { key: app }]
    );
}

#[test]
fn the_menu_of_the_pane_closes_when_the_list_takes_the_focus() {
    let (mut ui, list) = screen();
    press(&mut ui, &list, KeyInput::char("w"));
    assert_eq!(ui.focus, Region::Chain);
    ui.pane.menu = true;
    press(
        &mut ui,
        &list,
        KeyInput {
            shift: true,
            ..KeyInput::plain(KeyName::Tab)
        },
    );
    assert_eq!(ui.focus, Region::Table);
    assert!(
        !ui.pane.menu,
        "Shift+Tab back to the list closes the ⋯ menu"
    );
    // A click on the highlighted row (the focus moves to the list) as well.
    ui.focus = Region::Chain;
    ui.pane.menu = true;
    crate::keys::focus_region(&mut ui, Region::Table);
    assert!(!ui.pane.menu);
}

#[test]
fn a_double_click_through_the_drawer_opens_the_cause_of_the_row() {
    let (mut ui, list) = screen();
    ui.window.width = 1_100.0;
    ui.pane.open = false;
    // The first click highlights the row and opens the drawer over it.
    let issue = list.open[3].clone();
    select(&mut ui, issue.id.clone());
    note_row_click(&mut ui, &issue);
    assert!(ui.pane_visible() && !ui.pane_docked());
    // The second click lands in the drawer: a click there is ignored, its double click
    // opens the cause of the row.
    assert!(
        crate::keys::chain_click(&mut ui, |_| vec![Effect::CopyChain(
            crate::chain::CopyFormat::Markdown
        )])
        .is_empty()
    );
    let effects = drawer_double_click(&mut ui, &KindList::default());
    assert_eq!(
        sent(&effects),
        vec![Command::OpenDetail {
            key: issue.cause.key.clone()
        }]
    );
    // Docked (1 440 px): no guard, the pane's double click does nothing.
    let (mut ui, list) = screen();
    let issue = list.open[3].clone();
    select(&mut ui, issue.id.clone());
    note_row_click(&mut ui, &issue);
    assert!(drawer_double_click(&mut ui, &KindList::default()).is_empty());
}

/// Enter and a double click open what the button of the pane says (I1, I5); the menu of the
/// row keeps the object that the row names.
#[test]
fn a_problem_opens_the_cause_that_its_chain_tags() {
    let opens = |key: &ObjectKey| vec![Command::OpenDetail { key: key.clone() }];
    for (issue, kind) in [
        (fixture::lone_issue(), Kind::SecretStore),
        (fixture::unsure_issue(), Kind::SecretStore),
        (
            fixture::workload_issue(),
            fixture::workload_issue().cause.key.kind,
        ),
        // Its Secret does not exist: there is only the Pod to look at.
        (fixture::absent_secret_issue(), Kind::Pod),
    ] {
        let (mut ui, mut list) = screen();
        list.open[0] = issue.clone();
        select(&mut ui, issue.id.clone());
        let outcome = press(&mut ui, &list, KeyInput::plain(KeyName::Enter));
        let key = match sent(&outcome.effects).as_slice() {
            [Command::OpenDetail { key }] => key.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(key.kind, kind);
        // The first click opens the drawer over the row, the second one lands in it.
        let (mut ui, _) = screen();
        ui.window.width = 1_100.0;
        ui.pane.open = false;
        select(&mut ui, issue.id.clone());
        note_row_click(&mut ui, &issue);
        let effects = drawer_double_click(&mut ui, &KindList::default());
        assert_eq!(sent(&effects), opens(&key));
        let menu = row_menu(&issue).expect("the menu of the row");
        assert_eq!(menu.key, issue.cause.key);
    }
}

#[test]
fn the_buttons_of_the_drawer_ignore_the_second_click_of_a_double_click() {
    // Under 1 280 px the first click on the Application row opens the drawer over it;
    // the second click lands on "See the full why" (or on the copy button of "Check
    // the permission"), then the double click reaches the drawer.
    let (mut ui, list) = screen();
    ui.window.width = 1_100.0;
    ui.pane.open = false;
    let issue = list.open[4].clone();
    let app = issue.cause.key.clone();
    assert!(has_full_why(&app));
    select(&mut ui, issue.id.clone());
    note_row_click(&mut ui, &issue);
    assert!(
        !pane_click_acts(&ui),
        "the guard runs: the copy button copies nothing"
    );
    assert!(full_why_click(&mut ui, app.clone()).is_empty());
    assert_eq!((&ui.issues.why, &ui.issues.detail_sent), (&None, &None));
    // The double click opens the cause of the row, once, as the docked row does.
    let effects = drawer_double_click(&mut ui, &KindList::default());
    assert_eq!(
        sent(&effects),
        vec![Command::OpenDetail { key: app.clone() }]
    );
    let (mut docked, _) = screen();
    select(&mut docked, issue.id.clone());
    assert_eq!(
        sent(&open_cause(&mut docked, &issue, &KindList::default())),
        sent(&effects)
    );
    // Escape closes that detail; leaving the screen then closes nothing more.
    let escape = press(&mut ui, &list, KeyInput::plain(KeyName::Escape));
    assert_eq!(sent(&escape.effects), vec![Command::CloseDetail]);
    assert_eq!((&ui.issues.why, &ui.issues.detail_sent), (&None, &None));
    let leave = crate::keys::go_to(&mut ui, Screen::Pods);
    assert!(
        !sent(&leave).contains(&Command::CloseDetail),
        "{:?}",
        sent(&leave)
    );
    // Once the guard has passed, the button asks for the full why.
    let (mut ui, list) = screen();
    ui.window.width = 1_100.0;
    ui.pane.open = false;
    let issue = list.open[4].clone();
    select(&mut ui, issue.id.clone());
    note_row_click(&mut ui, &issue);
    let Clock::Fixed(at) = ui.clock else {
        panic!("a fixed clock");
    };
    ui.clock = Clock::Fixed(at + crate::state::CLICK_GUARD);
    assert!(pane_click_acts(&ui));
    assert_eq!(
        sent(&full_why_click(&mut ui, app.clone())),
        vec![Command::OpenDetail { key: app }]
    );
}

/// The subscription lasts the session, whatever the screen (the sidebar shows the count
/// of open issues everywhere): once per context generation.
#[test]
fn the_subscription_lasts_the_session() {
    // Once a context is open.
    assert_eq!(
        subscription(None, 1),
        Some((Command::SubscribeIssues, Some(1)))
    );
    assert_eq!(subscription(Some(1), 1), None);
    // An engine rebuild or a context switch: again, once.
    assert_eq!(
        subscription(Some(1), 2),
        Some((Command::SubscribeIssues, Some(2)))
    );
    assert_eq!(subscription(Some(2), 2), None);
}

/// Opening the Issues screen at launch, and moving over it, sends only the
/// subscriptions: no `OpenDetail` of a drawer, no chain request.
#[test]
fn opening_the_screen_sends_only_the_subscriptions() {
    let (mut ui, list) = screen();
    let source = crate::source::Source::fixture(fixture::issues_view());
    let frame = source.frame();
    // The pane asks the core for nothing: no drawer opens by itself, none waits to
    // ask for a detail.
    assert!(ui.detail.is_none());
    assert_eq!(crate::drawer::take_due(&mut ui), None);
    // The subscriptions.
    let mut commands = Vec::new();
    if let Some(command) =
        crate::overview::subscription_due(None, frame.context_gen(), ui.overview.range)
    {
        commands.push(command);
    }
    if let Some((command, _)) = subscription(None, frame.context_gen()) {
        commands.push(command);
    }
    assert_eq!(
        commands,
        vec![
            Command::SubscribeOverview {
                range: kd_api::OverviewRange::Day
            },
            Command::SubscribeIssues
        ]
    );
    // Then the keys of the list and of the pane send nothing either.
    for input in [
        KeyInput::char("j"),
        KeyInput::plain(KeyName::End),
        KeyInput::char("2"),
        KeyInput::char("1"),
        KeyInput::plain(KeyName::Tab),
        KeyInput::char("k"),
        KeyInput::plain(KeyName::Escape),
    ] {
        let outcome = press(&mut ui, &list, input.clone());
        assert!(sent(&outcome.effects).is_empty(), "{input:?}");
    }
}

#[test]
fn s_opens_a_shell_in_the_pod_of_the_chain_with_its_protected_flow() {
    let (mut ui, list) = screen();
    // The store issue: its chain starts at a Pod.
    let outcome = press(&mut ui, &list, KeyInput::char("s"));
    let pod = list.open[0]
        .chain
        .as_ref()
        .map(|chain| chain.start.clone())
        .expect("a chain");
    assert_eq!(pod.kind, Kind::Pod);
    assert_eq!(
        sent(&outcome.effects),
        vec![Command::OpenDetail { key: pod.clone() }]
    );
    assert_eq!(ui.protected.exec_pending, Some(pod));
    // The Application has no Pod: `s` does nothing.
    let (mut ui, _) = screen();
    select(&mut ui, id_of(&list, 4));
    assert!(!press(&mut ui, &list, KeyInput::char("s")).handled);
    let _ = argo::applications();
}

// ---------------------------------------------------------------- healthy strip

/// Any source of the page that was refused, or that could not be read.
#[test]
fn a_source_that_is_missing_leaves_the_page_read_in_part() {
    let now = fixture::NOW;
    let (summary, _) = fixture::overview::fixture(now, kd_api::OverviewRange::Day);
    let mut list = fixture::issue_list();
    assert!(!read_in_part(None, None), "nothing was read yet");
    assert!(!read_in_part(Some(&list), Some(&summary)));

    let mut events = summary.clone();
    events.warnings.freshness = Freshness::Forbidden { at: now };
    assert!(read_in_part(Some(&list), Some(&events)));
    let mut claims = summary.clone();
    let failed = |code| Reading::Failed { code, at: now };
    claims.kinds.persistent_volume_claims = failed(Code::WatchUnreachable);
    assert!(read_in_part(Some(&list), Some(&claims)));
    // The cluster does not serve the kind: there is nothing to read.
    claims.kinds.persistent_volume_claims = failed(Code::DetailNotFound);
    assert!(!read_in_part(Some(&list), Some(&claims)));

    list.unreadable = vec![IssueSource::Deployments];
    assert!(read_in_part(Some(&list), Some(&summary)));
}

#[test]
fn the_stats_read_the_dashboard_and_say_when_they_cannot() {
    let catalog = Catalog::english_utc();
    let now = fixture::NOW;
    let (mut summary, series) = fixture::overview::fixture(now, kd_api::OverviewRange::Day);
    let all = stats(&catalog, Some(&summary), Some(&series), None);
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].label, "Pods running");
    assert_eq!(all[0].value.as_deref(), Some("49,268"));
    assert_eq!(all[0].of.as_deref(), Some("/ 50,000"));
    assert_eq!(all[1].value.as_deref(), Some("493"));
    assert_eq!(all[2].of.as_deref(), Some("was 310"));
    assert!(all[2].worse, "more restarts than a day ago");
    assert!(all.iter().all(|stat| stat.spark.len() > 1));
    // Nodes refused: "—" and why.
    summary.kinds.nodes = Reading::<NodeCounts>::Forbidden { at: now };
    let all = stats(&catalog, Some(&summary), Some(&series), None);
    assert_eq!(all[1].value, None);
    assert_eq!(
        all[1].reason.as_deref(),
        Some("Can't read Nodes: forbidden")
    );
    // Its reading failed: it is not still reading.
    let code = Code::WatchUnreachable;
    summary.kinds.nodes = Reading::<NodeCounts>::Failed { code, at: now };
    let all = stats(&catalog, Some(&summary), Some(&series), None);
    assert_eq!(all[1].reason.as_deref(), Some("Can't read Nodes"));
    // Before the first summary.
    let none = stats(&catalog, None, None, None);
    assert!(
        none.iter()
            .all(|stat| stat.value.is_none() && stat.reason.is_some())
    );
    assert_eq!(
        StatKind::Secrets.target(),
        crate::overview::Target::View(Screen::ExternalSecrets, kd_api::view::ListView::Failing)
    );
    let _ = ResourceId::of("", "nodes");
}

/// A list that was refused is not an empty one.
#[test]
fn a_refused_list_is_not_counted_as_none() {
    let catalog = Catalog::english_utc();
    let now = fixture::NOW;
    let (whole, series) = fixture::overview::fixture(now, kd_api::OverviewRange::Day);
    let refused = Freshness::Forbidden { at: now };
    // Of each stat: its value, its total and why it has none.
    let read = |change: &dyn Fn(&mut OverviewSummary), unreadable: &[IssueSource]| {
        let mut summary = whole.clone();
        change(&mut summary);
        let list = IssueList {
            unreadable: unreadable.to_vec(),
            ..IssueList::empty(now)
        };
        let all = stats(&catalog, Some(&summary), Some(&series), Some(&list));
        let [pods, _, restarts, secrets] = all.try_into().expect("four stats");
        [pods, restarts, secrets].map(|stat| (stat.value, stat.of, stat.reason))
    };
    let some = |text: &str| Some(text.to_string());
    let no_secret = |summary: &mut OverviewSummary| {
        summary.external_secrets.total = 0;
        summary.external_secrets.segments = Default::default();
        summary.external_secrets.freshness = refused.clone();
    };
    let no_pod = |summary: &mut OverviewSummary| {
        summary.pods.counts = Default::default();
        summary.pods.freshness = refused.clone();
    };

    let [_, _, secrets] = read(&no_secret, &[IssueSource::ExternalSecrets]);
    let why = "Can't read ExternalSecrets: forbidden";
    assert_eq!(secrets, (None, None, some(why)));
    let [pods, restarts, _] = read(&no_pod, &[IssueSource::Pods]);
    let why = "Can't read Pods: forbidden";
    assert_eq!(pods, (None, None, some(why)));
    assert_eq!(restarts, (None, None, some(why)));

    // One namespace of the Pods was read, with a Pod in it or without.
    let one_pod = |summary: &mut OverviewSummary| {
        no_pod(summary);
        summary.pods.counts.running = 1;
    };
    let [pods, ..] = read(&one_pod, &[IssueSource::Pods]);
    assert_eq!(pods, (some("1"), some("/ 1"), None));
    let [pods, ..] = read(&no_pod, &[]);
    assert_eq!(pods, (some("0"), some("/ 0"), None));
    // The cluster has none.
    let none = |summary: &mut OverviewSummary| {
        no_secret(summary);
        summary.external_secrets.freshness = whole.external_secrets.freshness.clone();
    };
    let [_, _, secrets] = read(&none, &[]);
    assert_eq!(secrets, (some("0"), some("/ 0"), None));
}

// ---------------------------------------------------------------- the permission

const CONTEXT: Option<&str> = Some("prod-eu-west");

#[test]
fn the_standard_denial_gives_the_can_i_command() {
    let denial = parse_denial(fixture::DENIAL_MESSAGE).expect("the standard denial");
    assert_eq!(
        denial,
        Denial {
            verb: "get".to_string(),
            resource: "secrets".to_string(),
            group: String::new(),
            namespace: Some("vault".to_string()),
            account_namespace: "checkout".to_string(),
            account: "eso-reader".to_string(),
        }
    );
    assert_eq!(
        can_i_command(&denial, CONTEXT).as_deref(),
        Some(
            "kubectl auth can-i get secrets -n vault --as \
system:serviceaccount:checkout:eso-reader --context prod-eu-west"
        )
    );
    // Another group, a cluster-scope denial: the group after the resource, no -n.
    let denial = parse_denial(
        "applications.argoproj.io is forbidden: User \"system:serviceaccount:argocd:viewer\" \
cannot list resource \"applications\" in API group \"argoproj.io\" at the cluster scope",
    )
    .expect("a cluster-scope denial");
    assert_eq!(denial.namespace, None);
    assert_eq!(
        can_i_command(&denial, Some("arn:aws:eks:eu-west-1:123:cluster/prod")).as_deref(),
        Some(
            "kubectl auth can-i list applications.argoproj.io --as \
system:serviceaccount:argocd:viewer --context arn:aws:eks:eu-west-1:123:cluster/prod"
        )
    );
    // On an issue: from the message of its cause.
    let list = fixture::issue_list();
    assert!(permission_command(&list.open[0], CONTEXT).is_some());
    assert_eq!(permission_command(&list.open[1], CONTEXT), None);
}

#[test]
fn a_hostile_message_gives_no_box() {
    let standard = fixture::DENIAL_MESSAGE;
    let hostile = [
        // Quotes and shell in the values.
        standard.replace("eso-reader", "eso\"reader"),
        standard.replace("eso-reader", "$(id)"),
        standard.replace("eso-reader", "`id`"),
        standard.replace("\"vault\"", "\"vault; rm -rf /\""),
        standard.replace("secrets\" in API", "secrets$(id)\" in API"),
        // A line break, bidi controls, a Unicode look-alike (Cyrillic а).
        standard.replace("in the namespace", "in the\nnamespace"),
        format!("{standard}\n"),
        standard.replace("eso-reader", "eso-\u{202e}redaer"),
        standard.replace("vault", "v\u{0430}ult"),
        standard.replace("User", "Usеr"),
        // A forged second "User …" sentence.
        format!(
            "{standard}. User \"system:serviceaccount:kube-system:admin\" cannot get resource \
\"secrets\" in API group \"\" in the namespace \"kube-system\""
        ),
        // Not a service account, a verb that is not one, a subresource, no scope.
        standard.replace(
            "system:serviceaccount:checkout:eso-reader",
            "alice@example.com",
        ),
        standard.replace(
            "system:serviceaccount:checkout:eso-reader",
            "system:node:node-1",
        ),
        standard.replace("cannot get", "cannot pwn"),
        standard.replace("\"secrets\" in API", "\"pods/exec\" in API"),
        standard.replace(" in the namespace \"vault\"", ""),
        standard.replace("in the namespace \"vault\"", "in the namespace \"vault\"x"),
        String::new(),
        "permission denied".to_string(),
    ];
    for message in &hostile {
        let command = parse_denial(message).and_then(|denial| can_i_command(&denial, CONTEXT));
        assert_eq!(command, None, "{message:?}");
    }
    // A context outside the conservative charset: no box (never a partial command).
    let denial = parse_denial(standard).expect("the standard denial");
    for context in [
        None,
        Some(""),
        Some("prod eu"),
        Some("prod;id"),
        Some("prød"),
    ] {
        assert_eq!(can_i_command(&denial, context), None, "{context:?}");
    }
    // A denial built by hand with a bad part: no box either.
    let bad = Denial {
        account: "Eso".to_string(),
        ..denial
    };
    assert_eq!(can_i_command(&bad, CONTEXT), None);
}

/// The search field narrows the screen with the rules of every list: each term in the
/// title (in the language of the UI), the area, the kind, state, name or namespace of
/// the cause, or an object it names; a label term leaves nothing (an issue has none);
/// the tabs count what stays. `/` focuses the field, Escape clears it.
#[test]
fn the_search_narrows_the_issues() {
    let list = fixture::issue_list();
    let catalog = Catalog::french_utc();
    let all = NamespaceFilter::all();
    let names = |issues: &[Issue]| -> Vec<String> {
        issues
            .iter()
            .map(|issue| issue.cause.key.name.clone())
            .collect()
    };
    let open = |search: &str| names(&narrowed(&list, &all, search, &catalog).open);
    assert_eq!(open("redémarre"), ["checkout-api"], "the French title");
    assert_eq!(
        open("CRASHLOOPBACKOFF"),
        ["checkout-api"],
        "the state, any case"
    );
    assert_eq!(
        open("analytics planifié"),
        ["spark-worker"],
        "terms are ANDed"
    );
    assert_eq!(open("Certificate"), ["payments-admin-tls"], "the kind");
    let tls = narrowed(&list, &all, "tls", &catalog);
    assert_eq!(names(&tls.watching), ["analytics-tls"]);
    assert_eq!(tls.counts.watching, 1);
    assert!(open("app=web").is_empty(), "an issue has no labels");
    assert_eq!(open("  ").len(), list.open.len());
    let checkout = NamespaceFilter::one("checkout");
    assert!(
        narrowed(&list, &checkout, "spark", &catalog)
            .open
            .is_empty()
    );
    assert_eq!(
        names(&narrowed(&list, &checkout, "api", &catalog).open),
        ["checkout-api"]
    );

    // Narrowed once per change, and the sidebar keeps its count.
    let mut data = crate::source::HostData {
        issues: Some(Box::new(list)),
        ..Default::default()
    };
    let narrowing = IssueNarrowing {
        search: "spark".to_string(),
        catalog: catalog.clone(),
        ..IssueNarrowing::default()
    };
    assert!(data.narrow_issues(&narrowing));
    assert!(!data.narrow_issues(&narrowing), "already narrowed");
    assert_eq!(data.shown_issues().map(|list| list.open.len()), Some(1));
    assert_eq!(
        data.issues.as_deref().map(|list| list.counts.open()),
        Some(5)
    );

    // `/` focuses the field from the list; Escape clears it and gives the list back.
    let (mut ui, issues) = screen();
    let outcome = press(&mut ui, &issues, KeyInput::char("/"));
    assert!(outcome.handled);
    assert_eq!(outcome.effects, [Effect::Focus(FocusTarget::Filter)]);
    assert!(crate::keys::in_text_field(&ui));
    ui.issues.search = "spark".to_string();
    let outcome = press(&mut ui, &issues, KeyInput::plain(KeyName::Escape));
    assert_eq!(outcome.effects, [Effect::Focus(FocusTarget::Table)]);
    assert!(ui.issues.search.is_empty());
    assert!(!crate::keys::in_text_field(&ui));
    // The field goes with its screen: the Pods list does not start in a text field.
    press(&mut ui, &issues, KeyInput::char("/"));
    ui.show_screen(Screen::Pods);
    assert!(!crate::keys::in_text_field(&ui));
}

/// The namespaces picked for every list narrow the screen: an issue stays when its
/// cause or an affected object it names is in one of them; the tabs count what stays,
/// with no "and n more"; the sidebar count (the list of every namespace) does not
/// change.
#[test]
fn the_namespace_of_every_list_narrows_the_issues() {
    let mut list = fixture::issue_list();
    list.more_open = 4;
    // The Application of `argocd` breaks a Pod of `analytics`.
    list.open[4].affected.sample = vec![ObjectKey::namespaced(Kind::Pod, "analytics", "api-0")];
    let narrowed = in_namespace(&list, &NamespaceFilter::one("analytics"));
    let names = |issues: &[Issue]| -> Vec<String> {
        issues
            .iter()
            .map(|issue| issue.cause.key.name.clone())
            .collect()
    };
    assert_eq!(names(&narrowed.open), ["spark-worker", "search-indexer"]);
    assert_eq!(names(&narrowed.watching), ["analytics-tls"]);
    assert!(narrowed.resolved.is_empty());
    assert_eq!(narrowed.counts.critical, 0);
    assert_eq!(narrowed.counts.needs_attention, 2);
    assert_eq!(narrowed.counts.watching, 1);
    assert_eq!(narrowed.counts.resolved, 0);
    assert_eq!(narrowed.more_open, 0, "the cut of the host is not known");
    assert_eq!(group_more(&narrowed, IssueGroup::NeedsAttention), 0);

    let mut data = crate::source::HostData {
        issues: Some(Box::new(list)),
        ..Default::default()
    };
    let checkout = NamespaceFilter::one("checkout");
    assert!(data.narrow_issues(&IssueNarrowing::namespace(&checkout)));
    assert!(
        !data.narrow_issues(&IssueNarrowing::namespace(&checkout)),
        "already narrowed"
    );
    let shown = data.shown_issues().expect("a list");
    assert_eq!(shown.counts.critical, 2);
    assert_eq!(shown.open.len(), 2);
    let in_checkout = names(&shown.open);
    // Two namespaces: the issues of both, in the order of the list.
    assert!(
        data.narrow_issues(&IssueNarrowing::namespace(&NamespaceFilter::from_names([
            "checkout",
            "analytics"
        ])))
    );
    let both = names(&data.shown_issues().expect("a list").open);
    for name in in_checkout.iter().chain(&names(&narrowed.open)) {
        assert!(both.contains(name), "{name} in {both:?}");
    }
    assert_eq!(
        data.issues.as_deref().map(|list| list.counts.open()),
        Some(5),
        "the sidebar counts every namespace"
    );
    assert!(data.narrow_issues(&IssueNarrowing::namespace(&NamespaceFilter::all())));
    assert_eq!(data.shown_issues().map(|list| list.open.len()), Some(5));
}

/// `⇧Y` opens the incident report of the problem highlighted, from the list and its pane;
/// `y` still copies its chain.
#[test]
fn shift_y_opens_the_incident_report() {
    let (mut ui, list) = screen();
    for region in [Region::Table, Region::Chain] {
        ui.focus = region;
        let outcome = press(&mut ui, &list, KeyInput::char("Y"));
        assert_eq!(outcome.effects, [Effect::OpenIncident(None)], "{region:?}");
        let outcome = press(&mut ui, &list, KeyInput::char("y"));
        assert!(
            matches!(outcome.effects[..], [Effect::CopyChain(_)]),
            "{region:?}"
        );
    }
}
