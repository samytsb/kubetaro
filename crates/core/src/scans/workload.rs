//! What is about one workload, or one Pod: its tab reads the reports of its namespace by their
//! columns, then the whole ones of its containers and of its rules.

use std::collections::BTreeMap;

use futures_util::StreamExt;
use futures_util::stream;
use kd_api::scans::{
    BrokenRule, ContainerFinding, ContainerFlaws, ContainerScan, RuleSource, SCANS_MAX_ROWS,
    ScanDoubt, ScanRead, ScanTools, WorkloadScans,
};
use kd_api::{ObjectKey, UnixMillis};

use super::board::{Slots, is_old};
use super::image::{ImageName, named};
use super::read::{
    ImageHead, Lists, Missing, ReportKinds, ReportRef, RuleHead, read_image, read_lists, read_rules,
};
use super::runs::{Named, Place, cron_of, owners, places_of};
use super::wire::{ImageReport, RuleResult};
use crate::live::ApiTransport;
use crate::model::{Pod, State};

/// The whole reports read at the same time.
const REPORTS_AT_ONCE: usize = 4;

/// The most reports read that are about several objects each: some tools write one for a whole
/// namespace.
const SHARED_REPORTS: usize = 4;

/// A workload or a Pod, and what the reports about it can belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    key: ObjectKey,
    namespace: String,
    itself: Named,
    /// The containers of its newest Pod.
    places: Vec<Place>,
    /// What the checks of Trivy can belong to: what makes its newest Pod, then itself.
    scanned: Vec<Named>,
    /// The objects of the policies: itself, and what it makes.
    judged: Vec<Named>,
}

impl Subject {
    /// The object `key`, of the Kubernetes kind `kind`. `None`: it is in no namespace.
    pub fn of(state: &State, key: &ObjectKey, kind: &str) -> Option<Subject> {
        let namespace = key.namespace.clone()?;
        let itself: Named = (kind.to_string(), key.name.clone());
        let made_here = |pod: &&Pod| {
            let (owner, top) = owners(pod);
            let of_cron = kind == "CronJob"
                && owner.0 == "Job"
                && cron_of(&owner.1) == Some(key.name.as_str());
            owner == itself || top == itself || of_cron
        };
        let pods = || {
            state
                .pods
                .values()
                .filter(|pod| pod.meta.namespace.as_deref() == Some(namespace.as_str()))
        };
        let newest = if kind == "Pod" {
            pods().find(|pod| pod.meta.name.as_str() == key.name)
        } else {
            pods()
                .filter(|pod| !pod.has_ended())
                .filter(made_here)
                .max_by_key(|pod| (pod.meta.created_at, pod.meta.name.to_string()))
        };
        let mut scanned = Vec::new();
        let mut judged = vec![itself.clone()];
        if let Some(pod) = newest {
            let (owner, _) = owners(pod);
            if kind != "Pod" {
                judged.extend([
                    owner.clone(),
                    ("Pod".to_string(), pod.meta.name.to_string()),
                ]);
            }
            scanned.push(owner);
        }
        scanned.push(itself.clone());
        Some(Subject {
            places: newest.map(places_of).unwrap_or_default(),
            key: key.clone(),
            namespace,
            itself,
            scanned,
            judged,
        })
    }

    /// Its key.
    pub fn key(&self) -> &ObjectKey {
        &self.key
    }

    /// Its containers with their reports: those of its newest Pod, or those of its own reports
    /// when it has none.
    fn containers<'a>(
        &self,
        heads: &'a [ImageHead],
    ) -> Vec<(ContainerScan, Option<&'a ImageHead>)> {
        let scan = |name: &str, init: bool, image: String| ContainerScan {
            name: name.to_string(),
            init,
            image,
            finding: ContainerFinding::Unscanned,
        };
        if self.places.is_empty() {
            let mut own: Vec<&ImageHead> = heads
                .iter()
                .filter(|head| head.owner == self.itself)
                .collect();
            own.sort_by(|a, b| a.container.cmp(&b.container));
            return own
                .into_iter()
                .map(|head| {
                    let image = named(&head.repository, &head.tag);
                    (scan(&head.container, false, image), Some(head))
                })
                .collect();
        }
        let slots = Slots::of(heads);
        self.places
            .iter()
            .map(|place| {
                let (head, _) = slots.report_of(place);
                (
                    scan(&place.container, place.init, place.image.clone()),
                    head,
                )
            })
            .collect()
    }

    /// The reports about its rules.
    fn rules<'a>(&self, heads: &'a [RuleHead]) -> Vec<&'a RuleHead> {
        let is = |head: &RuleHead, own: &Named| {
            head.about
                .as_ref()
                .is_some_and(|about| about.kind == own.0 && about.name == own.1)
        };
        // One of the checks: the ReplicaSet and its Deployment would say the same twice.
        let checks = self.scanned.iter().find_map(|own| {
            heads
                .iter()
                .find(|head| head.at.kind.read == ScanRead::Checks && is(head, own))
        });
        let policies = || {
            heads
                .iter()
                .filter(|head| head.at.kind.read == ScanRead::Policies)
        };
        let own = policies().filter(|head| self.judged.iter().any(|own| is(head, own)));
        let shared = policies()
            .filter(|head| head.about.is_none())
            .take(SHARED_REPORTS);
        checks.into_iter().chain(own).chain(shared).collect()
    }
}

/// What the report of a container says now.
fn finding(image: &str, report: ImageReport, now: UnixMillis) -> ContainerFinding {
    let same = ImageName::parse(image).is(&report.repository, &report.tag);
    let doubt = if same {
        is_old(report.written_at, now).then_some(ScanDoubt::Old)
    } else {
        Some(ScanDoubt::ImageChanged)
    };
    let mut flaws = ContainerFlaws {
        scanned_at: report.written_at,
        doubt,
        scanned: (!same).then(|| named(&report.repository, &report.tag)),
        counts: report.counts(),
        fixable: report.fixable(),
        system: report.system,
        flaws: report.flaws,
    };
    flaws.flaws.truncate(SCANS_MAX_ROWS);
    ContainerFinding::Read(Box::new(flaws))
}

/// The rules of `results` about `judged`, each once, the policies first, then the worst first.
fn broken(results: impl IntoIterator<Item = RuleResult>) -> Vec<BrokenRule> {
    let mut found: BTreeMap<(RuleSource, String, String), BrokenRule> = BTreeMap::new();
    for result in results {
        let rule = BrokenRule {
            source: result.source,
            policy: result.policy,
            rule: result.rule,
            title: result.title,
            severity: result.severity,
            outcome: result.outcome,
            message: result.message,
        };
        let key = (rule.source.clone(), rule.policy.clone(), rule.rule.clone());
        let known = found.entry(key).or_insert_with(|| rule.clone());
        if rule.outcome < known.outcome {
            *known = rule;
        }
    }
    let mut rules: Vec<BrokenRule> = found.into_values().collect();
    rules.sort_by_key(|rule| {
        (
            rule.source == RuleSource::Trivy,
            rule.outcome,
            rule.severity,
        )
    });
    rules.truncate(SCANS_MAX_ROWS);
    rules
}

/// What the reports say of `subject`, and what could not be read.
pub async fn read_workload(
    transport: &dyn ApiTransport,
    kinds: &ReportKinds,
    subject: &Subject,
    now: UnixMillis,
) -> (WorkloadScans, Vec<Missing>) {
    let namespaces = std::slice::from_ref(&subject.namespace);
    let Lists {
        images,
        rules,
        mut missing,
        answered,
    } = read_lists(transport, kinds, namespaces).await;
    let nothing_read = !answered && !missing.is_empty();

    // Owned: the futures of a borrowed list are not `Send`.
    let placed: Vec<(ContainerScan, Option<ReportRef>)> = subject
        .containers(&images)
        .into_iter()
        .map(|(container, head)| (container, head.map(|head| head.at.clone())))
        .collect();
    let containers: Vec<ContainerScan> = stream::iter(placed)
        .map(|(mut container, at)| async move {
            if let Some(at) = at {
                container.finding = match read_image(transport, &at).await {
                    Ok(report) => finding(&container.image, report, now),
                    Err(why) => ContainerFinding::Unreadable(why),
                };
            }
            container
        })
        .buffered(REPORTS_AT_ONCE)
        .collect()
        .await;

    let heads = subject.rules(&rules);
    let has = |read: ScanRead| {
        heads
            .iter()
            .any(|head| head.at.kind.read == read && head.about.is_some())
    };
    let mut found = ScanTools {
        images: containers
            .iter()
            .any(|container| container.finding != ContainerFinding::Unscanned),
        checks: has(ScanRead::Checks),
        policies: has(ScanRead::Policies),
    };
    let ruled_at = heads.iter().filter_map(|head| head.written_at).min();
    let broken_ones: Vec<ReportRef> = heads
        .iter()
        .filter(|head| head.weight.total() > 0)
        .map(|head| head.at.clone())
        .collect();
    let reports: Vec<_> = stream::iter(broken_ones)
        .map(|at| async move {
            let read = read_rules(transport, &at).await;
            (at, read)
        })
        .buffered(REPORTS_AT_ONCE)
        .collect()
        .await;
    let mut results = Vec::new();
    for (at, report) in reports {
        match report {
            Ok(report) => results.extend(report.results.into_iter().filter(|result| {
                let about = &result.about;
                result.source == RuleSource::Trivy
                    || subject
                        .judged
                        .iter()
                        .any(|own| about.kind == own.0 && about.name == own.1)
            })),
            Err(why) => missing.push(Missing {
                kind: at.kind,
                namespace: at.namespace,
                why,
            }),
        }
    }
    // A shared report that names the object is one about it.
    found.policies |= results
        .iter()
        .any(|result| result.source != RuleSource::Trivy);
    let scans = WorkloadScans {
        key: subject.key.clone(),
        tools: kinds.tools(),
        reading: false,
        read_at: Some(now),
        nothing_read,
        gaps: Vec::new(),
        containers,
        rules: broken(results),
        found,
        ruled_at,
    };
    (scans, missing)
}
