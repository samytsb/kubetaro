//! What to settle before a cluster goes to another version of Kubernetes (U1 to U9 of
//! `docs/behaviour.md`).
//!
//! - [`read`] asks the cluster once for what the page shows. [`read_calls`] reads the counter
//!   of the deprecated APIs in the metrics, and [`read_manifests`] the manifests of the Helm
//!   releases, on a click only.
//! - [`answer`] puts it together for one target. It is pure: picking another target asks the
//!   cluster nothing.
//!
//! # Rules
//!
//! - **Versions** (the version skew policy of Kubernetes): the API server goes through each
//!   minor version, and accepts a kubelet up to three minor versions older, two when that
//!   kubelet is before 1.25. A kubelet is never newer than the API server.
//! - **APIs**: `table` says which versions leave, `calls` and the `managedFields` of the
//!   objects who uses them. A call is a fact. What an object was written with is a lead: its
//!   manager may have changed since, so it is to check.
//! - **Drain**: `drain`, by the rules of `kubectl drain` and of the eviction.
//! - **Webhooks**: one with `failurePolicy: Fail` and no ready Pod refuses what it is asked
//!   about, the Pods a drain moves among them.
//! - **Nothing read is never nothing found**: what could not be read is a [`Missing`], and
//!   its check is not made.

mod calls;
mod drain;
mod read;
mod table;
mod wire;

use std::collections::BTreeMap;

use futures_util::StreamExt;
use kd_api::upgrade::{
    ApiCheck, ApisCheck, DrainCheck, Finding, FindingWhat, Findings, GapWhy, Kubelets, ManifestApi,
    ManifestsRead, Minor, ObjectList, ReleasesCheck, UPGRADE_MAX_FINDINGS, UPGRADE_MAX_OBJECTS,
    UpgradeAnswer, UpgradeGap, UpgradeRead, VersionsCheck, WebhooksCheck,
};
use kd_api::{ObjectKey, UnixMillis};

use self::table::{Removal, leaving, removal_of};
use crate::identity::CanICheck;
use crate::kinds::engine_kind;
use crate::live::ApiTransport;

pub use self::calls::{Calls, METRICS, read_calls};
pub use self::read::{LIST_DEADLINE, MAX_PAGES, MAX_WEBHOOK_SERVICES, PAGE_OBJECTS, Served, read};
// The page that compares two sides reads its lists the same way.
pub(crate) use self::read::{Form, one, pages};
pub use self::table::KNOWN_UNTIL;
pub(crate) use self::wire::Page;
pub use self::wire::{NodeFact, ReleaseFact};

/// The most releases whose manifest is read.
pub const MAX_MANIFESTS: usize = 500;

/// The manifests read at the same time.
const MANIFESTS_AT_ONCE: usize = 4;

/// How far a target can be.
const FARTHEST: u32 = 3;

/// The first kubelet version an API server accepts three minor versions later.
const THREE_BEHIND_SINCE: u32 = 25;

/// Something that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// What.
    pub read: UpgradeRead,
    /// Why.
    pub why: GapWhy,
    /// The plural of what was asked for, when `read` has several lists.
    plural: Option<&'static str>,
}

impl Missing {
    /// `read` gave nothing, for the reason `why`.
    pub fn of(read: UpgradeRead, why: GapWhy) -> Self {
        Missing {
            read,
            why,
            plural: None,
        }
    }
}

/// What the cluster said. What does not depend on the target is already worked out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reading {
    /// The version of the API server, and how it writes it.
    version: Option<(Minor, String)>,
    nodes: Option<Vec<NodeFact>>,
    served: Option<Served>,
    /// Who wrote objects with a version that leaves.
    traces: Vec<(&'static Removal, Findings)>,
    drain: DrainCheck,
    webhooks: WebhooksCheck,
    releases: Option<Vec<ReleaseFact>>,
    /// What was not read.
    pub missing: Vec<Missing>,
}

impl Reading {
    /// The releases whose manifests can be read, [`MAX_MANIFESTS`] at most.
    pub fn releases(&self) -> Vec<ReleaseFact> {
        let releases = self.releases.as_deref().unwrap_or_default();
        releases.iter().take(MAX_MANIFESTS).cloned().collect()
    }
}

/// The removed APIs the manifest of one release names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    release: ReleaseFact,
    /// `None`: it could not be read.
    named: Option<Vec<&'static Removal>>,
}

/// Reads the manifest of each release: one `GET` of one Secret, of which only the `apiVersion`
/// and the `kind` of the objects are kept.
pub async fn read_manifests(
    transport: &dyn ApiTransport,
    releases: Vec<ReleaseFact>,
) -> Vec<Manifest> {
    futures_util::stream::iter(releases)
        .map(|release| async move {
            let key = kd_api::helm::release_key(&release.namespace, &release.name);
            let named = crate::helm::read_apis(transport, &key, release.revision)
                .await
                .ok()
                .map(|named| {
                    named
                        .iter()
                        // Whatever the target: the answer keeps the ones that leave before it.
                        .filter_map(|(api, kind)| removal_of(api, kind, Minor(u32::MAX)))
                        .collect()
                });
            Manifest { release, named }
        })
        .buffered(MANIFESTS_AT_ONCE)
        .collect()
        .await
}

/// What is known, for [`answer`].
#[derive(Debug, Clone, Copy)]
pub struct Known<'a> {
    /// What the cluster said.
    pub reading: &'a Reading,
    /// The calls to the deprecated APIs, once read.
    pub calls: Option<&'a Calls>,
    /// They are being read.
    pub reading_calls: bool,
    /// The manifests of the Helm releases, once the user asked for them, and when.
    pub manifests: Option<(&'a [Manifest], UnixMillis)>,
    /// They are being read.
    pub reading_manifests: bool,
}

/// What stands between the cluster and `asked`, else the version after its own. `None`: the
/// version of the API server is not known, and everything depends on it.
pub fn answer(known: Known<'_>, asked: Option<Minor>) -> Option<UpgradeAnswer> {
    let reading = known.reading;
    let (current, version) = reading.version.clone()?;
    let targets: Vec<Minor> = (current.next().0..=last_target(current).0)
        .map(Minor)
        .collect();
    let target = asked
        .filter(|asked| targets.contains(asked))
        .unwrap_or(current.next());
    Some(UpgradeAnswer {
        current,
        version,
        target,
        targets,
        known_until: KNOWN_UNTIL,
        versions: versions(reading.nodes.as_deref(), target),
        apis: apis(known, current, target),
        drain: reading.drain.clone(),
        webhooks: reading.webhooks.clone(),
        releases: releases(known, current, target),
    })
}

/// The last version offered: a few ahead, but not past what the table knows. The next one
/// always is.
fn last_target(current: Minor) -> Minor {
    Minor(
        current
            .0
            .saturating_add(FARTHEST)
            .min(KNOWN_UNTIL.0.max(current.next().0)),
    )
}

/// The oldest kubelet an API server of `target` accepts.
fn oldest_kubelet(target: Minor) -> Minor {
    let three = target.0.saturating_sub(3);
    if three >= THREE_BEHIND_SINCE {
        Minor(three)
    } else {
        Minor(target.0.saturating_sub(2))
    }
}

fn versions(nodes: Option<&[NodeFact]>, target: Minor) -> VersionsCheck {
    let oldest = oldest_kubelet(target);
    let mut by_version: BTreeMap<Option<Minor>, Vec<&NodeFact>> = BTreeMap::new();
    for node in nodes.unwrap_or_default() {
        by_version.entry(node.kubelet).or_default().push(node);
    }
    let mut kubelets = Vec::new();
    let mut rows = Vec::new();
    for (version, nodes) in by_version {
        let what = match version {
            Some(minor) => {
                let accepted = minor >= oldest && minor <= target;
                kubelets.push(Kubelets {
                    minor,
                    nodes: nodes.len(),
                    accepted,
                });
                if accepted {
                    continue;
                }
                if minor < oldest {
                    FindingWhat::KubeletsTooOld { minor, oldest }
                } else {
                    FindingWhat::KubeletsTooNew { minor }
                }
            }
            None => FindingWhat::KubeletsUnknown,
        };
        rows.push(Finding {
            sure: version.is_some(),
            kind: "Node".to_string(),
            about: objects(nodes.into_iter().map(|node| ObjectKey {
                kind: engine_kind("", "nodes"),
                namespace: None,
                name: node.name.clone(),
            })),
            nodes: Vec::new(),
            what,
        });
    }
    VersionsCheck {
        oldest,
        kubelets: nodes.map(|_| kubelets),
        findings: findings(rows),
    }
}

fn apis(known: Known<'_>, current: Minor, target: Minor) -> ApisCheck {
    let reading = known.reading;
    let apis = leaving(current, target)
        .map(|removal| {
            let served = reading
                .served
                .as_ref()
                .is_some_and(|served| served.holds(removal));
            let mut rows: Vec<Finding> = reading
                .traces
                .iter()
                .filter(|(own, _)| *own == removal)
                .flat_map(|(_, found)| found.rows.iter().cloned())
                .collect();
            // The app lists by itself what nothing replaces: it would count its own calls.
            let called = known.calls.is_some_and(|calls| calls.has(removal));
            if called && removal.instead.is_some() {
                rows.push(Finding {
                    sure: true,
                    kind: String::new(),
                    about: ObjectList::default(),
                    nodes: Vec::new(),
                    what: FindingWhat::Called,
                });
            }
            ApiCheck {
                api: removal.api(),
                served,
                findings: findings(rows),
            }
        })
        .collect();
    ApisCheck {
        known: reading.served.is_some(),
        apis,
        reading_calls: known.reading_calls,
    }
}

fn releases(known: Known<'_>, current: Minor, target: Minor) -> ReleasesCheck {
    let read = known.manifests.map(|(manifests, at)| {
        let mut named: BTreeMap<(u32, String), (&'static Removal, Vec<Finding>)> = BTreeMap::new();
        for manifest in manifests {
            for removal in manifest.named.iter().flatten() {
                if removal.removed_in > target.0 {
                    continue;
                }
                let key = (
                    removal.removed_in,
                    format!("{} {}", removal.api_version(), removal.kind),
                );
                let release = &manifest.release;
                let own = named.entry(key).or_insert_with(|| (removal, Vec::new()));
                own.1.push(Finding {
                    sure: true,
                    kind: String::new(),
                    about: objects([kd_api::helm::release_key(&release.namespace, &release.name)]),
                    nodes: Vec::new(),
                    what: FindingWhat::InManifest {
                        revision: release.revision,
                    },
                });
            }
        }
        let failed = manifests.iter().filter(|own| own.named.is_none()).count();
        ManifestsRead {
            at,
            count: manifests.len() - failed,
            failed,
            apis: named
                .into_values()
                .map(|(removal, rows)| ManifestApi {
                    api: removal.api(),
                    gone: removal.removed_in <= current.0,
                    findings: findings(rows),
                })
                .collect(),
        }
    });
    ReleasesCheck {
        total: known.reading.releases.as_ref().map(Vec::len),
        reading: known.reading_manifests,
        read,
    }
}

/// `rows`, the sure ones first, cut and counted.
fn findings(mut rows: Vec<Finding>) -> Findings {
    let sure = rows.iter().filter(|row| row.sure).count();
    let to_check = rows.len() - sure;
    rows.sort_by_key(|row| !row.sure);
    rows.truncate(UPGRADE_MAX_FINDINGS);
    Findings {
        sure,
        to_check,
        rows,
    }
}

/// `keys` by namespace and name, cut and counted.
fn objects(keys: impl IntoIterator<Item = ObjectKey>) -> ObjectList {
    let mut objects: Vec<ObjectKey> = keys.into_iter().collect();
    objects.sort_by(|a, b| (&a.namespace, &a.name).cmp(&(&b.namespace, &b.name)));
    let total = objects.len();
    objects.truncate(UPGRADE_MAX_OBJECTS);
    ObjectList { total, objects }
}

/// `missing` for the page: a refusal has the command that says the same, for `context`, and
/// the account when it is known.
pub fn gap(missing: &Missing, context: &str, user: Option<&str>) -> UpgradeGap {
    let refused = missing.why == GapWhy::Forbidden;
    let command = right_of(missing)
        .filter(|_| refused)
        .and_then(|(verb, resource)| {
            let check = CanICheck {
                verb: verb.to_string(),
                resource: resource.to_string(),
                namespace: None,
            };
            let command = check.command_line(Some(context))?;
            // A URL of the API server is in no namespace.
            Some(if resource.starts_with('/') {
                command.replacen(" --all-namespaces", "", 1)
            } else {
                command
            })
        });
    UpgradeGap {
        read: missing.read.clone(),
        why: missing.why,
        command,
        user: user.filter(|_| refused).map(str::to_string),
    }
}

/// The right a read needs.
fn right_of(missing: &Missing) -> Option<(&'static str, String)> {
    let plural = |usual| missing.plural.unwrap_or(usual);
    let resource = match &missing.read {
        UpgradeRead::Version | UpgradeRead::Served => return None,
        UpgradeRead::Calls => return Some(("get", METRICS.to_string())),
        UpgradeRead::Nodes => "nodes".to_string(),
        UpgradeRead::Objects { kind } => {
            let removal = table::REMOVALS.iter().rev().find(|own| own.kind == *kind)?;
            let group = removal.instead.map_or(removal.group, |(group, _, _)| group);
            format!("{}.{group}", removal.plural)
        }
        UpgradeRead::Pods => "pods".to_string(),
        UpgradeRead::Budgets => "poddisruptionbudgets.policy".to_string(),
        UpgradeRead::Workloads => format!("{}.apps", plural("deployments")),
        UpgradeRead::Volumes => "persistentvolumes".to_string(),
        UpgradeRead::Webhooks => format!(
            "{}.admissionregistration.k8s.io",
            plural("validatingwebhookconfigurations")
        ),
        UpgradeRead::WebhookServices => "endpointslices.discovery.k8s.io".to_string(),
        UpgradeRead::Releases => "secrets".to_string(),
    };
    Some(("list", resource))
}

#[cfg(test)]
mod tests;
