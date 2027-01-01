//! The reads: when the page or the tab opens, when the user asks again, and never by
//! themselves.
//!
//! - **The columns first** ([`read_lists`]): a page of whole reports would be hundreds of MiB.
//!   The limits are those of `crate::upgrade`: 20 000 reports and 60 s for a list. Past that
//!   the list is not whole: nothing of it is shown, and the page says to pick a namespace.
//! - **One whole report at a time** ([`read_image`], [`read_rules`]), of [`MAX_REPORT_BYTES`]
//!   at most. The callers bound how many.
//! - **One refusal is one part less.** The others go on.

use std::sync::Arc;

use futures_util::StreamExt;
use futures_util::stream;
use kd_api::UnixMillis;
use kd_api::resources::KindList;
use kd_api::scans::{
    FlawCounts, POLICY_KINDS, ScanGap, ScanRead, ScanTools, TRIVY_CHECKS, TRIVY_GROUP, TRIVY_IMAGES,
};
use kd_api::upgrade::GapWhy;

use super::wire::{About, ImageReport, RuleReport, read_table};
use crate::identity::CanICheck;
use crate::live::ApiTransport;
use crate::overview::probe::percent_encode;
use crate::upgrade::{Form, one, pages};

/// The most bytes of one whole report. etcd keeps 1.5 MiB of an object by default.
pub const MAX_REPORT_BYTES: usize = 8 * 1024 * 1024;

/// The lists read at the same time, when namespaces are picked.
const LISTS_AT_ONCE: usize = 4;

/// A kind of reports the cluster serves.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReportKind {
    /// What its reports are about.
    pub read: ScanRead,
    /// Its API group.
    pub group: String,
    /// The version the cluster prefers.
    pub version: String,
    /// Its name in the addresses.
    pub plural: String,
    /// Its objects live in a namespace.
    pub namespaced: bool,
}

impl ReportKind {
    fn list(&self, namespace: Option<&str>) -> String {
        let root = format!("/apis/{}/{}", self.group, self.version);
        match namespace {
            Some(namespace) => format!(
                "{root}/namespaces/{}/{}",
                percent_encode(namespace),
                self.plural
            ),
            None => format!("{root}/{}", self.plural),
        }
    }
}

/// The kinds of reports the cluster serves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReportKinds(Vec<Arc<ReportKind>>);

impl ReportKinds {
    /// Those of what discovery found.
    pub fn of(kinds: &KindList) -> ReportKinds {
        let served = |read: ScanRead, group: &str, plural: &str| {
            let kind = kinds
                .kinds
                .iter()
                .find(|kind| kind.group == group && kind.plural == plural)?;
            Some(Arc::new(ReportKind {
                read,
                group: kind.group.clone(),
                version: kind.version.clone(),
                plural: kind.plural.clone(),
                namespaced: kind.namespaced,
            }))
        };
        let trivy = [
            served(ScanRead::Images, TRIVY_GROUP, TRIVY_IMAGES),
            served(ScanRead::Checks, TRIVY_GROUP, TRIVY_CHECKS),
        ];
        let policies = POLICY_KINDS.iter().flat_map(|(group, own, whole)| {
            [own, whole].map(|plural| served(ScanRead::Policies, group, plural))
        });
        ReportKinds(trivy.into_iter().chain(policies).flatten().collect())
    }

    /// Those of the images only.
    #[must_use]
    pub fn about_images(mut self) -> ReportKinds {
        self.0.retain(|kind| kind.read == ScanRead::Images);
        self
    }

    /// Those about rules only.
    #[must_use]
    pub fn about_rules(mut self) -> ReportKinds {
        self.0.retain(|kind| kind.read != ScanRead::Images);
        self
    }

    /// The tools they come from.
    pub fn tools(&self) -> ScanTools {
        let has = |read: ScanRead| self.0.iter().any(|kind| kind.read == read);
        ScanTools {
            images: has(ScanRead::Images),
            checks: has(ScanRead::Checks),
            policies: has(ScanRead::Policies),
        }
    }
}

/// Where a report is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReportRef {
    /// Its kind.
    pub kind: Arc<ReportKind>,
    /// Its namespace.
    pub namespace: Option<String>,
    /// Its name.
    pub name: String,
}

impl ReportRef {
    fn path(&self) -> String {
        let list = self.kind.list(self.namespace.as_deref());
        format!("{list}/{}", percent_encode(&self.name))
    }
}

/// The columns of a `VulnerabilityReport`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageHead {
    /// Where the whole report is.
    pub at: ReportRef,
    /// The kind and the name of what it belongs to.
    pub owner: (String, String),
    /// The container.
    pub container: String,
    /// The repository of the image, without its registry.
    pub repository: String,
    /// Its tag, empty for an image by digest.
    pub tag: String,
    /// The flaws.
    pub counts: FlawCounts,
    /// When it was written.
    pub written_at: Option<UnixMillis>,
}

/// The columns of a report about rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleHead {
    /// Where the whole report is.
    pub at: ReportRef,
    /// The object it is about. `None`: it is about several.
    pub about: Option<About>,
    /// The rules that are broken: the worst first, by the order of this value.
    pub weight: FlawCounts,
    /// When it was written.
    pub written_at: Option<UnixMillis>,
}

/// Something that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// The kind of reports.
    pub kind: Arc<ReportKind>,
    /// The namespace, when only one was asked for.
    pub namespace: Option<String>,
    /// Why.
    pub why: GapWhy,
}

/// Every report, by its columns.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lists {
    /// The flaws of the images.
    pub images: Vec<ImageHead>,
    /// The rules, the reports where all are respected included.
    pub rules: Vec<RuleHead>,
    /// The lists that could not be read.
    pub missing: Vec<Missing>,
    /// One of the lists could be, empty or not.
    pub answered: bool,
}

/// The reports of one list.
enum Listed {
    Images(Vec<ImageHead>),
    Rules(Vec<RuleHead>),
}

/// The reports of `kinds` in `namespaces`, or in all of them when none is given. The reports of
/// the whole cluster are read only then: they are about objects of no namespace.
pub async fn read_lists(
    transport: &dyn ApiTransport,
    kinds: &ReportKinds,
    namespaces: &[String],
) -> Lists {
    let mut asked: Vec<(Arc<ReportKind>, Option<String>)> = Vec::new();
    for kind in &kinds.0 {
        if namespaces.is_empty() {
            asked.push((kind.clone(), None));
        } else if kind.namespaced {
            asked.extend(
                namespaces
                    .iter()
                    .map(|namespace| (kind.clone(), Some(namespace.clone()))),
            );
        }
    }
    let answers: Vec<_> = stream::iter(asked)
        .map(|(kind, namespace)| async move {
            let listed = read_list(transport, &kind, namespace.as_deref()).await;
            (kind, namespace, listed)
        })
        .buffered(LISTS_AT_ONCE)
        .collect()
        .await;
    let mut lists = Lists::default();
    for (kind, namespace, listed) in answers {
        lists.answered |= listed.is_ok();
        match listed {
            Ok(Listed::Images(heads)) => lists.images.extend(heads),
            Ok(Listed::Rules(heads)) => lists.rules.extend(heads),
            Err(why) => lists.missing.push(Missing {
                kind,
                namespace,
                why,
            }),
        }
    }
    lists
}

async fn read_list(
    transport: &dyn ApiTransport,
    kind: &Arc<ReportKind>,
    namespace: Option<&str>,
) -> Result<Listed, GapWhy> {
    let path = kind.list(namespace);
    let at = |namespace: Option<String>, name: String| ReportRef {
        kind: kind.clone(),
        namespace,
        name,
    };
    match kind.read {
        ScanRead::Images => {
            let read = |body: &[u8]| {
                let needs = ["Repository", "Tag", "Critical", "High", "Medium", "Low"];
                read_table(body, &needs, |row| {
                    let owner = row.meta.owner()?;
                    Some(ImageHead {
                        owner,
                        container: row.meta.container(),
                        repository: row.text("Repository"),
                        tag: row.text("Tag"),
                        counts: row.counts(),
                        written_at: row.meta.written_at(),
                        at: at(row.meta.namespace, row.meta.name),
                    })
                })
            };
            pages(transport, &path, "", Form::Table, read, |head| head)
                .await
                .map(Listed::Images)
        }
        ScanRead::Checks => {
            let read = |body: &[u8]| {
                let needs = ["Critical", "High", "Medium", "Low"];
                read_table(body, &needs, |row| {
                    let (kind, name) = row.meta.owner()?;
                    Some(RuleHead {
                        about: Some(About {
                            group: None,
                            kind,
                            namespace: row.meta.namespace.clone(),
                            name,
                        }),
                        weight: row.counts(),
                        written_at: row.meta.written_at(),
                        at: at(row.meta.namespace, row.meta.name),
                    })
                })
            };
            pages(transport, &path, "", Form::Table, read, |head| head)
                .await
                .map(Listed::Rules)
        }
        ScanRead::Policies => {
            let read = |body: &[u8]| {
                read_table(body, &["Fail", "Warn", "Error"], |row| {
                    // Not severities, which the columns do not say: what fails goes first.
                    let weight = FlawCounts {
                        critical: row.count("Fail"),
                        high: row.count("Warn"),
                        medium: row.count("Error"),
                        ..FlawCounts::default()
                    };
                    let (kind, name) = (row.text("Kind"), row.about());
                    let about = (!name.is_empty())
                        .then_some((kind, name))
                        .or_else(|| row.meta.owner())
                        .map(|(kind, name)| About {
                            group: None,
                            kind,
                            namespace: row.meta.namespace.clone(),
                            name,
                        });
                    Some(RuleHead {
                        about,
                        weight,
                        written_at: row.meta.written_at(),
                        at: at(row.meta.namespace, row.meta.name),
                    })
                })
            };
            pages(transport, &path, "", Form::Table, read, |head| head)
                .await
                .map(Listed::Rules)
        }
    }
}

/// The whole report of an image.
pub async fn read_image(
    transport: &dyn ApiTransport,
    at: &ReportRef,
) -> Result<ImageReport, GapWhy> {
    one(transport, &at.path(), MAX_REPORT_BYTES, ImageReport::read).await
}

/// The whole report about the rules of an object.
pub async fn read_rules(
    transport: &dyn ApiTransport,
    at: &ReportRef,
) -> Result<RuleReport, GapWhy> {
    let read = match at.kind.read {
        ScanRead::Checks => RuleReport::read_checks,
        ScanRead::Images | ScanRead::Policies => RuleReport::read_policies,
    };
    one(transport, &at.path(), MAX_REPORT_BYTES, read).await
}

/// `missing` for the page: a refusal has the command that says the same, for `context`, and the
/// account when it is known.
pub fn gap(missing: &Missing, context: &str, user: Option<&str>) -> ScanGap {
    let refused = missing.why == GapWhy::Forbidden;
    let check = CanICheck {
        verb: "list".to_string(),
        resource: format!("{}.{}", missing.kind.plural, missing.kind.group),
        namespace: missing.namespace.clone(),
    };
    ScanGap {
        read: missing.kind.read,
        why: missing.why,
        namespace: missing.namespace.clone(),
        command: refused.then(|| check.command_line(Some(context))).flatten(),
        user: user.filter(|_| refused).map(str::to_string),
    }
}
