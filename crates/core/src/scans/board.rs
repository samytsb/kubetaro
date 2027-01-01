//! The page: the reports brought to what runs ([`Board`]), with what the whole reports read so
//! far say ([`Wholes`]). Pure.
//!
//! A board is worked out when the lists are read, not at every change of a Pod: its rows do not
//! move under the pointer.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use kd_api::UnixMillis;
use kd_api::resources::KindList;
use kd_api::scans::{
    ImageFixes, ImageScan, RuleObject, RuleScan, RuleSource, SCAN_OLD_MS, SCANS_MAX_OBJECTS,
    SCANS_MAX_ROWS, ScanDoubt, ScanProgress, ScanRead, ScanRun, ScansLost, ScansReport,
};
use kd_api::upgrade::GapWhy;

use super::image::{ImageName, named};
use super::read::{ImageHead, Lists, ReportRef, RuleHead};
use super::runs::{Named, Place, Runs, cron_of, key_of};
use super::wire::{RuleReport, RuleResult, RuleSkip};
use crate::model::State;

/// The whole reports read so far, or why they were not.
#[derive(Debug, Clone, Default)]
pub struct Wholes {
    /// Those of the images.
    pub images: HashMap<ReportRef, Result<ImageFixes, GapWhy>>,
    /// Those about rules.
    pub rules: HashMap<ReportRef, Result<RuleReport, GapWhy>>,
}

impl Wholes {
    /// Keeps the reports that are the same in `new` as in `old`, the lists they were read
    /// after: they say the same. A failure is not kept.
    pub fn keep_unchanged(&mut self, old: &Lists, new: &Lists) {
        type Dates<'a> = HashMap<&'a ReportRef, UnixMillis>;
        fn dates(lists: &Lists) -> Dates<'_> {
            let images = lists.images.iter().map(|head| (&head.at, head.written_at));
            let rules = lists.rules.iter().map(|head| (&head.at, head.written_at));
            images
                .chain(rules)
                .filter_map(|(at, written_at)| Some((at, written_at?)))
                .collect()
        }
        let (old, new) = (dates(old), dates(new));
        let same = |at: &ReportRef| old.contains_key(at) && old.get(at) == new.get(at);
        self.images.retain(|at, read| read.is_ok() && same(at));
        self.rules.retain(|at, read| read.is_ok() && same(at));
    }
}

/// An image that runs, before its whole report.
#[derive(Debug, Clone)]
struct ImageRow {
    scan: ImageScan,
    /// Its report.
    at: Option<ReportRef>,
}

/// The page, but for what the whole reports say.
#[derive(Debug, Clone, Default)]
pub struct Board {
    /// The worst first.
    images: Vec<ImageRow>,
    /// The reports where a rule is broken, the worst first.
    rules: Vec<RuleHead>,
    /// Some of those where all are respected, the kinds and the namespaces in turn.
    clean: Vec<ReportRef>,
    runs: Runs,
    idle: u32,
}

/// The most reports without a broken rule kept: a few say which rules were checked.
const MAX_CLEAN: usize = 200;

/// A broken rule of a whole report, brought to what runs.
pub(crate) struct Found<'a> {
    pub(crate) result: &'a RuleResult,
    /// The workload of its object, or the object.
    pub(crate) top: Named,
    /// The group of the object, when it is what the report is about.
    pub(crate) group: Option<&'a str>,
}

/// The whole reports `failed` for these reasons. `None`: none did.
fn lost<'a>(failed: impl Iterator<Item = &'a GapWhy>) -> Option<ScansLost> {
    let mut failed = failed.copied();
    let why = failed.next()?;
    Some(ScansLost {
        count: number(failed.count().saturating_add(1)),
        why,
    })
}

fn number(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The kind and the name of what the reports of a container belong to, in a namespace.
type Slot<'a> = (&'a str, &'a str, &'a str, &'a str);

/// The reports of the images by what they belong to, the newest of each.
pub(super) struct Slots<'a>(HashMap<Slot<'a>, &'a ImageHead>);

impl<'a> Slots<'a> {
    pub(super) fn of(heads: impl IntoIterator<Item = &'a ImageHead>) -> Self {
        let mut slots: HashMap<Slot<'a>, &'a ImageHead> = HashMap::new();
        for head in heads {
            let slot = (
                head.at.namespace.as_deref().unwrap_or_default(),
                head.owner.0.as_str(),
                head.owner.1.as_str(),
                head.container.as_str(),
            );
            let known = slots.entry(slot).or_insert(head);
            if head.written_at > known.written_at {
                *known = head;
            }
        }
        Slots(slots)
    }

    /// The report of a container, and the workload it runs for: a Job that a CronJob made has
    /// none of its own, its CronJob has it.
    pub(super) fn report_of(&self, place: &Place) -> (Option<&'a ImageHead>, Named) {
        let find = |kind: &str, name: &str| {
            let slot = (
                place.namespace.as_str(),
                kind,
                name,
                place.container.as_str(),
            );
            self.0.get(&slot).copied()
        };
        let (kind, name) = &place.owner;
        if let Some(head) = find(kind, name).or_else(|| find(&place.workload.0, &place.workload.1))
        {
            return (Some(head), place.workload.clone());
        }
        if kind == "Job"
            && let Some(cron) = cron_of(name)
            && let Some(head) = find("CronJob", cron)
        {
            return (Some(head), ("CronJob".to_string(), cron.to_string()));
        }
        (None, place.workload.clone())
    }
}

/// An image being gathered.
struct Gathered<'a> {
    /// As the Pods write it.
    image: String,
    /// The containers by namespace, kind and name of the workload.
    runs: BTreeMap<(String, Named), BTreeSet<String>>,
    head: Option<&'a ImageHead>,
    /// A container has a report, and it is about another image.
    changed: Option<&'a ImageHead>,
}

impl<'a> Gathered<'a> {
    fn new(image: &str) -> Self {
        Gathered {
            image: image.to_string(),
            runs: BTreeMap::new(),
            head: None,
            changed: None,
        }
    }

    fn add_run(&mut self, namespace: &str, workload: &Named, container: &str) {
        self.runs
            .entry((namespace.to_string(), workload.clone()))
            .or_default()
            .insert(container.to_string());
    }

    fn take(&mut self, head: &'a ImageHead) {
        let own = self.head.get_or_insert(head);
        if head.written_at > own.written_at {
            *own = head;
        }
    }

    fn row(self, kinds: &KindList) -> ImageRow {
        let workloads = number(self.runs.len());
        let runs = self
            .runs
            .into_iter()
            .take(SCANS_MAX_OBJECTS)
            .map(|((namespace, (kind, name)), containers)| ScanRun {
                key: key_of(kinds, None, &kind, Some(&namespace), &name),
                kind,
                namespace,
                name,
                containers: containers.into_iter().collect(),
            })
            .collect();
        let changed = self.changed.filter(|_| self.head.is_none());
        ImageRow {
            at: self.head.map(|head| head.at.clone()),
            scan: ImageScan {
                image: self.image,
                runs,
                workloads,
                counts: self.head.map(|head| head.counts),
                scanned_at: self.head.or(changed).and_then(|head| head.written_at),
                doubt: changed.map(|_| ScanDoubt::ImageChanged),
                fixes: None,
                unreadable: None,
            },
        }
    }
}

/// The order of the images: the worst first, those without numbers last.
fn worst(row: &ImageRow) -> (bool, impl Ord + use<>, bool, String) {
    let scan = &row.scan;
    (
        scan.counts.is_none(),
        scan.counts.unwrap_or_default().rank(),
        scan.doubt.is_none(),
        scan.image.clone(),
    )
}

/// Whether what was written at `at` is too old to speak of now.
pub(super) fn is_old(at: Option<UnixMillis>, now: UnixMillis) -> bool {
    at.is_some_and(|at| now.saturating_sub(at) > SCAN_OLD_MS)
}

impl Board {
    /// The reports of `lists` brought to what runs in `namespaces` (all of them when empty).
    pub fn new(lists: &Lists, state: &State, kinds: &KindList, namespaces: &[String]) -> Board {
        let mut board = Board {
            runs: Runs::of(state, namespaces),
            ..Board::default()
        };
        // The lists may be those of every namespace.
        let here = |at: &ReportRef| {
            namespaces.is_empty()
                || at
                    .namespace
                    .as_ref()
                    .is_some_and(|own| namespaces.contains(own))
        };
        let images: Vec<&ImageHead> = lists.images.iter().filter(|head| here(&head.at)).collect();
        board.place_images(&images, kinds);
        board.place_rules(lists.rules.iter().filter(|head| here(&head.at)));
        board.place_clean(lists.rules.iter().filter(|head| here(&head.at)));
        board
    }

    /// The reports of the policies where nothing is broken: one of each kind first, then of
    /// other namespaces, since a rule is about some kinds or some namespaces.
    fn place_clean<'a>(&mut self, heads: impl Iterator<Item = &'a RuleHead>) {
        let mut turns: HashMap<(&str, Option<&str>), usize> = HashMap::new();
        let mut namespaces: HashMap<&str, usize> = HashMap::new();
        let mut found: Vec<(usize, &ReportRef)> = Vec::new();
        for head in
            heads.filter(|head| head.weight.total() == 0 && head.at.kind.read == ScanRead::Policies)
        {
            let kind = head.about.as_ref().map_or("", |about| about.kind.as_str());
            let turn = turns
                .entry((kind, head.at.namespace.as_deref()))
                .or_insert_with(|| {
                    let seen = namespaces.entry(kind).or_default();
                    *seen += 1;
                    // The next ones of this namespace wait for those of the others.
                    *seen
                });
            found.push((*turn, &head.at));
            *turn = turn.saturating_add(1_000);
        }
        found.sort();
        found.truncate(MAX_CLEAN);
        self.clean = found.into_iter().map(|(_, at)| at.clone()).collect();
    }

    /// The next whole reports without a broken rule to read, `most` of them: they say which
    /// rules were checked.
    pub fn clean_to_read(&self, wholes: &Wholes, most: usize) -> Vec<ReportRef> {
        self.clean
            .iter()
            .filter(|at| !wholes.rules.contains_key(at))
            .take(most)
            .cloned()
            .collect()
    }

    /// The policies the whole reports of the page speak of, broken or not, with their engine
    /// and the namespace of the report.
    pub(crate) fn checked<'a>(
        &'a self,
        wholes: &'a Wholes,
    ) -> impl Iterator<Item = (Option<&'a str>, &'a (String, String))> {
        self.read(wholes).flat_map(|(at, report)| {
            let namespace = at.namespace.as_deref();
            report.checked.iter().map(move |own| (namespace, own))
        })
    }

    /// What the engines left out of what runs, each with its workload.
    pub(crate) fn skipped<'a>(
        &'a self,
        wholes: &'a Wholes,
    ) -> impl Iterator<Item = (Named, &'a RuleSkip)> {
        self.read(wholes)
            .flat_map(|(_, report)| &report.skipped)
            .filter_map(|skip| {
                let about = &skip.about;
                let top = self.top(about.namespace.as_deref(), &about.kind, &about.name)?;
                Some((top, skip))
            })
    }

    /// The whole reports of the page that were read, with a broken rule or without.
    fn read<'a>(
        &'a self,
        wholes: &'a Wholes,
    ) -> impl Iterator<Item = (&'a ReportRef, &'a RuleReport)> {
        let broken = self.rules.iter().map(|head| &head.at);
        broken
            .chain(&self.clean)
            .filter_map(|at| Some((at, wholes.rules.get(at)?.as_ref().ok()?)))
    }

    /// The workload of an object, or itself. `None`: it does not run any more.
    pub(crate) fn top(&self, namespace: Option<&str>, kind: &str, name: &str) -> Option<Named> {
        self.runs.top(namespace, kind, name)
    }

    /// The workloads of `namespace` that have a Pod, some more than once.
    pub(crate) fn workloads(&self, namespace: &str) -> impl Iterator<Item = &Named> {
        self.runs.workloads(namespace)
    }

    /// What the whole reports say of what runs.
    pub(crate) fn found<'a>(&'a self, wholes: &'a Wholes) -> impl Iterator<Item = Found<'a>> + 'a {
        self.rules
            .iter()
            .filter_map(|head| wholes.rules.get(&head.at)?.as_ref().ok())
            .flat_map(|report| &report.results)
            .filter_map(|result| {
                let about = &result.about;
                let top = self
                    .runs
                    .top(about.namespace.as_deref(), &about.kind, &about.name)?;
                // The group is the one of the object of the report, not of its workload.
                let group = about.group.as_deref().filter(|_| top.0 == about.kind);
                Some(Found { result, top, group })
            })
    }

    fn place_images(&mut self, heads: &[&ImageHead], kinds: &KindList) {
        let slots = Slots::of(heads.iter().copied());
        let mut used: HashSet<&ReportRef> = HashSet::new();
        let mut found: BTreeMap<ImageName, Gathered<'_>> = BTreeMap::new();
        for place in &self.runs.places {
            let name = ImageName::parse(&place.image);
            let (head, workload) = slots.report_of(place);
            let gathered = found
                .entry(name.clone())
                .or_insert_with(|| Gathered::new(&place.image));
            gathered.add_run(&place.namespace, &workload, &place.container);
            if let Some(head) = head {
                used.insert(&head.at);
                if name.is(&head.repository, &head.tag) {
                    gathered.take(head);
                } else {
                    gathered.changed = Some(head);
                }
            }
        }
        // The reports no Pod answers for: a CronJob between two runs, or Pods the app does not
        // follow. The others are about what does not run.
        let mut idle = 0u32;
        for head in heads.iter().filter(|head| !used.contains(&head.at)) {
            let namespace = head.at.namespace.as_deref().unwrap_or_default();
            if self.runs.knows(namespace) && head.owner.0 != "CronJob" {
                idle = idle.saturating_add(1);
                continue;
            }
            let image = named(&head.repository, &head.tag);
            let gathered = found
                .entry(ImageName::parse(&image))
                .or_insert_with(|| Gathered::new(&image));
            gathered.add_run(namespace, &head.owner, &head.container);
            gathered.take(head);
        }
        self.idle = self.idle.saturating_add(idle);
        self.images = found
            .into_values()
            .map(|gathered| gathered.row(kinds))
            .collect();
        self.images.sort_by_key(worst);
    }

    fn place_rules<'a>(&mut self, heads: impl Iterator<Item = &'a RuleHead>) {
        for head in heads.filter(|head| head.weight.total() > 0) {
            let runs = head.about.as_ref().is_none_or(|about| {
                self.runs
                    .top(about.namespace.as_deref(), &about.kind, &about.name)
                    .is_some()
            });
            if runs {
                self.rules.push(head.clone());
            } else {
                self.idle = self.idle.saturating_add(1);
            }
        }
        self.rules
            .sort_by(|a, b| (a.weight.rank(), &a.at).cmp(&(b.weight.rank(), &b.at)));
    }

    /// The next whole reports of images to read, `most` of them: the worst first, among those
    /// with a critical or a high flaw.
    pub fn images_to_read(&self, wholes: &Wholes, most: usize) -> Vec<ReportRef> {
        self.serious()
            .filter(|at| !wholes.images.contains_key(at))
            .take(most)
            .cloned()
            .collect()
    }

    /// The next whole reports about rules to read, `most` of the policies and `most` of the
    /// checks of Trivy: what breaks the most rules first.
    pub fn rules_to_read(&self, wholes: &Wholes, most: usize) -> Vec<ReportRef> {
        [ScanRead::Policies, ScanRead::Checks]
            .into_iter()
            .flat_map(|read| {
                self.rules
                    .iter()
                    .map(|head| &head.at)
                    .filter(move |at| at.kind.read == read && !wholes.rules.contains_key(at))
                    .take(most)
            })
            .cloned()
            .collect()
    }

    /// The report of an image of the page.
    pub fn report_of(&self, image: &str) -> Option<&ReportRef> {
        self.images
            .iter()
            .find(|row| row.scan.image == image)?
            .at
            .as_ref()
    }

    /// The reports of the images with a critical or a high flaw.
    fn serious(&self) -> impl Iterator<Item = &ReportRef> {
        self.images
            .iter()
            .filter(|row| row.scan.counts.is_some_and(|counts| counts.serious() > 0))
            .filter_map(|row| row.at.as_ref())
    }

    /// The page, with what the whole reports say. What is being read, the tools and the gaps
    /// are for the caller.
    pub fn answer(&self, wholes: &Wholes, kinds: &KindList, now: UnixMillis) -> ScansReport {
        let images = self
            .images
            .iter()
            .take(SCANS_MAX_ROWS)
            .map(|row| {
                let mut scan = row.scan.clone();
                if scan.doubt.is_none() && is_old(scan.scanned_at, now) {
                    scan.doubt = Some(ScanDoubt::Old);
                }
                match row.at.as_ref().and_then(|at| wholes.images.get(at)) {
                    Some(Ok(fixes)) => {
                        // The report may have been written again since the list.
                        scan.counts = Some(fixes.counts);
                        scan.fixes = Some(fixes.clone());
                    }
                    Some(Err(why)) => scan.unreadable = Some(*why),
                    None => {}
                }
                scan
            })
            .collect();
        let read = |known: usize, total: usize| ScanProgress {
            read: number(known),
            total: number(total),
        };
        let rules = || self.rules.iter().map(|head| &head.at);
        ScansReport {
            images,
            images_total: number(self.images.len()),
            images_read: read(
                self.serious()
                    .filter(|at| wholes.images.contains_key(at))
                    .count(),
                self.serious().count(),
            ),
            rules: self.rules_of(wholes, kinds),
            rules_read: read(
                rules().filter(|at| wholes.rules.contains_key(at)).count(),
                rules().count(),
            ),
            rules_lost: lost(rules().filter_map(|at| wholes.rules.get(at)?.as_ref().err())),
            idle: self.idle,
            blind: self.runs.is_blind(),
            ..ScansReport::default()
        }
    }

    /// The policies and the checks, with the objects behind.
    fn rules_of(&self, wholes: &Wholes, kinds: &KindList) -> Vec<RuleScan> {
        type Objects<'a> = BTreeMap<(Option<&'a str>, Named), (&'a RuleResult, Option<&'a str>)>;
        let mut found: BTreeMap<(&RuleSource, &str), Objects<'_>> = BTreeMap::new();
        for Found { result, top, group } in self.found(wholes) {
            let namespace = result.about.namespace.as_deref();
            let objects = found.entry((&result.source, &result.policy)).or_default();
            let known = objects.entry((namespace, top)).or_insert((result, group));
            if (result.outcome, result.severity) < (known.0.outcome, known.0.severity) {
                *known = (result, group);
            }
        }
        let mut rules: Vec<RuleScan> = found
            .into_iter()
            .filter_map(|((source, policy), objects)| {
                let results = || objects.values().map(|(result, _)| *result);
                Some(RuleScan {
                    source: source.clone(),
                    policy: policy.to_string(),
                    title: results()
                        .map(|result| &result.title)
                        .find(|title| !title.is_empty())
                        .cloned()
                        .unwrap_or_default(),
                    severity: results().map(|result| result.severity).min()?,
                    outcome: results().map(|result| result.outcome).min()?,
                    total: number(objects.len()),
                    objects: objects
                        .iter()
                        .take(SCANS_MAX_OBJECTS)
                        .map(|((namespace, (kind, name)), (result, group))| RuleObject {
                            key: key_of(kinds, *group, kind, *namespace, name),
                            kind: kind.clone(),
                            namespace: namespace.map(str::to_string),
                            name: name.clone(),
                            outcome: result.outcome,
                            message: result.message.clone(),
                        })
                        .collect(),
                })
            })
            .collect();
        rules.sort_by(|a, b| {
            let order = |rule: &RuleScan| {
                (
                    rule.source == RuleSource::Trivy,
                    rule.outcome,
                    std::cmp::Reverse(rule.total),
                    rule.severity,
                )
            };
            (order(a), &a.policy).cmp(&(order(b), &b.policy))
        });
        rules.truncate(SCANS_MAX_ROWS);
        rules
    }
}
