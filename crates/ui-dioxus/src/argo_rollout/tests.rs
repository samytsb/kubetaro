use kd_api::argo_rollout::{RolloutRunsUpdate, RolloutStep, StepChange, VersionRole};
use kd_catalog::Locale;

use super::*;
use crate::fixture::NOW;
use crate::fixture::argo_rollout::{
    aborted, aborted_runs, blue_green, blue_green_runs, canary, canary_runs, detail, healthy,
    promote_facts, rollout,
};

fn french() -> Catalog {
    Catalog::french_utc()
}

/// The text with plain spaces.
fn plain(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn sentence(depth: &RolloutDepth, runs: Option<&RolloutRuns>) -> Said {
    let said = said(&french(), NOW, depth, runs).expect("a sentence");
    Said {
        lede: plain(&said.lede),
        sub: said.sub.as_deref().map(plain),
        ..said
    }
}

/// The step of each column that is not "to come", with its state.
fn states(depth: &RolloutDepth, runs: Option<&RolloutRuns>) -> Vec<StairState> {
    let stairs = stairs(&french(), depth, runs);
    stairs.into_iter().map(|stair| stair.state).collect()
}

#[test]
fn a_pause_says_its_step_since_when_and_what_ends_it() {
    let said = sentence(&canary(), Some(&canary_runs()));
    assert_eq!(
        said.lede,
        "En pause à l'étape 5 sur 8 depuis 12m : le Rollout n'avancera pas sans une promotion."
    );
    assert_eq!(
        said.sub.as_deref(),
        Some("La version 13 reçoit 20 % du trafic, la version stable reçoit le reste.")
    );
    // "CanaryPauseStep" says nothing more.
    assert_eq!((said.raw, said.aborted, said.run), (None, false, None));

    let mut timed = canary();
    timed.why = Some(Why::StepPause {
        step: 2,
        until: Some(NOW + 180_000),
    });
    let said = sentence(&timed, None);
    assert!(
        said.lede.contains("le Rollout reprendra tout seul ("),
        "{}",
        said.lede
    );
    assert!(!said.lede.contains("promotion"));
}

#[test]
fn the_pods_are_never_called_traffic() {
    let depth = RolloutDepth {
        by_pods: true,
        router: None,
        ..canary()
    };
    let sub = sentence(&depth, None).sub.expect("what it means");
    assert!(sub.starts_with("La version 13 a 20 % des Pods."), "{sub}");
}

#[test]
fn an_abort_names_the_step_and_the_analysis_that_ended_it() {
    let said = sentence(&aborted(), Some(&aborted_runs()));
    assert_eq!(
        said.lede,
        "Abandonné à l'étape 7 sur 8 il y a 26m : l'analyse success-rate a échoué."
    );
    assert!(said.aborted);
    assert_eq!(said.run.as_deref(), Some("checkout-api-7c9d5b6f48-13-6"));
    assert!(
        said.raw
            .expect("the message")
            .starts_with("RolloutAborted: ")
    );
    // Before the analyses are read, the step is not known: it is not said.
    let early = sentence(&aborted(), None);
    assert!(!early.lede.contains("étape"), "{}", early.lede);
    assert_eq!(early.run, None);
    // Somebody aborted it: no analysis is named, even when an old one failed.
    let mut by_hand = aborted();
    by_hand.why = Some(Why::Aborted { by_analysis: false });
    let by_hand = sentence(&by_hand, Some(&aborted_runs()));
    assert_eq!(by_hand.lede, "Mise à jour abandonnée il y a 26m.");
    assert_eq!(by_hand.run, None);
}

#[test]
fn a_healthy_rollout_says_nothing() {
    assert_eq!(said(&french(), NOW, &healthy(), None), None);
}

#[test]
fn a_preview_says_that_no_traffic_comes_to_it() {
    let said = sentence(&blue_green(), Some(&blue_green_runs()));
    assert_eq!(
        said.lede,
        "La version 8 est prête en preview depuis 4m : elle attend une promotion."
    );
    assert!(said.sub.expect("what it means").starts_with("Aucun trafic"));
    assert!(stairs(&french(), &blue_green(), None).is_empty());
}

#[test]
fn an_inconclusive_analysis_is_the_one_to_open() {
    let mut runs = canary_runs();
    runs.runs[1].phase = RunPhase::Inconclusive;
    let depth = RolloutDepth {
        why: Some(Why::Inconclusive { step: Some(3) }),
        message: Some("InconclusiveAnalysisRun".to_string()),
        ..canary()
    };
    let said = sentence(&depth, Some(&runs));
    assert_eq!(said.run.as_deref(), Some("checkout-api-7c9d5b6f48-13-2"));
    assert_eq!(said.raw.as_deref(), Some("InconclusiveAnalysisRun"));
}

#[test]
fn every_reason_has_its_sentence_in_every_language() {
    let step = Some(3);
    let reasons = [
        Why::StepPause {
            step: 3,
            until: None,
        },
        Why::StepPause {
            step: 3,
            until: Some(NOW),
        },
        Why::PreviewPause { until: None },
        Why::PreviewPause { until: Some(NOW) },
        Why::Inconclusive { step },
        Why::Inconclusive { step: None },
        Why::SpecPaused,
        Why::Analysis { step: 3 },
        Why::PrePromotion,
        Why::PostPromotion,
        Why::Experiment { step: 3 },
        Why::Pods {
            step,
            ready: 1,
            pods: 2,
        },
        Why::Pods {
            step: None,
            ready: 1,
            pods: 2,
        },
        Why::Aborted { by_analysis: true },
        Why::Aborted { by_analysis: false },
        Why::Deadline,
        Why::InvalidSpec,
        Why::Degraded,
        Why::NotObserved,
    ];
    for locale in Locale::ALL {
        let catalog = french().with_locale(locale);
        for why in &reasons {
            // Also without a date nor a number: no hole is left in the sentence.
            for (since, revision) in [(Some(NOW - 60_000), Some(13)), (None, None)] {
                let depth = RolloutDepth {
                    why: Some(why.clone()),
                    since,
                    revision,
                    ..canary()
                };
                let said = said(&catalog, NOW, &depth, None).expect("a sentence");
                for text in [Some(&said.lede), said.sub.as_ref()].into_iter().flatten() {
                    assert!(
                        !text.contains(['{', '}'])
                            && !text.contains("  ")
                            && !text.contains("rollout."),
                        "{locale:?} {why:?}: {text:?}"
                    );
                }
            }
        }
    }
}

/// After a restart, a scale, or for its first version: its Pods come, no version does.
#[test]
fn the_pods_that_come_are_those_of_a_new_version_only_while_one_comes() {
    let why = Some(Why::Pods {
        step: None,
        ready: 1,
        pods: 4,
    });
    let mut depth = RolloutDepth { why, ..canary() };
    assert_eq!(
        sentence(&depth, None).lede,
        "Les Pods de la nouvelle version arrivent : 1 prêts sur 4."
    );
    depth.in_progress = false;
    assert_eq!(
        sentence(&depth, None).lede,
        "Ses Pods arrivent : 1 prêts sur 4."
    );
}

#[test]
fn the_steps_stand_where_the_rollout_is() {
    use StairState::{Done, Next, Now, Stopped};
    assert_eq!(
        states(&canary(), None),
        [Done, Done, Done, Done, Now, Next, Next, Next, Next]
    );
    // An abort resets the index: the step of the analysis that failed stands for it.
    assert_eq!(
        states(&aborted(), Some(&aborted_runs())),
        [Done, Done, Done, Done, Done, Done, Stopped, Next, Next]
    );
    // Without it nobody knows: nothing is said to be done.
    assert_eq!(states(&aborted(), None), [Next; 9]);
    assert_eq!(states(&healthy(), None), [Done; 9]);
}

#[test]
fn a_step_is_as_high_as_its_share_of_the_whole_weight() {
    let mut depth = canary();
    depth.plan = Plan::Canary {
        steps: vec![
            RolloutStep {
                kind: StepKind::Weight { weight: 250 },
                weight: 250,
            },
            RolloutStep {
                kind: StepKind::Pause {
                    seconds: Some(3_600),
                },
                weight: 250,
            },
        ],
        done: 0,
        max_weight: 1_000,
    };
    let stairs = stairs(&french(), &depth, None);
    let weights: Vec<(f64, f64)> = stairs
        .iter()
        .map(|stair| (stair.from, stair.weight))
        .collect();
    assert_eq!(weights, [(0.0, 25.0), (25.0, 25.0), (25.0, 100.0)]);
    let words: Vec<String> = stairs
        .iter()
        .map(|stair| plain(&format!("{} {}", stair.name, stair.what)))
        .collect();
    assert_eq!(words, ["Poids 25 %", "Pause 1h", "Terminé devient stable"]);
}

#[test]
fn nothing_is_waited_for_when_nothing_is_asked_for() {
    let key = rollout();
    let still = RolloutDepth {
        has_analyses: false,
        ..healthy()
    };
    assert_eq!(runs_of(&None, &key, &still), Runs::NotAsked);
    assert_eq!(runs_of(&None, &key, &healthy()), Runs::Reading);
    assert_eq!(runs_of(&None, &key, &canary()), Runs::Reading);
    let mut data = None;
    let update = RolloutRunsUpdate {
        key: key.clone(),
        state: RolloutRunsState::Read {
            runs: Box::new(canary_runs()),
        },
    };
    apply(&mut data, Event::RolloutRunsUpdated { update });
    assert_eq!(runs_of(&data, &key, &canary()).read(), Some(&canary_runs()));
    // Those of another Rollout are not shown.
    let mut other = key;
    other.name = "catalog-web".to_string();
    assert_eq!(runs_of(&data, &other, &canary()), Runs::Reading);
}

#[test]
fn the_orders_are_those_of_where_it_stands() {
    use RolloutOrder::{Abort, Promote, PromoteFull, Restart, Retry};
    let screen = crate::fixture::screen_two();
    let frame = crate::source::Source::fixture(screen).frame();
    let of = |depth: RolloutDepth| {
        let detail = detail(depth);
        orders(stage_of(&frame, Some(&detail), &detail.key))
    };
    assert_eq!(of(canary()), [Promote, Abort, PromoteFull, Restart]);
    assert_eq!(of(aborted()), [Retry, Restart]);
    assert_eq!(of(healthy()), [Restart]);
    let held = RolloutDepth {
        why: Some(Why::SpecPaused),
        ..healthy()
    };
    assert_eq!(of(held), [Promote, Restart]);
    // Neither its detail nor its row is held: what is always possible.
    assert_eq!(orders(stage_of(&frame, None, &rollout())), [Restart]);
}

#[test]
fn the_popup_says_the_version_the_step_and_the_traffic() {
    let catalog = french();
    let rows = |order, facts: Option<&RolloutFacts>, held| -> Vec<String> {
        change_rows(&catalog, order, facts, held, Some(12))
            .into_iter()
            .map(|row| {
                let before = row.before.map(|before| format!("{before} -> "));
                let note = row.note.map(|note| format!(" ({note})"));
                plain(&format!(
                    "{}: {}{}{}",
                    row.label,
                    before.unwrap_or_default(),
                    row.after,
                    note.unwrap_or_default()
                ))
            })
            .collect()
    };
    let facts = promote_facts();
    let depth = canary();
    let read = rows(RolloutOrder::Promote, Some(&facts), Some(&depth));
    assert_eq!(
        read,
        [
            "Version: 12 -> 13",
            "Étape: 5 -> 6 (sur 8)",
            "Trafic: 20 % -> 50 % (vers la nouvelle version)",
        ]
    );
    // As many rows while it reads: nothing moves under the pointer.
    assert_eq!(
        rows(RolloutOrder::Promote, None, Some(&depth)).len(),
        read.len()
    );
    let abort = RolloutFacts {
        step: None,
        weight: Some((20, 0)),
        ..facts.clone()
    };
    assert_eq!(
        rows(RolloutOrder::Abort, Some(&abort), Some(&depth))[0],
        "Version: 13 -> 12"
    );
    assert_eq!(rows(RolloutOrder::Abort, None, Some(&depth)).len(), 2);
    let restart = RolloutFacts {
        step: None,
        weight: None,
        ..facts
    };
    assert_eq!(
        rows(RolloutOrder::Restart, Some(&restart), Some(&depth)),
        ["Version: 13"]
    );
}

#[test]
fn the_popup_says_what_happens_to_the_traffic() {
    let catalog = french();
    let say = |order, facts: &RolloutFacts| plain(&effects(&catalog, order, Some(facts)).join(" "));
    let facts = promote_facts();
    let promote = say(RolloutOrder::Promote, &facts);
    assert!(
        promote.starts_with("La nouvelle version recevra 50 % du trafic"),
        "{promote}"
    );
    let by_pods = RolloutFacts {
        by_pods: true,
        ..facts.clone()
    };
    let promote = say(RolloutOrder::Promote, &by_pods);
    assert!(
        promote.starts_with("La nouvelle version aura 50 % des Pods."),
        "{promote}"
    );
    // A pause step gives no weight: saying the traffic changes would be false.
    let same = RolloutFacts {
        weight: Some((20, 20)),
        ..facts.clone()
    };
    assert!(say(RolloutOrder::Promote, &same).contains("ne change pas le trafic"));
    let last = RolloutFacts {
        step: Some(StepChange {
            from: Some(8),
            to: None,
            count: 8,
        }),
        weight: Some((50, 100)),
        ..facts.clone()
    };
    assert!(say(RolloutOrder::Promote, &last).starts_with("C'est la dernière étape"));
    let blue_green = RolloutFacts {
        canary: false,
        step: None,
        weight: None,
        ..facts.clone()
    };
    assert!(say(RolloutOrder::Promote, &blue_green).contains("bascule d'un coup"));
    assert!(say(RolloutOrder::Abort, &blue_green).contains("Le trafic ne change pas"));
    assert!(say(RolloutOrder::Abort, &facts).starts_with("Tout le trafic revient"));
    let full = RolloutFacts {
        skips_analyses: true,
        ..facts
    };
    assert!(say(RolloutOrder::PromoteFull, &full).contains("plus rien ne vérifiera"));
    assert_eq!(
        effects(&catalog, RolloutOrder::Abort, None),
        ["Lecture du Rollout…"]
    );
}

#[test]
fn a_version_without_its_replica_set_has_the_number_of_the_rollout() {
    let depth = canary();
    let runs = canary_runs();
    let number = |runs, index: usize| number_of(&depth, runs, index, &depth.versions[index]);
    assert_eq!(
        (number(Some(&runs), 0), number(Some(&runs), 1)),
        (Some(13), Some(12))
    );
    assert_eq!((number(None, 0), number(None, 1)), (Some(13), None));
    assert_eq!(depth.versions[1].role, VersionRole::Stable);
}
