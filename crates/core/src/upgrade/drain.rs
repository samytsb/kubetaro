//! What a drain of the Nodes meets, by the rules of `kubectl drain`
//! (`k8s.io/kubectl/pkg/drain/filters.go`) and of the eviction
//! (`pkg/registry/core/pod/storage/eviction.go`).
//!
//! - **A drain leaves** the Pods the kubelet started from a file, those of a DaemonSet, those
//!   that ended. What it leaves blocks nothing.
//! - **A budget holds** the Pods it selects, but for one that is Pending or being deleted, and
//!   for one that is not ready when the budget lets them go. A budget that holds no Pod blocks
//!   nothing, even with `disruptionsAllowed: 0`.
//! - **Two budgets on one Pod** is an error of the eviction, whatever they allow.
//! - **A Pod without a controller** stops the drain, which the app never forces.

use std::collections::{BTreeMap, BTreeSet};

use kd_api::upgrade::{DrainCheck, Finding, FindingWhat};
use kd_api::{Kind, ObjectKey};

use super::wire::{BudgetFact, PodFact, clean};
use super::{findings, objects};
use crate::kinds::engine_kind;

/// What was read for the drain. `None`: it could not be.
#[derive(Debug, Default)]
pub(super) struct DrainFacts {
    pub(super) pods: Option<Vec<PodFact>>,
    pub(super) budgets: Option<Vec<BudgetFact>>,
    /// The workloads with one replica.
    pub(super) single: Vec<ObjectKey>,
    /// The claims, by namespace and name, whose volume is on one Node.
    pub(super) claims_on_a_node: BTreeSet<(String, String)>,
}

/// Works out what a drain meets.
pub(super) fn check(facts: DrainFacts) -> DrainCheck {
    let pods_read = facts.pods.is_some();
    let pods: Vec<PodFact> = facts
        .pods
        .unwrap_or_default()
        .into_iter()
        .filter(is_drained)
        .collect();
    let mut rows = Vec::new();
    let mut open = 0;
    let mut in_budgets: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for budget in facts.budgets.iter().flatten() {
        let mut held = Vec::new();
        let mut covers_one = !pods_read && budget.covers > 0;
        for (index, pod) in pods.iter().enumerate() {
            if pod.pending || !selects(budget, pod) {
                continue;
            }
            covers_one = true;
            in_budgets.entry(index).or_default().push(&budget.name);
            if pod.ready || !lets_unready_go(budget) {
                held.push(pod);
            }
        }
        if !covers_one {
            continue;
        }
        let what = if budget.unread {
            FindingWhat::BudgetUnread
        } else if budget.allowed > 0 || (pods_read && held.is_empty()) {
            open += 1;
            continue;
        } else if budget.failed {
            FindingWhat::BudgetFailed
        } else if budget.needs >= budget.covers {
            FindingWhat::BudgetNever {
                needs: budget.needs,
                covers: budget.covers,
            }
        } else {
            FindingWhat::BudgetWaits {
                needs: budget.needs,
                ready: budget.ready,
                more: budget.needs.saturating_add(1).saturating_sub(budget.ready),
            }
        };
        rows.push(Finding {
            sure: what != FindingWhat::BudgetUnread,
            kind: "PodDisruptionBudget".to_string(),
            about: objects([ObjectKey {
                kind: engine_kind("policy", "poddisruptionbudgets"),
                namespace: Some(budget.namespace.clone()),
                name: budget.name.clone(),
            }]),
            nodes: nodes_of(held),
            what,
        });
    }
    rows.extend(several_budgets(&pods, in_budgets));
    for pod in &pods {
        let on_its_node = || {
            pod.claims.iter().any(|claim| {
                let claim = (pod.namespace.clone(), claim.clone());
                facts.claims_on_a_node.contains(&claim)
            })
        };
        let (sure, what) = if pod.controller.is_none() {
            (true, FindingWhat::NoController)
        } else if on_its_node() {
            (false, FindingWhat::NodeVolume)
        } else {
            continue;
        };
        rows.push(Finding {
            sure,
            kind: "Pod".to_string(),
            about: objects([key_of(pod)]),
            nodes: nodes_of([pod]),
            what,
        });
    }
    DrainCheck {
        findings: findings(rows),
        budgets_open: facts.budgets.is_some().then_some(open),
        pods_read,
        single: objects(facts.single),
        empty_dirs: objects(pods.iter().filter(|pod| pod.empty_dir).map(key_of)),
    }
}

/// Whether a drain of its Node evicts this Pod.
fn is_drained(pod: &PodFact) -> bool {
    pod.node.is_some()
        && !pod.mirror
        && !pod.ended
        && !pod.leaving
        && pod.controller.as_deref() != Some("DaemonSet")
}

fn selects(budget: &BudgetFact, pod: &PodFact) -> bool {
    budget.namespace == pod.namespace
        && budget
            .selector
            .as_ref()
            .is_some_and(|selector| selector.matches(|key| pod.labels.get(key).map(String::as_str)))
}

/// Whether a Pod that is not ready goes without counting: always when the budget says so,
/// else while enough others are ready.
fn lets_unready_go(budget: &BudgetFact) -> bool {
    budget.unready_may_go || (budget.needs > 0 && budget.ready >= budget.needs)
}

/// The Pods in several budgets, one finding for each set of budgets.
fn several_budgets(pods: &[PodFact], in_budgets: BTreeMap<usize, Vec<&str>>) -> Vec<Finding> {
    let mut sets: BTreeMap<(&str, Vec<&str>), Vec<&PodFact>> = BTreeMap::new();
    for (index, mut budgets) in in_budgets {
        if let Some(pod) = pods.get(index).filter(|_| budgets.len() > 1) {
            budgets.sort_unstable();
            sets.entry((&pod.namespace, budgets)).or_default().push(pod);
        }
    }
    sets.into_iter()
        .map(|((_, budgets), pods)| Finding {
            sure: true,
            kind: "Pod".to_string(),
            about: objects(pods.iter().map(|pod| key_of(pod))),
            nodes: nodes_of(pods),
            what: FindingWhat::SeveralBudgets {
                budgets: budgets.into_iter().map(clean).collect(),
            },
        })
        .collect()
}

fn key_of(pod: &PodFact) -> ObjectKey {
    ObjectKey {
        kind: Kind::Pod,
        namespace: Some(pod.namespace.clone()),
        name: pod.name.clone(),
    }
}

/// The Nodes of `pods`, once each.
fn nodes_of<'a>(pods: impl IntoIterator<Item = &'a PodFact>) -> Vec<String> {
    let nodes: BTreeSet<String> = pods
        .into_iter()
        .filter_map(|pod| pod.node.as_deref().map(clean))
        .collect();
    nodes.into_iter().collect()
}

/// The workloads of one kind with one replica.
pub(super) fn workload_key(plural: &str, namespace: Option<String>, name: String) -> ObjectKey {
    ObjectKey {
        kind: engine_kind("apps", plural),
        namespace,
        name,
    }
}

#[cfg(test)]
mod tests {
    use kd_api::upgrade::ObjectList;
    use serde_json::json;

    use super::*;
    use crate::kinds::Selector;

    fn pod(name: &str, node: &str) -> PodFact {
        PodFact {
            namespace: "shop".to_string(),
            name: name.to_string(),
            labels: BTreeMap::from([("app".to_string(), "web".to_string())]),
            node: Some(node.to_string()),
            controller: Some("ReplicaSet".to_string()),
            ready: true,
            ..PodFact::default()
        }
    }

    /// A budget of `app: web` that lets nothing go.
    fn budget(name: &str, needs: u32, ready: u32, covers: u32) -> BudgetFact {
        BudgetFact {
            namespace: "shop".to_string(),
            name: name.to_string(),
            selector: Some(Selector::from_label_selector(Some(
                &json!({"matchLabels": {"app": "web"}}),
            ))),
            needs,
            ready,
            covers,
            ..BudgetFact::default()
        }
    }

    fn drain(pods: Vec<PodFact>, budgets: Vec<BudgetFact>) -> DrainCheck {
        check(DrainFacts {
            pods: Some(pods),
            budgets: Some(budgets),
            ..DrainFacts::default()
        })
    }

    fn said(check: &DrainCheck) -> Vec<(&FindingWhat, String)> {
        let names = |list: &ObjectList| {
            let names: Vec<&str> = list.objects.iter().map(|key| key.name.as_str()).collect();
            names.join(" ")
        };
        check
            .findings
            .rows
            .iter()
            .map(|row| (&row.what, names(&row.about)))
            .collect()
    }

    #[test]
    fn a_budget_that_needs_every_pod_never_lets_one_go() {
        let found = drain(vec![pod("a", "n1")], vec![budget("web", 1, 1, 1)]);
        assert_eq!(
            said(&found),
            [(
                &FindingWhat::BudgetNever {
                    needs: 1,
                    covers: 1
                },
                "web".to_string()
            )],
        );
        assert!(found.findings.rows[0].sure);
        assert_eq!(found.findings.rows[0].nodes, ["n1"]);
        assert_eq!(found.budgets_open, Some(0));
    }

    #[test]
    fn a_budget_waits_until_one_more_than_it_needs_is_ready() {
        for (ready, more) in [(2, 2), (3, 1)] {
            let pods = vec![pod("a", "n2"), pod("b", "n1"), pod("c", "n1")];
            let found = drain(pods, vec![budget("web", 3, ready, 4)]);
            assert_eq!(
                said(&found)[0].0,
                &FindingWhat::BudgetWaits {
                    needs: 3,
                    ready,
                    more
                },
            );
            assert_eq!(found.findings.rows[0].nodes, ["n1", "n2"]);
        }
    }

    #[test]
    fn a_budget_that_lets_a_pod_go_or_holds_none_blocks_nothing() {
        let mut open = budget("open", 1, 2, 2);
        open.allowed = 1;
        // Nothing has its labels: Kubernetes also gives it `disruptionsAllowed: 0`.
        let mut empty = budget("empty", 0, 0, 0);
        empty.selector = Some(Selector::from_label_selector(Some(
            &json!({"matchLabels": {"app": "gone"}}),
        )));
        let mut none = budget("none", 1, 0, 1);
        none.selector = None;
        let mut elsewhere = budget("elsewhere", 1, 1, 1);
        elsewhere.namespace = "other".to_string();
        let found = drain(vec![pod("a", "n1")], vec![open, empty, none, elsewhere]);
        assert_eq!(found.findings.total(), 0);
        assert_eq!(found.budgets_open, Some(1));
    }

    #[test]
    fn an_empty_selector_holds_every_pod_of_its_namespace() {
        let mut all = budget("all", 1, 1, 1);
        all.selector = Some(Selector::from_label_selector(Some(&json!({}))));
        assert_eq!(drain(vec![pod("a", "n1")], vec![all]).findings.sure, 1);
    }

    #[test]
    fn a_pod_that_is_not_ready_goes_when_its_budget_lets_it() {
        let mut down = pod("down", "n1");
        down.ready = false;
        // Not enough are ready: it stays.
        let short = budget("web", 2, 1, 3);
        assert_eq!(
            drain(vec![down.clone()], vec![short.clone()]).findings.sure,
            1
        );
        // It may always go.
        let mut always = short;
        always.unready_may_go = true;
        assert_eq!(
            drain(vec![down.clone()], vec![always.clone()])
                .findings
                .total(),
            0
        );
        // A ready one of the same budget still waits.
        assert_eq!(
            drain(vec![down.clone(), pod("up", "n2")], vec![always])
                .findings
                .rows[0]
                .nodes,
            ["n2"],
        );
        // Enough others are ready.
        assert_eq!(
            drain(vec![down], vec![budget("web", 2, 2, 3)])
                .findings
                .total(),
            0
        );
    }

    #[test]
    fn a_budget_kubernetes_cannot_work_out() {
        let mut failed = budget("failed", 0, 0, 0);
        failed.failed = true;
        let found = drain(vec![pod("a", "n1")], vec![failed]);
        assert_eq!(said(&found)[0].0, &FindingWhat::BudgetFailed);
        let mut unread = budget("unread", 1, 1, 2);
        unread.unread = true;
        let found = drain(vec![pod("a", "n1")], vec![unread]);
        assert_eq!(said(&found)[0].0, &FindingWhat::BudgetUnread);
        assert_eq!((found.findings.sure, found.findings.to_check), (0, 1));
    }

    #[test]
    fn a_pod_in_two_budgets_is_refused_even_when_both_let_it_go() {
        let open = |name| {
            let mut open = budget(name, 1, 2, 2);
            open.allowed = 1;
            open
        };
        let found = drain(
            vec![pod("a", "n1"), pod("b", "n2")],
            vec![open("z"), open("batch")],
        );
        assert_eq!(
            said(&found),
            [(
                &FindingWhat::SeveralBudgets {
                    budgets: vec!["batch".to_string(), "z".to_string()]
                },
                "a b".to_string()
            )],
        );
    }

    #[test]
    fn what_a_drain_leaves_blocks_nothing() {
        let left = [
            PodFact {
                mirror: true,
                controller: None,
                ..pod("static", "n1")
            },
            PodFact {
                controller: Some("DaemonSet".to_string()),
                empty_dir: true,
                ..pod("agent", "n1")
            },
            PodFact {
                ended: true,
                controller: None,
                ..pod("done", "n1")
            },
            PodFact {
                leaving: true,
                controller: None,
                ..pod("leaving", "n1")
            },
            PodFact {
                node: None,
                controller: None,
                ..pod("waiting", "n1")
            },
        ];
        let found = drain(left.to_vec(), vec![budget("web", 1, 1, 1)]);
        assert_eq!(found.findings.total(), 0);
        assert_eq!(found.empty_dirs.total, 0);
        // It covers no Pod a drain would move: nothing to say of it.
        assert_eq!(found.budgets_open, Some(0));
    }

    #[test]
    fn a_pod_without_a_controller_and_one_tied_to_its_node() {
        let mut lone = pod("lone", "n1");
        lone.controller = None;
        lone.claims = vec!["disk".to_string()];
        let mut tied = pod("tied", "n2");
        tied.claims = vec!["other".to_string(), "disk".to_string()];
        tied.empty_dir = true;
        let mut free = pod("free", "n2");
        free.claims = vec!["network".to_string()];
        let found = check(DrainFacts {
            pods: Some(vec![tied, free, lone]),
            claims_on_a_node: BTreeSet::from([("shop".to_string(), "disk".to_string())]),
            ..DrainFacts::default()
        });
        assert_eq!(
            said(&found),
            [
                (&FindingWhat::NoController, "lone".to_string()),
                (&FindingWhat::NodeVolume, "tied".to_string()),
            ],
        );
        assert!(found.findings.rows[0].sure);
        assert!(!found.findings.rows[1].sure);
        assert_eq!(found.empty_dirs.total, 1);
        assert_eq!(found.budgets_open, None);
    }

    #[test]
    fn without_the_pods_a_budget_is_read_by_its_own_count() {
        let found = check(DrainFacts {
            budgets: Some(vec![budget("web", 1, 1, 1), budget("empty", 0, 0, 0)]),
            ..DrainFacts::default()
        });
        assert_eq!(found.findings.sure, 1);
        assert!(!found.pods_read);
        assert!(found.findings.rows[0].nodes.is_empty());
    }
}
