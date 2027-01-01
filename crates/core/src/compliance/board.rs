//! The page: the rules, with what the reports and the audits say of them. Pure.
//!
//! - A result of Kyverno is given to its rule by the engine that wrote it and its name. What
//!   finds no rule is about one that was deleted: its reports outlive it for some minutes. It
//!   stays apart, with what other engines wrote ([`ComplianceReport::others`]), only when some
//!   rules of Kyverno could not be read.
//! - A rule nobody breaks is respected only if an engine says that it checked it. Otherwise the
//!   page says why nothing is known ([`PolicyUnknown`]).
//! - What an engine left out is counted apart ([`PolicySkipped`]): it may break the rule. An
//!   exception is named only when it is one of this rule: a report can say anything.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use kd_api::compliance::{
    COMPLIANCE_MAX_DEBTORS, COMPLIANCE_MAX_RULES, ComplianceRead, ComplianceReport, Debt, Debtor,
    ExceptionCovers, ExceptionPlace, ExceptionWorks, PolicyDoes, PolicyEngine, PolicyException,
    PolicyFamily, PolicyFinding, PolicyHealth, PolicyMode, PolicyRule, PolicySkipped,
    PolicyTargets, PolicyTool, PolicyUnknown,
};
use kd_api::resources::KindList;
use kd_api::scans::{RuleObject, RuleOutcome, RuleSource, SCANS_MAX_OBJECTS, ScansReport};
use kd_api::upgrade::GapWhy;
use kd_api::{ObjectKey, UnixMillis};

use super::exception::{Exception, made_by};
use super::read::{Definitions, PolicyKinds};
use super::wire::{Definition, Violation};
use crate::scans::{Board, Named, Wholes, key_of};

/// What the page is made of.
pub struct ComplianceBoard<'a> {
    /// The rules, once they are read.
    pub definitions: &'a Definitions,
    /// The reports brought to what runs. Without any, the board of no list: it knows the Pods.
    pub reports: &'a Board,
    /// The whole reports read so far.
    pub wholes: &'a Wholes,
    /// Whether the reports are listed, and not refused.
    pub listed: Listed,
    /// What the cluster serves.
    pub kinds: &'a KindList,
    /// The namespaces picked; empty: all of them.
    pub namespaces: &'a [String],
    /// More whole reports are being read.
    pub reading_whole: bool,
    /// Now.
    pub now: UnixMillis,
}

/// What became of the lists of the reports of the engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listed {
    /// The cluster does not serve any.
    NotServed,
    /// They are being read.
    Reading,
    /// One could not be read.
    Unread(GapWhy),
    /// They were read.
    Yes,
}

/// The objects of a rule by namespace and workload, with what came of each.
type Objects = BTreeMap<(Option<String>, Named), Seen>;
/// What breaks a rule, by namespace then by name, with where it opens and all it breaks.
type Debtors = BTreeMap<(Option<String>, Named), (Option<ObjectKey>, Vec<Ranked>)>;

/// What the engine of a rule left out, each with the exception it names and whether its end has
/// passed.
type Skips = BTreeMap<(Option<String>, Named), Option<(String, bool)>>;

/// What came of an object.
struct Seen {
    outcome: RuleOutcome,
    message: String,
    group: Option<String>,
}

fn number(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The rules by how a report names them.
struct Names<'a>(HashMap<(PolicyFamily, &'a str, Option<&'a str>, &'a str), usize>);

impl<'a> Names<'a> {
    fn of(rules: &'a [Definition]) -> Self {
        Names(
            rules
                .iter()
                .enumerate()
                .map(|(at, rule)| {
                    let key = (
                        rule.family,
                        rule.kind.as_str(),
                        rule.namespace.as_deref(),
                        rule.name.as_str(),
                    );
                    (key, at)
                })
                .collect(),
        )
    }

    /// The rule `engine` calls `policy` in a report about an object of `namespace`.
    fn find(&self, engine: &str, policy: &str, namespace: Option<&str>) -> Option<usize> {
        let (own, name) = match policy.split_once('/') {
            Some((own, name)) => (Some(own), name),
            None => (None, policy),
        };
        let get = |family, kind: &str, namespace: Option<&str>, name: &str| {
            self.0.get(&(family, kind, namespace, name)).copied()
        };
        if engine.eq_ignore_ascii_case("kyverno") {
            let old = PolicyFamily::KyvernoOld;
            return match own {
                Some(own) => get(old, "Policy", Some(own), name),
                None => get(old, "ClusterPolicy", None, name)
                    .or_else(|| get(old, "Policy", namespace, name)),
            };
        }
        // `ValidatingAdmissionPolicy`: a rule of Kubernetes that Kyverno wrote from its own.
        if engine.ends_with("AdmissionPolicy") {
            return if let Some(name) = policy.strip_prefix("cpol-") {
                get(PolicyFamily::KyvernoOld, "ClusterPolicy", None, name)
            } else if let Some(name) = policy.strip_prefix("vpol-") {
                get(PolicyFamily::Kyverno, "ValidatingPolicy", None, name)
            } else if let Some(name) = policy.strip_prefix("mpol-") {
                get(PolicyFamily::Kyverno, "MutatingPolicy", None, name)
            } else {
                None
            };
        }
        let kind = engine.strip_prefix("Kyverno")?;
        let kind = kind.strip_prefix("Namespaced").unwrap_or(kind);
        let new = PolicyFamily::Kyverno;
        let of_namespace = format!("Namespaced{kind}");
        match own {
            Some(own) => get(new, &of_namespace, Some(own), name),
            None => get(new, kind, None, name).or_else(|| get(new, &of_namespace, namespace, name)),
        }
    }
}

/// Whether what `engine` calls `policy` in a report is a rule of Kyverno.
fn of_kyverno(engine: &str, policy: &str) -> bool {
    engine.eq_ignore_ascii_case("kyverno")
        || engine.starts_with("Kyverno")
        || (engine.ends_with("AdmissionPolicy")
            && ["cpol-", "vpol-", "mpol-"]
                .iter()
                .any(|start| policy.starts_with(start)))
}

/// Whether there is something to respect in a rule that does this.
fn checks(does: PolicyDoes) -> bool {
    matches!(does, PolicyDoes::Checks | PolicyDoes::ChecksImages)
}

fn add(objects: &mut Objects, at: (Option<String>, Named), seen: Seen) {
    match objects.get_mut(&at) {
        Some(known) if seen.outcome < known.outcome => *known = seen,
        Some(_) => {}
        None => {
            objects.insert(at, seen);
        }
    }
}

impl ComplianceBoard<'_> {
    /// The page. The tools, the gaps and the time are for the caller.
    pub fn answer(&self) -> ComplianceReport {
        let rules = &self.definitions.rules;
        let names = Names::of(rules);
        let whole = self.reports.answer(self.wholes, self.kinds, self.now);
        let mut objects: Vec<Objects> = rules.iter().map(|_| Objects::new()).collect();
        for found in self.reports.found(self.wholes) {
            let result = found.result;
            let RuleSource::Policy(engine) = &result.source else {
                continue;
            };
            let namespace = result.about.namespace.as_deref();
            let own = names
                .find(engine, &result.policy, namespace)
                .and_then(|at| objects.get_mut(at));
            if let Some(own) = own {
                let seen = Seen {
                    outcome: result.outcome,
                    message: result.message.clone(),
                    group: found.group.map(str::to_string),
                };
                add(own, (namespace.map(str::to_string), found.top), seen);
            }
        }
        let mut skips: Vec<Skips> = rules.iter().map(|_| Skips::new()).collect();
        for (top, skip) in self.reports.skipped(self.wholes) {
            let namespace = skip.about.namespace.as_deref();
            let Some(at) = names.find(&skip.engine, &skip.policy, namespace) else {
                continue;
            };
            let named = self.named(&rules[at], &skip.names);
            let own = skips[at]
                .entry((namespace.map(str::to_string), top))
                .or_default();
            *own = own.take().or(named);
        }
        let checked: HashSet<usize> = self
            .reports
            .checked(self.wholes)
            .filter_map(|(namespace, (engine, policy))| names.find(engine, policy, namespace))
            .collect();
        let served = PolicyKinds::of(self.kinds);
        let mut debtors = Debtors::new();
        let mut made: Vec<PolicyRule> = Vec::new();
        let mut cut = false;
        for (at, ((rule, mut own), mut skips)) in rules.iter().zip(objects).zip(skips).enumerate() {
            let Some(kind) = served.key_kind(rule.family, &rule.kind) else {
                continue;
            };
            // The rules may be those of every namespace.
            let elsewhere = rule
                .namespace
                .as_ref()
                .is_some_and(|own| !self.namespaces.is_empty() && !self.namespaces.contains(own));
            if elsewhere {
                continue;
            }
            let key = ObjectKey {
                kind,
                namespace: rule.namespace.clone(),
                name: rule.name.clone(),
            };
            // What it wrote before it stopped is the past; and an object that Kyverno has not
            // changed yet "fails" the rule that changes it: it breaks nothing.
            if rule.health == PolicyHealth::NotApplied || !checks(rule.does) {
                own.clear();
                skips.clear();
            }
            skips.retain(|object, _| !own.contains_key(object));
            let listed = self.violations(rule, &mut own);
            // What the engine could not check is not broken: nobody knows.
            let (failed, own): (Objects, Objects) = own
                .into_iter()
                .partition(|(_, seen)| seen.outcome == RuleOutcome::Error);
            let finding = match rule.family {
                PolicyFamily::Gatekeeper => self.audited(rule, listed, number(own.len())),
                _ if own.is_empty() && !failed.is_empty() => {
                    PolicyFinding::Unknown(PolicyUnknown::NotChecked)
                }
                _ => {
                    let said = Said {
                        broken: own.len(),
                        checked: checked.contains(&at),
                        skipped: !skips.is_empty(),
                    };
                    self.reported(rule, said, &whole)
                }
            };
            cut |= matches!(
                finding,
                PolicyFinding::Violations { cut: true, .. }
                    | PolicyFinding::Unknown(PolicyUnknown::ListCut)
            );
            let blocks = rule.stance.strongest();
            let of =
                |((namespace, (kind, name)), seen): (&(Option<String>, Named), &Seen)| RuleObject {
                    kind: kind.clone(),
                    namespace: namespace.clone(),
                    name: name.clone(),
                    key: key_of(
                        self.kinds,
                        seen.group.as_deref(),
                        kind,
                        namespace.as_deref(),
                        name,
                    ),
                    outcome: seen.outcome,
                    message: seen.message.clone(),
                };
            let unchecked = failed.iter().take(SCANS_MAX_OBJECTS).map(of).collect();
            let mut shown = Vec::new();
            for (at, seen) in own.iter() {
                let (namespace, (kind, name)) = at;
                let object = of((at, seen));
                let opens = object.key.clone();
                if shown.len() < SCANS_MAX_OBJECTS {
                    shown.push(object);
                }
                let debtor = debtors
                    .entry((namespace.clone(), (kind.clone(), name.clone())))
                    .or_insert_with(|| (opens, Vec::new()));
                debtor.1.push(Ranked {
                    mode: blocks,
                    debt: Debt {
                        rule: key.clone(),
                        outcome: seen.outcome,
                        message: seen.message.clone(),
                    },
                });
            }
            let rule = PolicyRule {
                skipped: by_exception(skips),
                ..self.rule(rule, key, finding, (shown, unchecked), &served)
            };
            made.push(rule);
        }
        made.sort_by_cached_key(order);
        let rules_total = number(made.len());
        made.truncate(COMPLIANCE_MAX_RULES);
        let debtors_total = number(debtors.len());
        let debtors = debtors
            .into_iter()
            .take(COMPLIANCE_MAX_DEBTORS)
            .map(|((namespace, (kind, name)), (key, mut debts))| {
                debts.sort_by_key(|ranked| (ranked.mode.is_none(), ranked.mode));
                Debtor {
                    kind,
                    namespace,
                    name,
                    key,
                    debts: debts.into_iter().map(|ranked| ranked.debt).collect(),
                }
            })
            .collect();
        let all_read = !self.definitions.missing.iter().any(|missing| {
            let family = PolicyFamily::of_group(&missing.group);
            missing.read == ComplianceRead::Rules
                && family.is_some_and(|family| family.tool() == PolicyTool::Kyverno)
        });
        let others = whole
            .rules
            .iter()
            .filter(|scan| match &scan.source {
                RuleSource::Trivy => true,
                RuleSource::Policy(engine) if all_read && of_kyverno(engine, &scan.policy) => false,
                RuleSource::Policy(engine) => {
                    let of = |namespace| names.find(engine, &scan.policy, namespace);
                    of(None).is_none()
                        && !scan
                            .objects
                            .iter()
                            .any(|object| of(object.namespace.as_deref()).is_some())
                }
            })
            .cloned()
            .collect();
        ComplianceReport {
            namespaces: self.namespaces.to_vec(),
            engines: self.definitions.engines.clone(),
            rules: made,
            rules_total,
            debtors,
            debtors_total,
            debtors_cut: cut,
            others,
            reports_read: whole.rules_read,
            reports_lost: whole.rules_lost,
            idle: whole.idle,
            reading_whole: self.reading_whole,
            ..ComplianceReport::default()
        }
    }

    /// Brings the violations a constraint lists to `objects`; how many are in the namespaces
    /// picked.
    fn violations(&self, rule: &Definition, objects: &mut Objects) -> usize {
        let Some(audit) = &rule.audit else { return 0 };
        let here = |violation: &&Violation| {
            self.namespaces.is_empty()
                || violation
                    .namespace
                    .as_ref()
                    .is_some_and(|own| self.namespaces.contains(own))
        };
        let mut listed = 0;
        // The audit has one violation for each thing an object lacks.
        let mut audited: BTreeMap<_, (&Violation, Vec<&str>)> = BTreeMap::new();
        for violation in audit.violations.iter().filter(here) {
            listed += 1;
            let object = (&violation.namespace, &violation.kind, &violation.name);
            let (_, said) = audited
                .entry(object)
                .or_insert_with(|| (violation, Vec::new()));
            if !said.contains(&violation.message.as_str()) {
                said.push(&violation.message);
            }
        }
        for (violation, said) in audited.into_values() {
            let namespace = violation.namespace.as_deref();
            // A Pod that is gone since the audit is still what the audit counted: of its
            // workload when its name says which.
            let gone = || {
                let living = self.reports.workloads(namespace?);
                made_by(&violation.kind, &violation.name, living).cloned()
            };
            let top = self
                .reports
                .top(namespace, &violation.kind, &violation.name)
                .or_else(gone)
                .unwrap_or_else(|| (violation.kind.clone(), violation.name.clone()));
            let group = violation.group.clone().filter(|_| top.0 == violation.kind);
            let seen = Seen {
                outcome: RuleOutcome::Fail,
                message: said.join(" · "),
                group,
            };
            add(objects, (violation.namespace.clone(), top), seen);
        }
        listed
    }

    /// Who breaks a rule of Gatekeeper: `here` violations, of `objects`.
    fn audited(&self, rule: &Definition, here: usize, objects: u32) -> PolicyFinding {
        let unknown = PolicyFinding::Unknown;
        let Some(audit) = &rule.audit else {
            return unknown(PolicyUnknown::NeverAudited);
        };
        let Some(at) = audit.at else {
            return unknown(match rule.health {
                PolicyHealth::NotReady(_) => PolicyUnknown::NotReady,
                _ => PolicyUnknown::NeverAudited,
            });
        };
        let listed = number(audit.violations.len());
        let cut = audit.total > listed;
        let at = Some(at);
        if audit.total == 0 {
            return PolicyFinding::Respected { at };
        }
        if self.namespaces.is_empty() {
            return PolicyFinding::Violations {
                total: audit.total,
                listed,
                objects,
                cut,
                at,
            };
        }
        match (here, cut) {
            (0, true) => unknown(PolicyUnknown::ListCut),
            (0, false) => PolicyFinding::Respected { at },
            (here, cut) => PolicyFinding::Violations {
                total: number(here),
                listed: number(here),
                objects,
                cut,
                at,
            },
        }
    }

    /// Who breaks a rule of Kyverno.
    fn reported(&self, rule: &Definition, said: Said, reports: &ScansReport) -> PolicyFinding {
        let left = reports.rules_read.left() > 0;
        let why = if !checks(rule.does) {
            PolicyUnknown::ChecksNothing
        } else if rule.health == PolicyHealth::NotApplied {
            PolicyUnknown::NotApplied
        } else if said.broken > 0 {
            return PolicyFinding::Objects {
                total: number(said.broken),
                whole: !left && reports.rules_lost.is_none(),
            };
        } else if matches!(rule.health, PolicyHealth::NotReady(_)) {
            PolicyUnknown::NotReady
        } else if !rule.background {
            PolicyUnknown::NoBackground
        } else {
            match self.listed {
                Listed::NotServed => PolicyUnknown::NoReports,
                Listed::Reading => PolicyUnknown::Reading,
                Listed::Unread(why) => PolicyUnknown::Unread(why),
                Listed::Yes if left && self.reading_whole => PolicyUnknown::Reading,
                Listed::Yes if left => PolicyUnknown::NotAllRead,
                Listed::Yes => match reports.rules_lost {
                    Some(lost) => PolicyUnknown::Unread(lost.why),
                    None if said.checked => return PolicyFinding::Respected { at: None },
                    None if self.reading_whole => PolicyUnknown::Reading,
                    None if said.skipped => PolicyUnknown::Skipped,
                    None => PolicyUnknown::NoReport,
                },
            }
        };
        PolicyFinding::Unknown(why)
    }

    fn rule(
        &self,
        rule: &Definition,
        key: ObjectKey,
        finding: PolicyFinding,
        (objects, unchecked): (Vec<RuleObject>, Vec<RuleObject>),
        served: &PolicyKinds,
    ) -> PolicyRule {
        let engine = self
            .definitions
            .engines
            .iter()
            .find(|engine| engine.tool == rule.family.tool());
        let mut exceptions: Vec<PolicyException> = rule
            .excluded
            .iter()
            .map(|(namespace, reason)| PolicyException {
                key: None,
                covers: ExceptionCovers::Namespaces {
                    namespaces: vec![namespace.clone()],
                },
                reason: reason.clone(),
                ends_at: None,
                works: ExceptionWorks::Yes,
                also_for: Vec::new(),
            })
            .collect();
        exceptions.extend(
            self.definitions
                .exceptions
                .iter()
                .filter(|exception| exception.rules.iter().any(|own| own.is(rule)))
                .map(|exception| PolicyException {
                    key: served
                        .exception_kind(exception.family)
                        .map(|kind| ObjectKey {
                            kind,
                            namespace: Some(exception.namespace.clone()),
                            name: exception.name.clone(),
                        }),
                    covers: exception.covers.clone(),
                    reason: exception.reason.clone(),
                    ends_at: exception.ends_at,
                    works: self.works(rule, exception, engine),
                    also_for: exception
                        .rules
                        .iter()
                        .filter(|own| !own.is(rule))
                        .map(|own| own.name.clone())
                        .collect(),
                }),
        );
        PolicyRule {
            in_engine: rule.namespace.is_some()
                && engine.is_some_and(|engine| engine.namespace == rule.namespace),
            key,
            uid: rule.uid.clone(),
            kind: rule.kind.clone(),
            family: rule.family,
            title: rule.title.clone(),
            says: rule.says.clone(),
            severity: rule.severity,
            does: rule.does,
            stance: rule.stance.clone(),
            parts: rule.parts.clone(),
            overrides: rule.overrides.clone(),
            offers: rule.offers.clone(),
            fixed: rule.fixed,
            health: rule.health.clone(),
            targets: self.targets(rule),
            manager: rule.manager.clone(),
            exceptions,
            finding,
            objects,
            unchecked,
            skipped: Vec::new(),
        }
    }

    /// The exception of `rule` a skipped result names among `words`, and whether its end has
    /// passed: one it names with its namespace first, then one that does something.
    fn named(&self, rule: &Definition, words: &[String]) -> Option<(String, bool)> {
        self.definitions
            .exceptions
            .iter()
            .filter(|exception| exception.rules.iter().any(|own| own.is(rule)))
            .filter_map(|exception| {
                let whole = format!("{}/{}", exception.namespace, exception.name);
                let exact = words.contains(&whole);
                let named = exact || words.contains(&exception.name);
                let ended = exception.ends_at.is_some_and(|at| at <= self.now);
                named.then_some((exact, whole, ended))
            })
            .min_by_key(|(exact, _, ended)| (!exact, *ended))
            .map(|(_, whole, ended)| (whole, ended))
    }

    /// What a rule looks at. The second family of Kyverno names the kinds by their plural.
    fn targets(&self, rule: &Definition) -> PolicyTargets {
        let mut targets = rule.targets.clone();
        if rule.family == PolicyFamily::Kyverno {
            for own in &mut targets.kinds {
                let served = self.kinds.kinds.iter().find(|kind| kind.plural == *own);
                if let Some(kind) = served {
                    own.clone_from(&kind.name);
                }
            }
        }
        targets
    }

    /// Whether an exception does something now.
    fn works(
        &self,
        rule: &Definition,
        exception: &Exception,
        engine: Option<&PolicyEngine>,
    ) -> ExceptionWorks {
        if exception.ends_at.is_some_and(|at| at <= self.now) {
            return ExceptionWorks::Ended;
        }
        if rule.health == PolicyHealth::NotApplied {
            return ExceptionWorks::Off;
        }
        match engine.map_or(&ExceptionPlace::Unknown, |engine| engine.place(rule.family)) {
            ExceptionPlace::Off | ExceptionPlace::NoNamespace => ExceptionWorks::Off,
            ExceptionPlace::Anywhere => ExceptionWorks::Yes,
            ExceptionPlace::In(namespace) if *namespace == exception.namespace => {
                ExceptionWorks::Yes
            }
            ExceptionPlace::In(_) => ExceptionWorks::Elsewhere,
            ExceptionPlace::Unknown => ExceptionWorks::Unknown,
        }
    }
}

/// What the reports say of a rule.
struct Said {
    /// How many objects break it.
    broken: usize,
    /// Something was checked against it.
    checked: bool,
    /// Something was left out.
    skipped: bool,
}

/// How many objects each exception left out, those it does not name last.
fn by_exception(skips: Skips) -> Vec<PolicySkipped> {
    let mut found: BTreeMap<(bool, Option<(String, bool)>), usize> = BTreeMap::new();
    for exception in skips.into_values() {
        *found.entry((exception.is_none(), exception)).or_default() += 1;
    }
    found
        .into_iter()
        .map(|((_, exception), objects)| {
            let (exception, ended) = exception.unzip();
            PolicySkipped {
                objects: number(objects),
                exception,
                ended: ended.unwrap_or_default(),
            }
        })
        .collect()
}

/// A broken rule of a workload, with what it does.
struct Ranked {
    mode: Option<PolicyMode>,
    debt: Debt,
}

/// The order of the rules: those something breaks, the strongest mode first; then those the
/// engine does not apply; then those nobody knows about; then the respected ones; last those
/// that check nothing.
fn order(rule: &PolicyRule) -> impl Ord + use<> {
    let place = match (&rule.finding, &rule.health) {
        (finding, _) if finding.is_broken() => 0,
        (_, PolicyHealth::NotApplied | PolicyHealth::NotReady(_)) => 1,
        (PolicyFinding::Unknown(PolicyUnknown::ChecksNothing), _) => 4,
        (PolicyFinding::Unknown(_), _) => 2,
        _ => 3,
    };
    let mode = rule.stance.strongest();
    (
        place,
        (mode.is_none(), mode),
        Reverse(rule.finding.count()),
        rule.key.name.clone(),
        rule.key.namespace.clone(),
        rule.kind.clone(),
    )
}
