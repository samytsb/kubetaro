//! Answers of the page "Who can talk to whom" ([`crate::talk`]), made up: the ones of the
//! pictures the page was designed from. `api` of `payments` is behind two policies, `storefront`
//! of `shop` almost fits one of their rules, `postgres` of `data` is what `api` talks to.

use kd_api::resources::ResourceId;
use kd_api::talk::{
    CheckHint, CheckWhat, HalfWhy, SideState, Sure, TalkAnswer, TalkAround, TalkBetween, TalkCheck,
    TalkDns, TalkEnd, TalkEnforcer, TalkHalf, TalkNamespaces, TalkNow, TalkOther, TalkPass,
    TalkPeer, TalkPort, TalkProtocol, TalkQuery, TalkReport, TalkRule, TalkSide, TalkSidePort,
    TalkWay, cilium_policies, network_policies,
};
use kd_api::{Kind, ObjectKey, UnixMillis};

use crate::source::Fixture;
use crate::state::{Region, Screen, UiState};
use crate::talk::{TalkTab, TalkUi};

/// The time of the page in the fixtures: 14/11, 14:06:00 UTC.
pub const TALK_NOW: UnixMillis = super::access::ACCESS_NOW;

fn workload(plural: &str, namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("apps", plural)),
        namespace,
        name,
    )
}

/// The Deployment `shop/storefront`.
pub fn storefront() -> ObjectKey {
    workload("deployments", "shop", "storefront")
}

/// The Deployment `payments/api`.
pub fn api() -> ObjectKey {
    workload("deployments", "payments", "api")
}

/// The StatefulSet `data/postgres`.
pub fn postgres() -> ObjectKey {
    workload("statefulsets", "data", "postgres")
}

/// The Service `payments/api`.
pub fn api_service() -> ObjectKey {
    ObjectKey::namespaced(
        Kind::Resource(ResourceId::of("", "services")),
        "payments",
        "api",
    )
}

/// The end `key`.
pub fn end(key: ObjectKey) -> TalkEnd {
    TalkEnd::Object { key }
}

/// A NetworkPolicy.
pub fn policy(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::Resource(network_policies()), namespace, name)
}

/// A port, TCP.
pub fn tcp(number: u16) -> TalkPort {
    TalkPort {
        number,
        protocol: TalkProtocol::Tcp,
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

/// The Pods with `labels` of the namespace `namespace`.
pub fn pods(labels: &[&str], namespace: &str) -> TalkPeer {
    TalkPeer::Pods {
        labels: names(labels),
        namespaces: TalkNamespaces::Named {
            name: namespace.to_string(),
        },
    }
}

/// What a rule looks at.
pub fn check(what: CheckWhat, wanted: &str, found: Option<&str>, passes: Sure) -> TalkCheck {
    TalkCheck {
        what,
        wanted: wanted.to_string(),
        found: found.map(str::to_string),
        passes,
        hint: None,
    }
}

/// A rule of `policy` for `peer`, on `ports`, that does not let the other end through.
pub fn rule(policy: ObjectKey, peer: TalkPeer, ports: &[&str]) -> TalkRule {
    TalkRule {
        policy,
        peer,
        ports: names(ports),
        denies: false,
        filters: false,
        passes: Sure::No,
        near: false,
        checks: Vec::new(),
        now: None,
    }
}

/// A half without a policy.
pub fn open_half(way: TalkWay) -> TalkHalf {
    TalkHalf {
        way,
        passes: TalkPass::All,
        why: HalfWhy::NoPolicy,
        open: Vec::new(),
        policies: Vec::new(),
        rules: Vec::new(),
        more_rules: 0,
        filters: false,
        invalid: Vec::new(),
        others: Vec::new(),
    }
}

/// A half that `rules` decide.
pub fn ruled_half(way: TalkWay, passes: TalkPass, rules: Vec<TalkRule>) -> TalkHalf {
    let mut policies: Vec<ObjectKey> = Vec::new();
    for rule in &rules {
        if !policies.contains(&rule.policy) {
            policies.push(rule.policy.clone());
        }
    }
    TalkHalf {
        passes,
        why: HalfWhy::Rules,
        policies,
        rules,
        ..open_half(way)
    }
}

/// A side of `pods` Pods.
pub fn side(key: ObjectKey, pods: u32, ports: &[(&str, u16)]) -> TalkSide {
    TalkSide {
        judged: Some(format!("{}-0", key.name)),
        end: end(key),
        state: SideState::Known,
        pods,
        differ: Vec::new(),
        host_network: false,
        ports: ports
            .iter()
            .map(|(name, number)| TalkSidePort {
                name: Some((*name).to_string()),
                port: tcp(*number),
                pod: None,
            })
            .collect(),
    }
}

/// A report that holds `answer`.
pub fn report(query: TalkQuery, answer: TalkAnswer) -> TalkReport {
    TalkReport {
        query,
        reading: false,
        read_at: Some(TALK_NOW),
        nothing_read: false,
        choices: vec![
            postgres(),
            workload("daemonsets", "monitoring", "node-exporter"),
            api(),
            ObjectKey::namespaced(Kind::Pod, "payments", "debug"),
            storefront(),
        ],
        answer: Some(answer),
        gaps: Vec::new(),
        kinds_unknown: false,
        enforcer: Some(TalkEnforcer {
            name: "calico-node".to_string(),
            enforces: Sure::Yes,
        }),
        cilium: false,
    }
}

/// The question from `from` to `to`, on every port.
pub fn between(from: ObjectKey, to: ObjectKey) -> TalkQuery {
    TalkQuery::Between {
        from: Some(end(from)),
        to: Some(end(to)),
        port: None,
    }
}

/// The answer between two sides, without anything about the DNS.
pub fn answer(from: TalkSide, to: TalkSide, out: TalkHalf, into: TalkHalf) -> TalkBetween {
    let passes = [TalkPass::Nothing, TalkPass::Unknown, TalkPass::Some]
        .into_iter()
        .find(|pass| [out.passes, into.passes].contains(pass))
        .unwrap_or(TalkPass::All);
    let open = [&out.open, &into.open]
        .into_iter()
        .find(|open| !open.is_empty())
        .cloned()
        .unwrap_or_default();
    TalkBetween {
        from,
        to,
        pod_port: None,
        passes,
        open,
        out,
        into,
        dns: TalkDns::Open,
    }
}

/// `storefront` does not reach `api`: a rule wants `tier=front`, it has `tier=web`.
pub fn blocked() -> TalkReport {
    let near = TalkRule {
        near: true,
        checks: vec![
            check(CheckWhat::Namespace, "shop", Some("shop"), Sure::Yes),
            check(
                CheckWhat::Label,
                "app=storefront",
                Some("app=storefront"),
                Sure::Yes,
            ),
            check(CheckWhat::Label, "tier=front", Some("tier=web"), Sure::No),
            check(
                CheckWhat::Port,
                "8080/TCP",
                Some("http 8080/TCP"),
                Sure::Yes,
            ),
        ],
        ..rule(
            policy("payments", "api-ingress"),
            pods(&["app=storefront", "tier=front"], "shop"),
            &["8080/TCP"],
        )
    };
    let nginx = "app.kubernetes.io/name=ingress-nginx";
    let far = TalkRule {
        checks: vec![
            check(
                CheckWhat::Namespace,
                "ingress-nginx",
                Some("shop"),
                Sure::No,
            ),
            check(CheckWhat::Label, nginx, None, Sure::No),
            check(
                CheckWhat::Port,
                "8080/TCP",
                Some("http 8080/TCP"),
                Sure::Yes,
            ),
        ],
        ..rule(
            policy("payments", "api-ingress"),
            pods(&[nginx], "ingress-nginx"),
            &["8080/TCP"],
        )
    };
    let deny = rule(policy("payments", "default-deny"), TalkPeer::Nobody, &[]);
    let into = ruled_half(TalkWay::In, TalkPass::Nothing, vec![near, far, deny]);
    let between_two = answer(
        side(storefront(), 3, &[("http", 3000)]),
        side(api(), 2, &[("http", 8080), ("metrics", 9090)]),
        open_half(TalkWay::Out),
        into,
    );
    report(
        between(storefront(), api()),
        TalkAnswer::Between(Box::new(between_two)),
    )
}

/// The rules of what `api` may reach.
fn egress(is_judged: bool) -> TalkHalf {
    let to_postgres = TalkRule {
        passes: if is_judged { Sure::Yes } else { Sure::Unknown },
        checks: if is_judged {
            vec![
                check(CheckWhat::Namespace, "data", Some("data"), Sure::Yes),
                check(
                    CheckWhat::Label,
                    "app=postgres",
                    Some("app=postgres"),
                    Sure::Yes,
                ),
                check(CheckWhat::Port, "5432/TCP", Some("pg 5432/TCP"), Sure::Yes),
            ]
        } else {
            Vec::new()
        },
        now: (!is_judged).then(|| TalkNow::Pods {
            names: names(&["postgres"]),
            more: 0,
            pods: 1,
        }),
        ..rule(
            policy("payments", "api-egress"),
            pods(&["app=postgres"], "data"),
            &["5432/TCP"],
        )
    };
    let block = TalkRule {
        checks: if is_judged {
            vec![TalkCheck {
                hint: Some(CheckHint::BlockOfPods),
                ..check(
                    CheckWhat::Address,
                    "10.20.0.0/16",
                    Some("10.0.3.8"),
                    Sure::No,
                )
            }]
        } else {
            Vec::new()
        },
        now: (!is_judged).then_some(TalkNow::Outside),
        ..rule(
            policy("payments", "api-egress"),
            TalkPeer::Block {
                cidr: "10.20.0.0/16".to_string(),
                except: names(&["10.20.9.0/24"]),
            },
            &["443/TCP"],
        )
    };
    TalkHalf {
        open: if is_judged {
            names(&["5432/TCP"])
        } else {
            Vec::new()
        },
        ..ruled_half(TalkWay::Out, TalkPass::Some, vec![to_postgres, block])
    }
}

/// `api` reaches `postgres` on one port, and has no DNS.
pub fn allowed() -> TalkReport {
    let anyone = TalkRule {
        passes: Sure::Yes,
        checks: vec![check(
            CheckWhat::NamespaceLabel,
            "team=payments",
            Some("team=payments"),
            Sure::Yes,
        )],
        ..rule(
            policy("data", "allow-payments"),
            TalkPeer::Pods {
                labels: Vec::new(),
                namespaces: TalkNamespaces::Labels {
                    labels: names(&["team=payments"]),
                },
            },
            &[],
        )
    };
    let mut between_two = answer(
        side(api(), 2, &[("http", 8080), ("metrics", 9090)]),
        side(postgres(), 1, &[("pg", 5432)]),
        egress(true),
        ruled_half(TalkWay::In, TalkPass::All, vec![anyone]),
    );
    between_two.passes = TalkPass::Some;
    between_two.dns = TalkDns::Closed {
        server: Some("CoreDNS".to_string()),
    };
    report(
        between(api(), postgres()),
        TalkAnswer::Between(Box::new(between_two)),
    )
}

/// The same between `api` and `postgres`, with policies of a kind the app does not read.
pub fn unsure() -> TalkReport {
    let mut report = allowed();
    if let Some(TalkAnswer::Between(answer)) = report.answer.as_mut() {
        answer.dns = TalkDns::Open;
        answer.out = open_half(TalkWay::Out);
        answer.passes = TalkPass::All;
        answer.open = Vec::new();
        answer.into.others = vec![
            TalkOther {
                kind: "NetworkPolicy".to_string(),
                group: "crd.projectcalico.org".to_string(),
                namespace: Some("data".to_string()),
                count: 2,
                more: false,
            },
            TalkOther {
                kind: "GlobalNetworkPolicy".to_string(),
                group: "crd.projectcalico.org".to_string(),
                namespace: None,
                count: 1,
                more: false,
            },
        ];
    }
    report
}

/// What the policies of Cilium say between `storefront` and `api`: one lets some requests in,
/// another one refuses them all.
pub fn refused() -> TalkReport {
    let cilium =
        |name: &str| ObjectKey::namespaced(Kind::Resource(cilium_policies()), "payments", name);
    let refuses = TalkRule {
        denies: true,
        passes: Sure::Yes,
        checks: vec![check(
            CheckWhat::Entity,
            "cluster",
            Some("cluster"),
            Sure::Yes,
        )],
        ..rule(
            cilium("quarantine"),
            TalkPeer::Entities {
                names: names(&["cluster"]),
            },
            &[],
        )
    };
    let opens = TalkRule {
        filters: true,
        passes: Sure::Yes,
        checks: vec![
            check(CheckWhat::Namespace, "shop", Some("shop"), Sure::Yes),
            check(
                CheckWhat::Label,
                "app=storefront",
                Some("app=storefront"),
                Sure::Yes,
            ),
        ],
        ..rule(
            cilium("api-http"),
            pods(&["app=storefront"], "shop"),
            &["8080/TCP"],
        )
    };
    let into = TalkHalf {
        filters: true,
        ..ruled_half(TalkWay::In, TalkPass::Nothing, vec![refuses, opens])
    };
    let between_two = answer(
        side(storefront(), 3, &[("http", 3000)]),
        side(api(), 2, &[("http", 8080)]),
        open_half(TalkWay::Out),
        into,
    );
    TalkReport {
        enforcer: Some(TalkEnforcer {
            name: "cilium".to_string(),
            enforces: Sure::Yes,
        }),
        cilium: true,
        ..report(
            between(storefront(), api()),
            TalkAnswer::Between(Box::new(between_two)),
        )
    }
}

/// Who may come in to `api`, and where it may go.
pub fn around() -> TalkReport {
    let now = |first: &[&str], more: u32, pods: u32| {
        Some(TalkNow::Pods {
            names: names(first),
            more,
            pods,
        })
    };
    let rules = vec![
        TalkRule {
            now: now(&[], 0, 0),
            passes: Sure::Unknown,
            ..rule(
                policy("payments", "api-ingress"),
                pods(&["app=storefront", "tier=front"], "shop"),
                &["8080/TCP"],
            )
        },
        TalkRule {
            now: now(&["ingress-nginx-controller"], 0, 2),
            passes: Sure::Unknown,
            ..rule(
                policy("payments", "api-ingress"),
                pods(&["app.kubernetes.io/name=ingress-nginx"], "ingress-nginx"),
                &["8080/TCP"],
            )
        },
        TalkRule {
            now: now(&["prometheus", "alertmanager", "grafana"], 0, 5),
            passes: Sure::Unknown,
            ..rule(
                policy("payments", "allow-monitoring"),
                pods(&[], "monitoring"),
                &["9090/TCP"],
            )
        },
        rule(policy("payments", "default-deny"), TalkPeer::Nobody, &[]),
    ];
    let answer = TalkAround {
        who: side(api(), 2, &[("http", 8080), ("metrics", 9090)]),
        into: ruled_half(TalkWay::In, TalkPass::Some, rules),
        out: egress(false),
        dns: TalkDns::Closed {
            server: Some("CoreDNS".to_string()),
        },
    };
    report(
        TalkQuery::Around {
            who: Some(end(api())),
        },
        TalkAnswer::Around(Box::new(answer)),
    )
}

/// The page on the question of `report`, with the focus.
pub fn ui_of(report: &TalkReport) -> UiState {
    let talk = match report.query.clone() {
        TalkQuery::Between { from, to, port } => TalkUi {
            from,
            to,
            port,
            ..TalkUi::default()
        },
        TalkQuery::Around { who } => TalkUi {
            tab: TalkTab::Around,
            who,
            ..TalkUi::default()
        },
    };
    UiState {
        screen: Screen::Talk,
        sidebar_cursor: Screen::Talk.into(),
        focus: Region::Table,
        talk,
        ..UiState::default()
    }
}

/// The page from `storefront` to `api`.
pub fn talk_ui() -> UiState {
    ui_of(&blocked())
}

/// The host with `report`.
pub fn talk_fixture(report: TalkReport) -> Fixture {
    let mut fixture = super::issues_view();
    fixture.now = TALK_NOW;
    fixture.kinds = std::sync::Arc::new(super::access::kinds());
    fixture.data.talk = Some(Box::new(report));
    fixture
}
