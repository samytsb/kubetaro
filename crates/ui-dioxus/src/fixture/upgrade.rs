//! What stands between a 1.31 cluster and Kubernetes 1.32, on 25/12/2026 at 14:06 UTC, and a
//! 1.36 cluster where nothing was found.

use kd_api::resources::{KindList, ResourceId, ResourceKind};
use kd_api::upgrade::{
    ApiCheck, ApisCheck, DrainCheck, Finding, FindingWhat, Findings, GapWhy, Kubelets, ManifestApi,
    ManifestsRead, Minor, ObjectList, ReleasesCheck, RemovedApi, Replacement, UpgradeAnswer,
    UpgradeGap, UpgradeRead, UpgradeReport, VersionsCheck, WebhooksCheck,
};
use kd_api::{Kind, ObjectKey, UnixMillis};
use kd_catalog::Catalog;

use crate::source::Fixture;
use crate::state::{Region, Screen, UiState};
use crate::upgrade::{Shown, UpgradeUi};

/// 25/12/2026 14:06 UTC.
pub const UPGRADE_NOW: UnixMillis = super::changes::CHANGES_NOW;

const DAY: i64 = 24 * 60 * 60 * 1_000;

/// The object `name` of the kind `plural.group`, in `namespace` ("" for none).
pub fn object(kind: &str, namespace: &str, name: &str) -> ObjectKey {
    let (plural, group) = kind.split_once('.').unwrap_or((kind, ""));
    let kind = if kind == "pods" {
        Kind::Pod
    } else {
        Kind::Resource(ResourceId::of(group, plural))
    };
    match namespace {
        "" => ObjectKey::cluster(kind, name),
        namespace => ObjectKey::namespaced(kind, namespace, name),
    }
}

/// A list that holds them all.
pub fn list(objects: Vec<ObjectKey>) -> ObjectList {
    ObjectList {
        total: objects.len(),
        objects,
    }
}

/// Something the cluster proves, about `objects`.
pub fn sure(kind: &str, objects: Vec<ObjectKey>, nodes: &[&str], what: FindingWhat) -> Finding {
    Finding {
        sure: true,
        kind: kind.to_string(),
        about: list(objects),
        nodes: nodes.iter().map(ToString::to_string).collect(),
        what,
    }
}

/// `rows`, counted.
pub fn findings(rows: Vec<Finding>) -> Findings {
    let sure = rows.iter().filter(|row| row.sure).count();
    Findings {
        sure,
        to_check: rows.len() - sure,
        rows,
    }
}

/// `kind` in the version `api_version`, that leaves in `removed_in`.
pub fn api(
    kind: &str,
    api_version: &str,
    removed_in: u32,
    replacement: Option<(&str, u32)>,
) -> RemovedApi {
    RemovedApi {
        removed_in: Minor(removed_in),
        kind: kind.to_string(),
        api_version: api_version.to_string(),
        replacement: replacement.map(|(api_version, since)| Replacement {
            api_version: api_version.to_string(),
            since: Minor(since),
        }),
    }
}

fn flow(kind: &str) -> RemovedApi {
    api(
        kind,
        "flowcontrol.apiserver.k8s.io/v1beta3",
        32,
        Some(("flowcontrol.apiserver.k8s.io/v1", 29)),
    )
}

fn budget(namespace: &str, name: &str, nodes: &[&str], what: FindingWhat) -> Finding {
    let key = object("poddisruptionbudgets.policy", namespace, name);
    sure("PodDisruptionBudget", vec![key], nodes, what)
}

fn pod(namespace: &str, name: &str, node: &str, what: FindingWhat) -> Finding {
    sure("Pod", vec![object("pods", namespace, name)], &[node], what)
}

fn kubelets(minor: u32, nodes: usize, accepted: bool) -> Kubelets {
    Kubelets {
        minor: Minor(minor),
        nodes,
        accepted,
    }
}

/// `count` objects named after `name`.
fn many(kind: &str, namespace: &str, name: &str, count: usize) -> ObjectList {
    let named = |index| object(kind, namespace, &format!("{name}-{index}"));
    list((0..count).map(named).collect())
}

/// The way from 1.31 to 1.32: nine things, seven of them sure.
pub fn answer() -> UpgradeAnswer {
    let nodes = ["worker-1", "worker-2"];
    UpgradeAnswer {
        current: Minor(31),
        version: "v1.31.4-eks-7f9249a".to_string(),
        target: Minor(32),
        targets: vec![Minor(32), Minor(33), Minor(34)],
        known_until: Minor(38),
        versions: VersionsCheck {
            oldest: Minor(29),
            kubelets: Some(vec![
                kubelets(28, 2, false),
                kubelets(30, 9, true),
                kubelets(31, 12, true),
            ]),
            findings: findings(vec![sure(
                "Node",
                nodes.map(|node| object("nodes", "", node)).to_vec(),
                &[],
                FindingWhat::KubeletsTooOld {
                    minor: Minor(28),
                    oldest: Minor(29),
                },
            )]),
        },
        apis: ApisCheck {
            known: true,
            apis: vec![
                ApiCheck {
                    api: flow("FlowSchema"),
                    served: true,
                    findings: findings(vec![
                        sure("", Vec::new(), &[], FindingWhat::Called),
                        Finding {
                            sure: false,
                            ..sure(
                                "FlowSchema",
                                vec![object(
                                    "flowschemas.flowcontrol.apiserver.k8s.io",
                                    "",
                                    "argocd-flow",
                                )],
                                &[],
                                FindingWhat::Written {
                                    manager: "argocd-controller".to_string(),
                                    at: Some(UPGRADE_NOW - 13 * DAY),
                                },
                            )
                        },
                    ]),
                },
                ApiCheck {
                    api: flow("PriorityLevelConfiguration"),
                    served: true,
                    findings: Findings::default(),
                },
            ],
            reading_calls: false,
        },
        drain: DrainCheck {
            findings: findings(vec![
                budget(
                    "payments",
                    "api",
                    &["worker-3"],
                    FindingWhat::BudgetNever {
                        needs: 1,
                        covers: 1,
                    },
                ),
                budget(
                    "checkout",
                    "checkout",
                    &["worker-1", "worker-2", "worker-4"],
                    FindingWhat::BudgetWaits {
                        needs: 3,
                        ready: 2,
                        more: 2,
                    },
                ),
                pod(
                    "batch",
                    "importer-0",
                    "worker-5",
                    FindingWhat::SeveralBudgets {
                        budgets: vec!["importer".to_string(), "batch".to_string()],
                    },
                ),
                pod(
                    "default",
                    "debug-toolbox",
                    "worker-2",
                    FindingWhat::NoController,
                ),
                Finding {
                    sure: false,
                    ..pod(
                        "payments",
                        "ledger-db-0",
                        "worker-3",
                        FindingWhat::NodeVolume,
                    )
                },
            ]),
            budgets_open: Some(0),
            pods_read: true,
            single: many("deployments.apps", "tools", "tool", 19),
            empty_dirs: ObjectList {
                total: 412,
                ..many("pods", "web", "storefront", 200)
            },
        },
        webhooks: WebhooksCheck {
            findings: findings(vec![sure(
                "ValidatingWebhookConfiguration",
                vec![object(
                    "validatingwebhookconfigurations.admissionregistration.k8s.io",
                    "",
                    "policy",
                )],
                &[],
                FindingWhat::WebhookDown {
                    names: vec!["validate.policy.example.com".to_string()],
                    resources: vec!["pods".to_string(), "deployments".to_string()],
                    service: "policy-system/policy-webhook".to_string(),
                },
            )]),
            answering: Some(0),
            outside: 0,
        },
        releases: ReleasesCheck {
            total: Some(14),
            ..ReleasesCheck::default()
        },
    }
}

/// `answer`, read at 14:06.
pub fn report(answer: UpgradeAnswer) -> UpgradeReport {
    UpgradeReport {
        reading: false,
        read_at: Some(UPGRADE_NOW),
        gaps: Vec::new(),
        answer: Some(answer),
    }
}

/// [`answer`], once the manifests of the 14 Helm releases were read: two name an API that is
/// already gone.
pub fn manifests_answer() -> UpgradeAnswer {
    let release = |namespace: &str, name: &str, revision| {
        let key = ObjectKey::namespaced(Kind::Resource(kd_api::helm::releases()), namespace, name);
        sure("", vec![key], &[], FindingWhat::InManifest { revision })
    };
    UpgradeAnswer {
        releases: ReleasesCheck {
            total: Some(14),
            reading: false,
            read: Some(ManifestsRead {
                at: UPGRADE_NOW + 60 * 1_000,
                count: 14,
                failed: 0,
                apis: vec![ManifestApi {
                    api: api("PodSecurityPolicy", "policy/v1beta1", 25, None),
                    gone: true,
                    findings: findings(vec![
                        release("kube-system", "metrics-server", 7),
                        release("monitoring", "node-exporter", 3),
                    ]),
                }],
            }),
        },
        ..answer()
    }
}

/// The way from 1.36 to 1.37, where nothing was found: the counter of the calls was refused.
pub fn calm_report() -> UpgradeReport {
    let answer = UpgradeAnswer {
        current: Minor(36),
        version: "v1.36.2".to_string(),
        target: Minor(37),
        targets: vec![Minor(37), Minor(38)],
        known_until: Minor(38),
        versions: VersionsCheck {
            oldest: Minor(34),
            kubelets: Some(vec![kubelets(35, 3, true), kubelets(36, 20, true)]),
            findings: Findings::default(),
        },
        apis: ApisCheck {
            known: true,
            apis: ["ServiceCIDR", "IPAddress"]
                .map(|kind| ApiCheck {
                    api: api(
                        kind,
                        "networking.k8s.io/v1beta1",
                        37,
                        Some(("networking.k8s.io/v1", 33)),
                    ),
                    served: false,
                    findings: Findings::default(),
                })
                .to_vec(),
            reading_calls: false,
        },
        drain: DrainCheck {
            findings: Findings::default(),
            budgets_open: Some(12),
            pods_read: true,
            single: many("deployments.apps", "tools", "tool", 7),
            empty_dirs: many("pods", "web", "storefront", 28),
        },
        webhooks: WebhooksCheck {
            findings: Findings::default(),
            answering: Some(4),
            outside: 0,
        },
        releases: ReleasesCheck {
            total: Some(6),
            ..ReleasesCheck::default()
        },
    };
    UpgradeReport {
        gaps: vec![refused(UpgradeRead::Calls, "get /metrics")],
        ..report(answer)
    }
}

/// What the account `kind-admin` may not read, with the `kubectl auth can-i` of `ask`.
pub fn refused(read: UpgradeRead, ask: &str) -> UpgradeGap {
    UpgradeGap {
        read,
        why: GapWhy::Forbidden,
        command: Some(format!("kubectl auth can-i {ask}")),
        user: Some("kind-admin".to_string()),
    }
}

/// The kinds of the cluster.
pub fn kinds() -> KindList {
    let mut kinds = super::access::kinds();
    let model = kinds.kinds[1].clone();
    for (group, plural, name, namespaced) in [
        (
            "policy",
            "poddisruptionbudgets",
            "PodDisruptionBudget",
            true,
        ),
        (
            "flowcontrol.apiserver.k8s.io",
            "flowschemas",
            "FlowSchema",
            false,
        ),
        (
            "admissionregistration.k8s.io",
            "validatingwebhookconfigurations",
            "ValidatingWebhookConfiguration",
            false,
        ),
    ] {
        let id = ResourceId::of(group, plural);
        kinds.kinds.push(ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced,
            ..model.clone()
        });
    }
    kinds
}

/// The page, with the focus.
pub fn upgrade_ui() -> UiState {
    UiState {
        screen: Screen::Upgrade,
        sidebar_cursor: Screen::Upgrade.entry().into(),
        focus: Region::Table,
        ..UiState::default()
    }
}

/// The host with `report`. `None`: nothing was read yet.
pub fn upgrade_fixture(report: Option<UpgradeReport>) -> Fixture {
    let mut fixture = super::issues_view();
    fixture.now = UPGRADE_NOW;
    fixture.kinds = std::sync::Arc::new(kinds());
    fixture.data.upgrade = report.map(Box::new);
    fixture
}

/// What the keyboard moves through on the page of [`answer`].
pub fn shown(ui: &UpgradeUi) -> Shown {
    let catalog = Catalog::french_utc();
    let page = crate::upgrade::page(&catalog, &kinds(), &report(answer()), ui, UPGRADE_NOW);
    let answer = answer();
    Shown {
        stops: page
            .map(|page| crate::upgrade::stops(&page))
            .unwrap_or_default(),
        target: answer.target,
        targets: answer.targets,
    }
}
