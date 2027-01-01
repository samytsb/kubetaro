//! The rules of Kyverno and of Gatekeeper, who breaks them, and what the app can change in them
//! (X11 to X20 of `docs/behaviour.md`).
//!
//! # What is never said
//!
//! - A rule without a result is not respected: it is [`PolicyFinding::Unknown`], with why. Only a
//!   rule an engine checked and found respected is [`PolicyFinding::Respected`].
//! - Gatekeeper counts violations, Kyverno counts objects: the two are never added, and there is
//!   no score.
//! - A rule its engine does not apply any more ([`PolicyHealth::NotApplied`]) blocks nothing,
//!   whatever its mode.

use serde::{Deserialize, Serialize};

use crate::key::ObjectKey;
use crate::resources::KindList;
use crate::scans::{
    FlawSeverity, POLICY_KINDS, RuleObject, RuleOutcome, RuleScan, ScanProgress, ScansLost,
    TRIVY_CHECKS, TRIVY_GROUP,
};
use crate::time::UnixMillis;
use crate::upgrade::GapWhy;

/// The most rules of the page; the numbers count them all.
pub const COMPLIANCE_MAX_RULES: usize = 1_000;

/// The most workloads of the view by namespace; the numbers count them all.
pub const COMPLIANCE_MAX_DEBTORS: usize = 1_000;

/// The longest reason of an exception, in characters.
pub const MAX_REASON_CHARS: usize = 300;

/// The first family of Kyverno. Kyverno 1.20 does not apply it any more.
pub const KYVERNO_OLD_GROUP: &str = "kyverno.io";

/// The family of Kyverno written in CEL.
pub const KYVERNO_GROUP: &str = "policies.kyverno.io";

/// The models of Gatekeeper: each one makes a kind of rules.
pub const GATEKEEPER_TEMPLATES_GROUP: &str = "templates.gatekeeper.sh";

/// The kinds of rules the models of Gatekeeper make.
pub const GATEKEEPER_GROUP: &str = "constraints.gatekeeper.sh";

/// The name of the exceptions of Kyverno in the addresses, in both families.
pub const KYVERNO_EXCEPTIONS: &str = "policyexceptions";

/// The name of the models of Gatekeeper in the addresses.
pub const GATEKEEPER_TEMPLATES: &str = "constrainttemplates";

/// Who applies a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyTool {
    /// Kyverno.
    Kyverno,
    /// Gatekeeper.
    Gatekeeper,
}

/// How a rule is written: it says how to read it, and how to change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyFamily {
    /// `kyverno.io`: `ClusterPolicy` and `Policy`.
    KyvernoOld,
    /// `policies.kyverno.io`: `ValidatingPolicy` and the others.
    Kyverno,
    /// `constraints.gatekeeper.sh`.
    Gatekeeper,
}

impl PolicyFamily {
    /// The family of the rules of an API group.
    pub fn of_group(group: &str) -> Option<PolicyFamily> {
        match group {
            KYVERNO_OLD_GROUP => Some(PolicyFamily::KyvernoOld),
            KYVERNO_GROUP => Some(PolicyFamily::Kyverno),
            GATEKEEPER_GROUP => Some(PolicyFamily::Gatekeeper),
            _ => None,
        }
    }

    /// Who applies them.
    pub fn tool(self) -> PolicyTool {
        match self {
            PolicyFamily::KyvernoOld | PolicyFamily::Kyverno => PolicyTool::Kyverno,
            PolicyFamily::Gatekeeper => PolicyTool::Gatekeeper,
        }
    }
}

/// Whether the objects of a kind are rules this module speaks of.
pub fn is_policy(group: &str, plural: &str) -> bool {
    match PolicyFamily::of_group(group) {
        Some(PolicyFamily::Gatekeeper) => true,
        Some(PolicyFamily::KyvernoOld) => matches!(plural, "clusterpolicies" | "policies"),
        Some(PolicyFamily::Kyverno) => {
            let plain = plural.strip_prefix("namespaced").unwrap_or(plural);
            matches!(
                plain,
                "validatingpolicies"
                    | "imagevalidatingpolicies"
                    | "mutatingpolicies"
                    | "generatingpolicies"
                    | "deletingpolicies"
            )
        }
        None => false,
    }
}

/// The tools the cluster has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ComplianceTools {
    /// Kyverno, whatever the family of its rules.
    pub kyverno: bool,
    /// Gatekeeper.
    pub gatekeeper: bool,
    /// An engine can write reports.
    pub reports: bool,
    /// The checks of the configuration of Trivy.
    pub checks: bool,
}

impl ComplianceTools {
    /// Those whose kinds are in what the cluster serves.
    pub fn of(kinds: &KindList) -> ComplianceTools {
        let any = |test: &dyn Fn(&str, &str) -> bool| {
            kinds
                .kinds
                .iter()
                .any(|kind| test(&kind.group, &kind.plural))
        };
        ComplianceTools {
            kyverno: any(&|group, plural| {
                matches!(group, KYVERNO_OLD_GROUP | KYVERNO_GROUP) && is_policy(group, plural)
            }),
            gatekeeper: any(&|group, plural| {
                group == GATEKEEPER_TEMPLATES_GROUP && plural == GATEKEEPER_TEMPLATES
            }),
            reports: any(&|group, plural| {
                POLICY_KINDS
                    .iter()
                    .any(|(own, namespaced, _)| group == *own && plural == *namespaced)
            }),
            checks: any(&|group, plural| group == TRIVY_GROUP && plural == TRIVY_CHECKS),
        }
    }

    /// Whether there is one: otherwise nothing is read, and the sidebar has no entry.
    pub fn any(self) -> bool {
        self.manages() || self.reports || self.checks
    }

    /// Whether one of them has rules the app can change.
    pub fn manages(self) -> bool {
        self.kyverno || self.gatekeeper
    }
}

// ---------------------------------------------------------------- a rule

/// What a rule does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyDoes {
    /// It checks objects: it is the only one, with the next, that has a mode.
    Checks,
    /// It checks the signatures of the images.
    ChecksImages,
    /// It changes the objects as they come.
    Changes,
    /// It creates other objects.
    Creates,
    /// It deletes objects.
    Deletes,
}

/// What a rule does with an object that breaks it. The strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyMode {
    /// The object is refused.
    Block,
    /// The object goes through, and whoever sent it reads a warning.
    Warn,
    /// The object goes through, and the engine writes it down.
    Observe,
}

impl PolicyMode {
    /// Every one, the strongest first.
    pub const ALL: [PolicyMode; 3] = [PolicyMode::Block, PolicyMode::Warn, PolicyMode::Observe];
}

/// The mode of a whole rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyStance {
    /// The same for all its parts.
    One(PolicyMode),
    /// Not the same for each of its parts, which say theirs. The strongest of them.
    Mixed(PolicyMode),
    /// It has none: it changes, creates or deletes.
    None,
    /// A value the app does not know, as it is written.
    Other(String),
}

impl PolicyStance {
    /// The strongest thing it does. `None`: nothing, or not known.
    pub fn strongest(&self) -> Option<PolicyMode> {
        match self {
            PolicyStance::One(mode) | PolicyStance::Mixed(mode) => Some(*mode),
            PolicyStance::None | PolicyStance::Other(_) => None,
        }
    }
}

/// A part of a rule with a mode of its own: a rule of a `ClusterPolicy`, or the place where
/// Gatekeeper applies a `scoped` constraint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyPart {
    /// Its name, as it is written.
    pub name: String,
    /// What it says to whoever breaks it; empty when it says nothing.
    pub says: String,
    /// What it does.
    pub does: PolicyDoes,
    /// Its mode.
    pub mode: Option<PolicyMode>,
}

/// Namespaces where a rule has another mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyOverride {
    /// The mode there.
    pub mode: PolicyMode,
    /// The namespaces, as they are written: `*` can stand for a part of a name.
    pub namespaces: Vec<String>,
    /// Namespaces are picked by their labels too.
    pub by_labels: bool,
}

/// Why the mode of a rule cannot be changed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModeFixed {
    /// It has no mode.
    NoMode,
    /// Its engine does not apply it any more, and refuses every change of it.
    NotApplied,
    /// It has a mode by place (`scoped`): only its YAML says which one to change.
    ByPlace,
    /// It never sees an object when it comes: it could block nothing.
    OnlyLater,
    /// The app does not know its mode.
    Unknown,
}

/// Whether the engine applies a rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyHealth {
    /// It says it does.
    Ready,
    /// It says it does not. What it says, cleaned and cut.
    NotReady(String),
    /// Kyverno 1.20 stopped applying the rules of `kyverno.io`.
    NotApplied,
    /// It has said nothing yet.
    Silent,
}

/// What a rule applies to, as far as a few words can say it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PolicyTargets {
    /// The kinds, as they are written (`Pod`, `deployments`); empty: they are not said.
    pub kinds: Vec<String>,
    /// The only namespaces, as they are written; empty: all of them.
    pub namespaces: Vec<String>,
    /// Namespaces picked by their labels: only those, with the ones of `namespaces`.
    pub by_labels: bool,
    /// The namespaces left out.
    pub excluded: Vec<String>,
    /// Other conditions narrow it (labels, names, accounts): the YAML says them.
    pub narrowed: bool,
}

/// The tool that would undo a change made here.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum PolicyManager {
    /// Argo CD tracks it.
    ArgoCd {
        /// The Application, when it is known.
        application: Option<String>,
    },
    /// Flux applies it.
    Flux {
        /// Its Kustomization or its HelmRelease.
        name: String,
    },
    /// A release of Helm holds it: the next upgrade can put it back.
    Helm {
        /// The release.
        release: String,
    },
}

/// Why nothing is known of who breaks a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyUnknown {
    /// It is being read.
    Reading,
    /// It checks nothing: it changes, creates or deletes.
    ChecksNothing,
    /// Its engine does not apply it any more.
    NotApplied,
    /// It is not ready.
    NotReady,
    /// It never looks at what exists: only at what comes.
    NoBackground,
    /// The audit of Gatekeeper never ran on it.
    NeverAudited,
    /// Its engine could not check some objects ([`PolicyRule::unchecked`]), and no other one is
    /// known to break it.
    NotChecked,
    /// No report that was read speaks of it.
    NoReport,
    /// Those that do only speak of objects its engine left out ([`PolicyRule::skipped`]).
    Skipped,
    /// Reports with broken rules were not read yet: they may speak of it.
    NotAllRead,
    /// The constraint lists fewer violations than it counts, and none of the listed ones is in
    /// the namespaces picked.
    ListCut,
    /// The cluster keeps no reports: the kinds are not served.
    NoReports,
    /// The reports could not be read.
    Unread(GapWhy),
}

/// Who breaks a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyFinding {
    /// This many objects, by the reports.
    Objects {
        /// How many.
        total: u32,
        /// Every report with a broken rule was read: otherwise there may be more.
        whole: bool,
    },
    /// This many violations, by the audit of Gatekeeper: an object can have several.
    Violations {
        /// How many, all counted; in the namespaces picked, those that are listed.
        total: u32,
        /// How many of them the constraint lists.
        listed: u32,
        /// How many objects the listed ones are about: more than the rule holds, maybe.
        objects: u32,
        /// The constraint lists fewer than it counts.
        cut: bool,
        /// When the audit ran.
        at: Option<UnixMillis>,
    },
    /// An engine checked it, and nothing breaks it.
    Respected {
        /// When the audit ran, for Gatekeeper.
        at: Option<UnixMillis>,
    },
    /// Nobody knows.
    Unknown(PolicyUnknown),
}

impl PolicyFinding {
    /// Whether something breaks it.
    pub fn is_broken(self) -> bool {
        matches!(
            self,
            PolicyFinding::Objects { .. } | PolicyFinding::Violations { .. }
        )
    }

    /// How many: objects or violations.
    pub fn count(self) -> u32 {
        match self {
            PolicyFinding::Objects { total, .. } | PolicyFinding::Violations { total, .. } => total,
            PolicyFinding::Respected { .. } | PolicyFinding::Unknown(_) => 0,
        }
    }
}

/// A rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRule {
    /// Its key.
    pub key: ObjectKey,
    /// Its uid: a change is for this object and no other.
    pub uid: String,
    /// Its Kubernetes kind (`ClusterPolicy`, `K8sRequiredLabels`).
    pub kind: String,
    /// How it is written.
    pub family: PolicyFamily,
    /// Its title, by whoever wrote it; empty when it has none.
    pub title: String,
    /// What it checks, by whoever wrote it; empty when nothing says it.
    pub says: String,
    /// How bad it is to break it, by whoever wrote it.
    pub severity: FlawSeverity,
    /// What it does.
    pub does: PolicyDoes,
    /// Its mode.
    pub stance: PolicyStance,
    /// Its parts, when it has several, or when each has its own mode.
    pub parts: Vec<PolicyPart>,
    /// The namespaces where its mode is another one.
    pub overrides: Vec<PolicyOverride>,
    /// The modes it can take from here, the one it has included.
    pub offers: Vec<PolicyMode>,
    /// Why there is none.
    pub fixed: Option<ModeFixed>,
    /// Whether its engine applies it.
    pub health: PolicyHealth,
    /// What it applies to.
    pub targets: PolicyTargets,
    /// The tool that would undo a change.
    pub manager: Option<PolicyManager>,
    /// It is in the namespace of its own engine.
    pub in_engine: bool,
    /// Its exceptions.
    pub exceptions: Vec<PolicyException>,
    /// Who breaks it.
    pub finding: PolicyFinding,
    /// The first objects that break it, by namespace and name.
    pub objects: Vec<RuleObject>,
    /// The first ones its engine could not check: nothing is known of them, and they are in no
    /// count.
    pub unchecked: Vec<RuleObject>,
    /// Those its engine left out, by what it names.
    pub skipped: Vec<PolicySkipped>,
}

/// Objects an engine did not check because it left them out: whether they break the rule is not
/// known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicySkipped {
    /// How many, in the reports that were read.
    pub objects: u32,
    /// The exception the engine names, `namespace/name`. `None`: it names none of this rule.
    pub exception: Option<String>,
    /// The end of this exception has passed.
    pub ended: bool,
}

// ---------------------------------------------------------------- the exceptions

/// What an exception covers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "covers", rename_all = "snake_case")]
pub enum ExceptionCovers {
    /// A workload and its Pods.
    Workload {
        /// Its namespace.
        namespace: String,
        /// Its Kubernetes kind.
        kind: String,
        /// Its name.
        name: String,
    },
    /// Everything in namespaces, as they are written: `*` can stand for a part of a name.
    Namespaces {
        /// The namespaces.
        namespaces: Vec<String>,
    },
    /// Objects by their kinds and their names, as they are written.
    Named {
        /// The kinds.
        kinds: Vec<String>,
        /// The namespaces; empty: all of them.
        namespaces: Vec<String>,
        /// The names; empty: all of them.
        names: Vec<String>,
    },
    /// Everything the rule applies to.
    Everything,
    /// What a condition only its YAML says.
    Written,
}

/// Whether an exception does something now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionWorks {
    /// The engine takes it.
    Yes,
    /// The engine takes no exception.
    Off,
    /// The engine takes only those of another namespace.
    Elsewhere,
    /// Its end has passed.
    Ended,
    /// The settings of the engine could not be read.
    Unknown,
}

/// An exception of a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyException {
    /// The object that holds it. `None`: the rule itself does (Gatekeeper).
    pub key: Option<ObjectKey>,
    /// What it covers.
    pub covers: ExceptionCovers,
    /// Why, by whoever made it; empty when nobody said.
    pub reason: String,
    /// When it ends.
    pub ends_at: Option<UnixMillis>,
    /// Whether it does something.
    pub works: ExceptionWorks,
    /// The other rules it is for: they lose it too when it is deleted.
    pub also_for: Vec<String>,
}

/// Where Kyverno takes exceptions from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExceptionPlace {
    /// It takes none.
    Off,
    /// It would, but no namespace is named for them, and this family needs one.
    NoNamespace,
    /// From every namespace.
    Anywhere,
    /// From one namespace only.
    In(String),
    /// Its settings could not be read.
    #[default]
    Unknown,
}

// ---------------------------------------------------------------- the engines

/// What is known of an engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyEngine {
    /// Which one.
    pub tool: PolicyTool,
    /// Its version, as its Deployment says it.
    pub version: Option<String>,
    /// The namespace it runs in.
    pub namespace: Option<String>,
    /// Whether the part that sees what comes runs. `None`: not known.
    pub guards: Option<bool>,
    /// Whether the part that looks at what exists runs. `None`: not known.
    pub looks: Option<bool>,
    /// Where it takes exceptions from, for the family written in CEL.
    pub exceptions: ExceptionPlace,
    /// The same for the first family.
    pub exceptions_old: ExceptionPlace,
}

impl PolicyEngine {
    /// Nothing known of `tool`.
    pub fn unknown(tool: PolicyTool) -> PolicyEngine {
        PolicyEngine {
            tool,
            version: None,
            namespace: None,
            guards: None,
            looks: None,
            exceptions: ExceptionPlace::Unknown,
            exceptions_old: ExceptionPlace::Unknown,
        }
    }

    /// Where it takes the exceptions of a family from.
    pub fn place(&self, family: PolicyFamily) -> &ExceptionPlace {
        match family {
            PolicyFamily::KyvernoOld => &self.exceptions_old,
            PolicyFamily::Kyverno => &self.exceptions,
            // A constraint holds its own.
            PolicyFamily::Gatekeeper => &ExceptionPlace::Anywhere,
        }
    }
}

// ---------------------------------------------------------------- the page

/// What a list is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComplianceRead {
    /// The rules.
    Rules,
    /// The exceptions of Kyverno.
    Exceptions,
    /// The models of Gatekeeper.
    Templates,
    /// The Deployments of the engines.
    Engines,
    /// The reports of the engines.
    Reports,
    /// The checks of Trivy.
    Checks,
}

/// Something that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceGap {
    /// What.
    pub read: ComplianceRead,
    /// Its name in the addresses, with its group (`clusterpolicies.kyverno.io`).
    pub resource: String,
    /// Why.
    pub why: GapWhy,
    /// The namespace, when only one was asked for.
    pub namespace: Option<String>,
    /// For a refusal: the `kubectl auth can-i` command that says the same.
    pub command: Option<String>,
    /// The account it was refused to.
    pub user: Option<String>,
}

/// A rule something breaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Debt {
    /// The rule.
    pub rule: ObjectKey,
    /// What came of it.
    pub outcome: RuleOutcome,
    /// What the engine says, cleaned and cut.
    pub message: String,
}

/// A workload, or another object, with the rules it breaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Debtor {
    /// Its Kubernetes kind.
    pub kind: String,
    /// Its namespace.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
    /// Its key, when the app can open it.
    pub key: Option<ObjectKey>,
    /// The rules, those that block first.
    pub debts: Vec<Debt>,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ComplianceReport {
    /// The tools the cluster has.
    pub tools: ComplianceTools,
    /// The cluster did not say what it serves: whether it has a tool is not known.
    pub tools_unknown: bool,
    /// The namespaces it is about; empty: all of them.
    #[serde(default)]
    pub namespaces: Vec<String>,
    /// The rules or the lists of reports are being read.
    pub reading: bool,
    /// Whole reports are being read.
    pub reading_whole: bool,
    /// When the rules were read; `None` before.
    pub read_at: Option<UnixMillis>,
    /// Neither a rule, nor what goes with them, nor a report could be: `read_at` is when they
    /// were asked for.
    pub nothing_read: bool,
    /// What could not be read.
    pub gaps: Vec<ComplianceGap>,
    /// What is known of the engines.
    pub engines: Vec<PolicyEngine>,
    /// The rules, those that matter most first. Cut at [`COMPLIANCE_MAX_RULES`].
    pub rules: Vec<PolicyRule>,
    /// How many there are.
    pub rules_total: u32,
    /// The workloads and the other objects that break rules, by namespace. Cut at
    /// [`COMPLIANCE_MAX_DEBTORS`].
    pub debtors: Vec<Debtor>,
    /// How many there are.
    pub debtors_total: u32,
    /// Constraints list fewer violations than they count: objects can be missing.
    pub debtors_cut: bool,
    /// What another engine or Trivy found: rules the app only shows.
    pub others: Vec<RuleScan>,
    /// The whole reports.
    pub reports_read: ScanProgress,
    /// Those that could not be read.
    pub reports_lost: Option<ScansLost>,
    /// The reports of what has no Pod any more: they are left out.
    pub idle: u32,
}

// ---------------------------------------------------------------- what is changed

/// The target of a new exception.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExceptionFor {
    /// The namespace.
    pub namespace: String,
    /// The kind and the name of a workload of it; `None`: the whole namespace.
    pub workload: Option<(String, String)>,
}

/// One change of a rule. Its creation, its edition and its deletion are those of any object.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "order", rename_all = "snake_case")]
pub enum PolicyOrder {
    /// Give it another mode.
    SetMode {
        /// The mode.
        mode: PolicyMode,
    },
    /// Make an exception.
    Except {
        /// What it is for.
        target: ExceptionFor,
        /// Why.
        reason: String,
    },
    /// Take away the exception of a namespace the rule itself holds (Gatekeeper). One of
    /// Kyverno is an object: it is deleted as any other.
    Unexcept {
        /// The namespace, as it is written in the rule.
        namespace: String,
    },
}

/// The object of a new exception.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewException {
    /// Its API group.
    pub group: String,
    /// Its version.
    pub version: String,
    /// Its namespace.
    pub namespace: String,
    /// Its name.
    pub name: String,
}

/// What the popup of an order says, read from the cluster just before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyFacts {
    /// How the rule is written.
    pub family: PolicyFamily,
    /// The number of its version: the order leaves only for this one.
    pub generation: Option<i64>,
    /// Its mode now.
    pub stance: PolicyStance,
    /// Its parts now, when they do not have the same.
    pub parts: Vec<PolicyPart>,
    /// The namespaces where its mode is another one, and stays so.
    pub overrides: Vec<PolicyOverride>,
    /// The tool that would undo the change.
    pub manager: Option<PolicyManager>,
    /// What breaks the rule already can still be changed: only what is new is refused.
    pub tolerates: bool,
    /// The rule is in the namespace of its own engine.
    pub in_engine: bool,
    /// For an exception of Kyverno: the object that is created.
    pub creates: Option<NewException>,
    /// For an exception of Kyverno: where it takes them from. Not known: it may do nothing.
    pub place: ExceptionPlace,
}

/// A rule that a refusal of the cluster names. The message has its name only: neither its kind
/// nor its namespace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NamedRule {
    /// Who refused.
    pub tool: PolicyTool,
    /// The name of the rule.
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kinds_of_rules_are_known_by_group_and_name() {
        for (group, plural) in [
            (KYVERNO_OLD_GROUP, "clusterpolicies"),
            (KYVERNO_OLD_GROUP, "policies"),
            (KYVERNO_GROUP, "validatingpolicies"),
            (KYVERNO_GROUP, "namespacedimagevalidatingpolicies"),
            (KYVERNO_GROUP, "deletingpolicies"),
            (GATEKEEPER_GROUP, "k8srequiredlabels"),
        ] {
            assert!(is_policy(group, plural), "{group}/{plural}");
        }
        for (group, plural) in [
            (KYVERNO_OLD_GROUP, KYVERNO_EXCEPTIONS),
            (KYVERNO_OLD_GROUP, "cleanuppolicies"),
            (KYVERNO_GROUP, KYVERNO_EXCEPTIONS),
            (GATEKEEPER_TEMPLATES_GROUP, GATEKEEPER_TEMPLATES),
            (
                "admissionregistration.k8s.io",
                "validatingadmissionpolicies",
            ),
        ] {
            assert!(!is_policy(group, plural), "{group}/{plural}");
        }
    }

    #[test]
    fn a_rule_without_a_result_is_never_counted_as_respected() {
        let unknown = PolicyFinding::Unknown(PolicyUnknown::NoReport);
        assert!(!unknown.is_broken());
        assert_ne!(unknown, PolicyFinding::Respected { at: None });
        assert!(PolicyMode::ALL.is_sorted(), "the strongest first");
    }
}
