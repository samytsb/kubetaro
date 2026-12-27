//! The rules of Kyverno and of Gatekeeper in the small shop of [`super::scans`], read on
//! 25/12/2026 at 14:06 UTC: what is broken, what is off, what nobody knows, what is respected,
//! the exceptions, and a check of Trivy. Every name and every number is invented; the messages
//! are written as the engines write them.

use std::collections::BTreeMap;
use std::sync::Arc;

use kd_api::compliance::{
    ComplianceReport, ComplianceTools, Debt, Debtor, ExceptionCovers, ExceptionPlace,
    ExceptionWorks, KYVERNO_GROUP, KYVERNO_OLD_GROUP, ModeFixed, NewException, PolicyDoes,
    PolicyEngine, PolicyException, PolicyFacts, PolicyFamily, PolicyFinding, PolicyHealth,
    PolicyManager, PolicyMode, PolicyOrder, PolicyPart, PolicyRule, PolicyStance, PolicyTargets,
    PolicyTool, PolicyUnknown,
};
use kd_api::detail::{DetailSummary, DetailTab};
use kd_api::protected::{ConfirmationRequest, ProtectedAction};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::scans::{FlawSeverity, RuleObject, RuleOutcome, RuleScan, RuleSource, ScanProgress};
use kd_api::{Kind, ObjectKey, UnixMillis};

use super::resource_detail;
use super::scans::SCANS_NOW;
use crate::protected::fixture::write_confirmation;
use crate::source::Fixture;
use crate::state::{DetailUi, Region, Screen, UiState};

/// When the rules were read.
pub const COMPLIANCE_NOW: UnixMillis = SCANS_NOW;

/// Both tools, their reports, and the checks of Trivy.
pub const EVERY_TOOL: ComplianceTools = ComplianceTools {
    kyverno: true,
    gatekeeper: true,
    reports: true,
    checks: true,
};

/// The rule of the pictures.
pub const REQUESTS: &str = "require-requests-limits";

/// A family of rules, as the cluster serves it: its group, its plural and its kind.
fn served(family: PolicyFamily) -> (&'static str, &'static str, &'static str) {
    match family {
        PolicyFamily::KyvernoOld => (KYVERNO_OLD_GROUP, "clusterpolicies", "ClusterPolicy"),
        PolicyFamily::Kyverno => (KYVERNO_GROUP, "validatingpolicies", "ValidatingPolicy"),
        PolicyFamily::Gatekeeper => (
            "constraints.gatekeeper.sh",
            "k8srequiredlabels",
            "K8sRequiredLabels",
        ),
    }
}

/// The key of the rule `name` of `family`.
pub fn rule_key(family: PolicyFamily, name: &str) -> ObjectKey {
    let (group, plural, _) = served(family);
    ObjectKey::cluster(Kind::Resource(ResourceId::of(group, plural)), name)
}

/// An object that breaks a rule, and what the engine says of it.
fn object(kind: &str, namespace: &str, name: &str, message: &str) -> RuleObject {
    RuleObject {
        kind: kind.to_string(),
        namespace: Some(namespace.to_string()),
        name: name.to_string(),
        key: Some(super::scans::key(kind, namespace, name)),
        outcome: RuleOutcome::Fail,
        message: message.to_string(),
    }
}

/// A rule that checks, that nothing breaks yet.
fn rule(family: PolicyFamily, name: &str, title: &str, mode: PolicyMode) -> PolicyRule {
    PolicyRule {
        key: rule_key(family, name),
        uid: format!("uid-{name}"),
        kind: served(family).2.to_string(),
        family,
        title: title.to_string(),
        says: String::new(),
        severity: FlawSeverity::Medium,
        does: PolicyDoes::Checks,
        stance: PolicyStance::One(mode),
        parts: Vec::new(),
        overrides: Vec::new(),
        offers: match family {
            PolicyFamily::KyvernoOld => vec![PolicyMode::Block, PolicyMode::Observe],
            _ => PolicyMode::ALL.to_vec(),
        },
        fixed: None,
        health: PolicyHealth::Ready,
        targets: PolicyTargets {
            kinds: vec!["Pod".to_string()],
            ..PolicyTargets::default()
        },
        manager: None,
        in_engine: false,
        exceptions: Vec::new(),
        finding: PolicyFinding::Respected { at: None },
        objects: Vec::new(),
        unchecked: Vec::new(),
        skipped: Vec::new(),
    }
}

/// `rule`, broken by `objects`.
fn broken(rule: PolicyRule, objects: Vec<RuleObject>) -> PolicyRule {
    let total = u32::try_from(objects.len()).expect("a few");
    PolicyRule {
        finding: PolicyFinding::Objects { total, whole: true },
        objects,
        ..rule
    }
}

const LIMITS: &str = "CPU and memory limits are required. rule validate-resources failed at path \
                      /spec/containers/0/resources/limits/";
const PROBES: &str = "A readinessProbe is required for each container.";
const LABEL: &str = "The label app.kubernetes.io/name is missing.";
const OWNER: &str = "you must provide labels: {\"owner\"}";
const TAG: &str = "Using a mutable image tag e.g. 'latest' is not allowed.";

/// The rule of the pictures: observed, eight objects, two exceptions of which one does nothing.
fn requests() -> PolicyRule {
    let base = rule(
        PolicyFamily::KyvernoOld,
        REQUESTS,
        "Chaque conteneur demande du CPU et de la mémoire",
        PolicyMode::Observe,
    );
    let exceptions = Kind::Resource(ResourceId::of(KYVERNO_OLD_GROUP, "policyexceptions"));
    let base = PolicyRule {
        says: "Chaque conteneur demande du CPU et de la mémoire, et a une limite de mémoire."
            .to_string(),
        severity: FlawSeverity::High,
        targets: PolicyTargets {
            kinds: vec!["Pod".to_string()],
            excluded: vec!["kube-system".to_string(), "kyverno".to_string()],
            ..PolicyTargets::default()
        },
        manager: Some(PolicyManager::ArgoCd {
            application: Some("policies".to_string()),
        }),
        exceptions: vec![
            PolicyException {
                key: Some(ObjectKey::namespaced(
                    exceptions,
                    "security",
                    "legacy-batch",
                )),
                covers: ExceptionCovers::Workload {
                    namespace: "orders".to_string(),
                    kind: "Deployment".to_string(),
                    name: "legacy-batch".to_string(),
                },
                reason: "Remplacé en mars, voir OPS-412".to_string(),
                ends_at: None,
                works: ExceptionWorks::Yes,
                also_for: Vec::new(),
            },
            PolicyException {
                key: Some(ObjectKey::namespaced(exceptions, "sandbox", "sandbox")),
                covers: ExceptionCovers::Namespaces {
                    namespaces: vec!["sandbox".to_string()],
                },
                reason: "Essais des équipes".to_string(),
                ends_at: None,
                works: ExceptionWorks::Elsewhere,
                also_for: Vec::new(),
            },
        ],
        ..base
    };
    let at = |kind, namespace, name| object(kind, namespace, name, LIMITS);
    broken(
        base,
        vec![
            at("StatefulSet", "checkout", "cache-redis"),
            at("Deployment", "checkout", "checkout-api"),
            at("Deployment", "checkout", "mailer"),
            at("Deployment", "monitoring", "grafana"),
            at("CronJob", "orders", "nightly-export"),
            at("StatefulSet", "orders", "orders-db"),
            at("Deployment", "staging", "debug-tools"),
            at("Deployment", "web", "front"),
        ],
    )
}

/// Every rule, as the host sends them: what has to be done first.
pub fn rules() -> Vec<PolicyRule> {
    use PolicyFamily::{Gatekeeper, Kyverno, KyvernoOld};
    use PolicyMode::{Block, Observe, Warn};
    let registries = "container <grafana> has an invalid image repo \
                      <docker.io/grafana/grafana:11.4.0>, allowed repos are [\"ghcr.io/\"]";
    let nobody_knows = |rule: PolicyRule, why: PolicyUnknown| PolicyRule {
        finding: PolicyFinding::Unknown(why),
        ..rule
    };
    let allowed = PolicyRule {
        finding: PolicyFinding::Violations {
            total: 2,
            listed: 2,
            objects: 2,
            cut: false,
            at: Some(COMPLIANCE_NOW - 40_000),
        },
        objects: vec![
            object("StatefulSet", "checkout", "cache-redis", registries),
            object("Deployment", "monitoring", "grafana", registries),
        ],
        exceptions: vec![PolicyException {
            key: None,
            covers: ExceptionCovers::Namespaces {
                namespaces: vec!["kube-system".to_string()],
            },
            reason: String::new(),
            ends_at: None,
            works: ExceptionWorks::Yes,
            also_for: Vec::new(),
        }],
        ..rule(
            Gatekeeper,
            "allowed-registries",
            "Les images viennent des registres connus",
            Block,
        )
    };
    let part = |name: &str, mode: PolicyMode| PolicyPart {
        name: name.to_string(),
        says: String::new(),
        does: PolicyDoes::Checks,
        mode: Some(mode),
    };
    let label = PolicyRule {
        stance: PolicyStance::Mixed(Block),
        parts: vec![part("on-create", Block), part("on-update", Observe)],
        ..rule(
            KyvernoOld,
            "require-app-label",
            "Un workload dit à quelle application il appartient",
            Block,
        )
    };
    let owner = PolicyRule {
        finding: PolicyFinding::Violations {
            total: 134,
            listed: 20,
            objects: 6,
            cut: true,
            at: Some(COMPLIANCE_NOW - 40_000),
        },
        objects: vec![
            object("Deployment", "checkout", "checkout-api", OWNER),
            object("Deployment", "checkout", "checkout-worker", OWNER),
            object("Deployment", "monitoring", "grafana", OWNER),
            object("CronJob", "orders", "nightly-export", OWNER),
            object("Deployment", "orders", "orders-api", OWNER),
            object("Deployment", "web", "catalog", OWNER),
        ],
        ..rule(
            Gatekeeper,
            "required-owner",
            "Chaque objet a le label owner",
            Observe,
        )
    };
    let signed = PolicyRule {
        does: PolicyDoes::ChecksImages,
        health: PolicyHealth::NotReady("undeclared reference to 'images'".to_string()),
        ..rule(
            Kyverno,
            "check-image-signature",
            "Les images sont signées",
            Block,
        )
    };
    let changes = PolicyRule {
        does: PolicyDoes::Changes,
        stance: PolicyStance::None,
        offers: Vec::new(),
        fixed: Some(ModeFixed::NoMode),
        ..rule(
            KyvernoOld,
            "add-default-labels",
            "Ajoute les labels de l'équipe",
            Observe,
        )
    };
    let probes = |kind, namespace, name| object(kind, namespace, name, PROBES);
    let named = |kind, namespace, name| object(kind, namespace, name, LABEL);
    let tagged = |namespace, name| object("Deployment", namespace, name, TAG);
    vec![
        allowed,
        broken(
            label,
            vec![
                named("Deployment", "checkout", "mailer"),
                named("CronJob", "orders", "nightly-export"),
                named("Deployment", "staging", "debug-tools"),
            ],
        ),
        broken(
            rule(
                Kyverno,
                "require-pod-probes",
                "Chaque conteneur a une readinessProbe",
                Warn,
            ),
            vec![
                probes("Deployment", "checkout", "mailer"),
                probes("CronJob", "orders", "nightly-export"),
                probes("Deployment", "web", "front"),
            ],
        ),
        requests(),
        owner,
        broken(
            rule(
                KyvernoOld,
                "disallow-latest-tag",
                "Une image a un tag fixe",
                Observe,
            ),
            vec![
                tagged("checkout", "mailer"),
                tagged("staging", "debug-tools"),
            ],
        ),
        nobody_knows(signed, PolicyUnknown::NotReady),
        nobody_knows(
            rule(
                Kyverno,
                "restrict-node-port",
                "Aucun Service NodePort",
                Warn,
            ),
            PolicyUnknown::NoBackground,
        ),
        nobody_knows(
            rule(
                Gatekeeper,
                "block-external-ips",
                "Aucune adresse IP externe",
                Observe,
            ),
            PolicyUnknown::NeverAudited,
        ),
        rule(
            KyvernoOld,
            "disallow-privileged",
            "Aucun conteneur privilégié",
            Block,
        ),
        rule(
            KyvernoOld,
            "disallow-host-path",
            "Aucun volume hostPath",
            Block,
        ),
        nobody_knows(changes, PolicyUnknown::ChecksNothing),
    ]
}

/// Who breaks `rules`, the most rules first, as the host sends them.
fn debtors(rules: &[PolicyRule]) -> Vec<Debtor> {
    let mut held: BTreeMap<(Option<String>, String, String), Debtor> = BTreeMap::new();
    for rule in rules {
        for object in &rule.objects {
            let at = (
                object.namespace.clone(),
                object.name.clone(),
                object.kind.clone(),
            );
            let debtor = held.entry(at).or_insert_with(|| Debtor {
                kind: object.kind.clone(),
                namespace: object.namespace.clone(),
                name: object.name.clone(),
                key: object.key.clone(),
                debts: Vec::new(),
            });
            debtor.debts.push(Debt {
                rule: rule.key.clone(),
                outcome: object.outcome,
                message: object.message.clone(),
            });
        }
    }
    held.into_values().collect()
}

/// An engine that guards and looks, in its own namespace.
fn engine(tool: PolicyTool, version: &str, namespace: &str) -> PolicyEngine {
    let place = ExceptionPlace::In("security".to_string());
    PolicyEngine {
        version: Some(version.to_string()),
        namespace: Some(namespace.to_string()),
        guards: Some(true),
        looks: Some(true),
        exceptions: place.clone(),
        exceptions_old: place,
        ..PolicyEngine::unknown(tool)
    }
}

/// A check of Trivy: it has no mode.
fn check() -> RuleScan {
    let says = "Container 'front' should set 'securityContext.readOnlyRootFilesystem' to true";
    RuleScan {
        source: RuleSource::Trivy,
        policy: "KSV-0014".to_string(),
        title: "Root file system is not read-only".to_string(),
        severity: FlawSeverity::High,
        outcome: RuleOutcome::Fail,
        total: 1,
        objects: vec![object("Deployment", "web", "front", says)],
    }
}

/// The page, everything read.
pub fn report() -> ComplianceReport {
    let rules = rules();
    let debtors = debtors(&rules);
    let count = |length: usize| u32::try_from(length).expect("a few");
    ComplianceReport {
        tools: EVERY_TOOL,
        read_at: Some(COMPLIANCE_NOW),
        engines: vec![
            engine(PolicyTool::Kyverno, "1.19.2", "kyverno"),
            engine(PolicyTool::Gatekeeper, "3.24.0", "gatekeeper-system"),
        ],
        rules_total: count(rules.len()),
        debtors_total: count(debtors.len()),
        // Gatekeeper lists 20 violations of `required-owner`.
        debtors_cut: true,
        others: vec![check()],
        reports_read: ScanProgress {
            read: 180,
            total: 180,
        },
        rules,
        debtors,
        ..ComplianceReport::default()
    }
}

/// The page before its first answer.
pub fn reading_report() -> ComplianceReport {
    ComplianceReport {
        tools: EVERY_TOOL,
        reading: true,
        ..ComplianceReport::default()
    }
}

/// The kinds of the shop, and those of `tools`.
pub fn compliance_kinds(tools: ComplianceTools) -> KindList {
    let mut kinds = super::upgrade::kinds();
    let model = kinds.kinds.first().expect("a kind").clone();
    let mut add = |group: &str, version: &str, plural: &str, name: &str, namespaced: bool| {
        let id = ResourceId::of(group, plural);
        kinds.kinds.push(ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: version.to_string(),
            plural: plural.to_string(),
            namespaced,
            category: KindCategory::Custom,
            ..model.clone()
        });
    };
    if tools.kyverno {
        add(
            KYVERNO_OLD_GROUP,
            "v1",
            "clusterpolicies",
            "ClusterPolicy",
            false,
        );
        add(
            KYVERNO_OLD_GROUP,
            "v2",
            "policyexceptions",
            "PolicyException",
            true,
        );
        add(
            KYVERNO_GROUP,
            "v1",
            "validatingpolicies",
            "ValidatingPolicy",
            false,
        );
        add(
            KYVERNO_GROUP,
            "v1",
            "policyexceptions",
            "PolicyException",
            true,
        );
    }
    if tools.gatekeeper {
        let templates = "templates.gatekeeper.sh";
        add(
            templates,
            "v1",
            "constrainttemplates",
            "ConstraintTemplate",
            false,
        );
        let (group, plural, name) = served(PolicyFamily::Gatekeeper);
        add(group, "v1beta1", plural, name, false);
    }
    if tools.reports {
        add(
            "wgpolicyk8s.io",
            "v1alpha2",
            "policyreports",
            "PolicyReport",
            true,
        );
    }
    if tools.checks {
        let trivy = "aquasecurity.github.io";
        add(
            trivy,
            "v1alpha1",
            "configauditreports",
            "ConfigAuditReport",
            true,
        );
    }
    kinds
}

/// The page with `report`, in a cluster that serves its tools.
pub fn compliance_fixture(report: ComplianceReport) -> Fixture {
    let mut fixture = super::screen_two();
    fixture.now = COMPLIANCE_NOW;
    fixture.kinds = Arc::new(compliance_kinds(report.tools));
    fixture.data.compliance = Some(Box::new(report));
    fixture
}

/// The page, with the focus and the rows of [`report`] for its keys.
pub fn compliance_ui() -> UiState {
    let mut ui = UiState {
        screen: Screen::Compliance,
        sidebar_cursor: Screen::Compliance.into(),
        focus: Region::Table,
        ..UiState::default()
    };
    ui.compliance.stops = stops(&report(), &ui);
    ui
}

/// The rows of `report` as `ui` shows them, for the keyboard.
pub fn stops(report: &ComplianceReport, ui: &UiState) -> Vec<crate::compliance::Stop> {
    let catalog = kd_catalog::Catalog::french_utc();
    crate::compliance::page(&catalog, report, &ui.compliance, COMPLIANCE_NOW)
        .and_then(crate::compliance::Shown::page)
        .map(|page| crate::compliance::stops(&page))
        .unwrap_or_default()
}

/// The detail of the rule `name` of `family`, over the page.
pub fn rule_ui(family: PolicyFamily, name: &str) -> UiState {
    UiState {
        detail: Some(DetailUi::new(
            rule_key(family, name),
            DetailTab::Overview,
            Region::Table,
        )),
        focus: Region::Detail,
        ..compliance_ui()
    }
}

/// [`compliance_fixture`] with the detail of the rule `name` read.
pub fn rule_fixture(report: ComplianceReport, family: PolicyFamily, name: &str) -> Fixture {
    let mut fixture = compliance_fixture(report);
    let (group, _, kind) = served(family);
    let mut detail = resource_detail(rule_key(family, name), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = kind.to_string();
        summary.api_version = format!("{group}/v1");
    }
    fixture.data.detail = Some(Box::new(detail));
    fixture
}

/// What the host reads of `rule` before the popup of an order.
pub fn facts(rule: &PolicyRule) -> PolicyFacts {
    PolicyFacts {
        family: rule.family,
        generation: Some(3),
        stance: rule.stance.clone(),
        parts: rule.parts.clone(),
        overrides: rule.overrides.clone(),
        manager: rule.manager.clone(),
        tolerates: true,
        in_engine: rule.in_engine,
        creates: None,
        place: ExceptionPlace::In("security".to_string()),
    }
}

/// The object that an exception of Kyverno makes.
pub fn new_exception() -> NewException {
    NewException {
        group: KYVERNO_OLD_GROUP.to_string(),
        version: "v2".to_string(),
        namespace: "security".to_string(),
        name: "require-requests-limits-checkout-api".to_string(),
    }
}

/// The number of the popup of [`order_popup`].
pub const ORDER_REQUEST: u64 = 31;

/// The popup of `order` on `rule`, with what the host read (`facts`).
pub fn order_popup(
    rule: &PolicyRule,
    order: PolicyOrder,
    facts: Option<PolicyFacts>,
) -> ConfirmationRequest {
    let object = rule.key.clone();
    let action = ProtectedAction::OrderPolicy { object, order };
    let mut request = write_confirmation(ORDER_REQUEST, action, &rule.kind, Vec::new());
    if let Some(write) = &mut request.write {
        write.policy = facts.map(Box::new);
    }
    request
}
