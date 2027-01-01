//! Two namespaces side by side, of one cluster or of two (S1 to S10 of `docs/behaviour.md`).
//!
//! - [`read_side`] asks a cluster once for what one side has, and reduces each object to its
//!   facts at once: what the server and the tools write is left out, and a value somebody typed
//!   is only marked. The mark is made with a key drawn for one comparison ([`Marks`]): it says
//!   whether two values are the same, and nothing else.
//! - [`compare`] pairs the objects and puts their facts side by side. It is pure.
//!
//! # Rules
//!
//! - **Pairing**: `pair`. Nobody pairs by hand.
//! - **Noise**: `rules`.
//! - **A reference follows its pair**: a volume on the ConfigMap `api` is the same as one on
//!   `api-staging` when the two were paired.
//! - **A kind read on one side only is not compared**: everything would be on one side. It says
//!   nothing of the charts of the releases either. The names that point to its objects are paired
//!   without their hash; the page says when that does not tell.
//! - **A default is judged with both sides**: it is left out when the other side has nothing. So
//!   are the labels of Helm, and the names of a release in a selector.

mod facts;
mod ingress;
mod pair;
mod read;
mod reduce;
mod rules;

use std::collections::{BTreeMap, BTreeSet};

use kd_api::compare::{
    COMPARE_MAX_LINES, COMPARE_MAX_OBJECTS, CompareGap, CompareGroup, ComparedField, ComparedKind,
    ComparedLine, ComparedObject, ComparedRead, ComparedValue, Comparison, GapWhy, GroupTotal,
    LoneObject, SameObjects, SetAside, Side,
};
use kd_api::{Kind, ObjectKey};

use self::facts::{About, Fact, Named, Names, Worth, add, clean, follow};
use self::pair::{Paired, pair, pointed};
use self::reduce::{Charted, Reduced};
use crate::identity::CanICheck;
use crate::kinds::engine_kind;

pub use self::facts::Marks;
pub use self::read::{SideRead, read_side};

/// Where a side is, for the keys of its objects and the commands of what it refused.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Place {
    /// Its context.
    pub context: String,
    /// Its namespace.
    pub namespace: String,
    /// The account, when it is known.
    pub user: Option<String>,
}

/// A side: where it is, and what it has.
pub type Read = (Place, SideRead);

/// The sides whose namespace does not exist.
pub fn absent(left: &SideRead, right: &SideRead) -> Vec<Side> {
    Side::BOTH
        .into_iter()
        .zip([left, right])
        .filter(|(_, side)| !side.exists)
        .map(|(side, _)| side)
        .collect()
}

/// What `left` and `right` have that is not the same.
pub fn compare(left: Read, right: Read) -> Comparison {
    let mut answer = Comparison::default();
    let (left, mut of_left) = left;
    let (right, mut of_right) = right;
    // That a namespace does not exist is an answer.
    let unread = |side: &SideRead| side.exists && !side.answered;
    answer.nothing_read = unread(&of_left) && unread(&of_right);
    let mut kinds = Vec::new();
    let mut names = Names::default();
    let used = [&of_left, &of_right].map(objects_of);
    let mut charts: [Vec<Charted>; 2] = Default::default();
    let mut aside = [0, 0];
    // The releases come last: their charts are the ones of the objects before.
    for kind in ComparedKind::ALL {
        let read = |side: &mut SideRead| side.kinds.remove(&kind).unwrap_or(Ok(Vec::new()));
        match (read(&mut of_left), read(&mut of_right)) {
            (Ok(a), Ok(b)) => {
                let mut sides = [a, b];
                for (objects, charts) in sides.iter_mut().zip(&mut charts) {
                    if kind == ComparedKind::Release {
                        objects.iter_mut().for_each(|own| name_charts(own, charts));
                    }
                    charts.extend(objects.iter_mut().filter_map(|own| own.release.take()));
                }
                let paired = pair(kind, sides, &used);
                for (a, b) in &paired.both {
                    names.pair(kind.name(), &a.name, &b.name);
                    names.owners(&a.owner, &b.owner);
                }
                for (total, own) in aside.iter_mut().zip(paired.aside) {
                    *total += own;
                }
                kinds.push((kind, paired));
            }
            (a, b) => {
                let (pairs, mut unchecked) = pointed(kind, &used);
                for (a, b) in &pairs {
                    names.pair(kind.name(), a, b);
                }
                for (side, place, read) in [(Side::Left, &left, a), (Side::Right, &right, b)] {
                    if let Err(why) = read {
                        let gap = gap(side, place, ComparedRead::Kind(kind), why);
                        answer.gaps.push(CompareGap {
                            unchecked: std::mem::take(&mut unchecked),
                            ..gap
                        });
                    }
                }
            }
        }
    }
    for (side, place, read) in [
        (Side::Left, &left, &of_left),
        (Side::Right, &right, &of_right),
    ] {
        if let Some(why) = read.scalers {
            answer
                .gaps
                .push(gap(side, place, ComparedRead::Autoscalers, why));
        }
    }
    let mut groups = BTreeMap::new();
    for (kind, paired) in kinds {
        let places = (&left, &right);
        put_kind(&mut answer, kind, paired, places, &names, &mut groups);
    }
    let groups = groups.into_iter();
    answer.groups = groups
        .map(|(group, total)| GroupTotal { group, total })
        .collect();
    answer.differ_total = answer.differ.len();
    answer.differ.truncate(COMPARE_MAX_OBJECTS);
    answer.lone_total = answer.lone.len();
    answer.lone.truncate(COMPARE_MAX_OBJECTS);
    answer.unknown_total = answer.unknown.len();
    answer.unknown.truncate(COMPARE_MAX_OBJECTS);
    let aside = Side::BOTH.into_iter().zip(aside);
    answer.aside = aside
        .filter(|(_, total)| *total > 0)
        .map(|(side, total)| SetAside { side, total })
        .collect();
    answer
}

/// The objects the ones of `side` point to.
fn objects_of(side: &SideRead) -> BTreeSet<Named> {
    let read = side.kinds.values().flatten().flatten();
    read.flat_map(Reduced::objects).collect()
}

/// Gives `release` the charts the labels of its objects name: its Secret, which says it too, is
/// not read.
fn name_charts(release: &mut Reduced, charts: &[Charted]) {
    let mut versions: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (_, chart) in charts.iter().filter(|(owner, _)| *owner == release.name) {
        match chart {
            Some((chart, version)) => {
                versions.entry(chart).or_default().insert(version);
            }
            None => release.unnamed = true,
        }
    }
    for (chart, versions) in &versions {
        let about = About {
            field: ComparedField::Chart,
            container: None,
            name: Some(clean(chart)),
        };
        let versions: Vec<&str> = versions.iter().copied().collect();
        let shown = Worth::Shown(versions.join(", "));
        add(&mut release.facts, about, Fact::new(shown));
    }
    let named: Vec<&str> = versions.into_keys().collect();
    release.pair = (!named.is_empty()).then(|| named.join("+"));
}

/// Adds what the objects of one kind say.
fn put_kind(
    answer: &mut Comparison,
    kind: ComparedKind,
    paired: Paired,
    (left, right): (&Place, &Place),
    names: &Names,
    groups: &mut BTreeMap<CompareGroup, usize>,
) {
    let mut same = Vec::new();
    for (mut a, mut b) in paired.both {
        if kind == ComparedKind::Release && (a.facts.is_empty() || b.facts.is_empty()) {
            answer.unknown.push(clean(&a.name));
            continue;
        }
        ingress::settle(&mut a, &mut b);
        b.facts = follow(b.facts, names);
        let (lines, equal) = lines(&a, &b, names);
        if lines.is_empty() && (a.unnamed || b.unnamed) {
            // The charts that are named are the same; there is another one.
            answer.unknown.push(clean(&a.name));
            continue;
        }
        if lines.is_empty() {
            same.push(clean(&a.name));
            continue;
        }
        // Before the list is cut: the numbers are the whole ones.
        let own: BTreeSet<CompareGroup> = lines.iter().map(|line| line.field.group()).collect();
        for group in own {
            *groups.entry(group).or_default() += 1;
        }
        answer.differ.push(ComparedObject {
            kind,
            left: key(kind, left, &a.name),
            right: key(kind, right, &b.name),
            more: lines.len().saturating_sub(COMPARE_MAX_LINES),
            lines: lines.into_iter().take(COMPARE_MAX_LINES).collect(),
            same: equal,
        });
    }
    if !same.is_empty() {
        let total = same.len();
        same.truncate(COMPARE_MAX_OBJECTS);
        answer.same.push(SameObjects {
            kind,
            total,
            names: same,
        });
    }
    let mut lone: Vec<LoneObject> = [
        (Side::Left, left, paired.left),
        (Side::Right, right, paired.right),
    ]
    .into_iter()
    .flat_map(|(side, place, objects)| {
        objects.into_iter().map(move |own| LoneObject {
            kind,
            side,
            key: key(kind, place, &own.name),
            detail: own.detail.as_deref().map(clean),
        })
    })
    .collect();
    lone.sort_by(|a, b| (&a.key.name, a.side).cmp(&(&b.key.name, b.side)));
    answer.lone.append(&mut lone);
}

/// The lines that differ between two objects, and how many are the same.
fn lines(left: &Reduced, right: &Reduced, names: &Names) -> (Vec<ComparedLine>, usize) {
    let containers = |own: &Reduced| -> BTreeSet<Option<String>> {
        own.facts
            .keys()
            .filter(|about| about.field == ComparedField::Container)
            .map(|about| about.container.clone())
            .collect()
    };
    let (here, there) = (containers(left), containers(right));
    // A container of one side only is one line, not all its fields.
    let whole = |about: &About| {
        about.container.is_none()
            || about.field == ComparedField::Container
            || (here.contains(&about.container) && there.contains(&about.container))
    };
    let abouts: BTreeSet<&About> = left.facts.keys().chain(right.facts.keys()).collect();
    let mut lines: Vec<ComparedLine> = Vec::new();
    // The entries of a list one side only has.
    let mut entries: Vec<ComparedLine> = Vec::new();
    let mut same = 0;
    for about in abouts.into_iter().filter(|about| whole(about)) {
        let (a, b) = (left.facts.get(about), right.facts.get(about));
        match (a, b) {
            // One side knows that it is a label of Helm.
            (Some(own), _) | (_, Some(own)) if own.tool => continue,
            (Some(a), Some(b)) if a.worth.is(&b.worth, names) => {
                same += usize::from(a.counts() || b.counts());
                continue;
            }
            // What the server writes when nobody does, and nobody did there.
            (Some(own), None) | (None, Some(own)) if own.usual => continue,
            _ => {}
        }
        let entry = about.field != ComparedField::Container
            && matches!(a.or(b), Some(own) if matches!(own.worth, Worth::There(_)));
        let worth = |own: Option<&'_ Fact>| own.map(|own| own.worth.clone());
        let (a, b) = values(worth(a).as_ref(), worth(b).as_ref());
        let line = ComparedLine {
            field: about.field,
            name: about.name.clone(),
            container: about.container.clone(),
            left: a,
            right: b,
        };
        if entry {
            entries.push(line);
            continue;
        }
        // The Pods get the labels of their workload: once is enough.
        let said = about.field == ComparedField::PodLabel
            && lines.iter().any(|own| {
                own.field == ComparedField::Label
                    && (&own.name, &own.left, &own.right) == (&line.name, &line.left, &line.right)
            });
        if !said {
            lines.push(line);
        }
    }
    // Its fields say it, when one of them does.
    entries.retain(|entry| {
        let name = entry.name.as_deref().unwrap_or_default();
        !lines.iter().any(|own| {
            let rest = own.name.as_deref().and_then(|own| own.strip_prefix(name));
            own.container == entry.container
                && rest.is_some_and(|own| own.is_empty() || own.starts_with(['.', '[']))
        })
    });
    if !entries.is_empty() {
        lines.append(&mut entries);
        lines.sort_by(|a, b| {
            let about = |own: &ComparedLine| (own.field, own.container.clone(), own.name.clone());
            about(a).cmp(&about(b))
        });
    }
    (lines, same)
}

/// What the page gets of two values that are not the same.
fn values(left: Option<&Worth>, right: Option<&Worth>) -> (ComparedValue, ComparedValue) {
    let alone = |own: &Worth| match own.shown() {
        ComparedValue::Hidden => ComparedValue::Present,
        shown => shown,
    };
    match (left, right) {
        (Some(left), Some(right)) => match (left.shown(), right.shown()) {
            // One name, and two objects.
            shown if !left.objects().is_empty() && !right.objects().is_empty() => shown,
            // Cut, or worded the same: the two texts would say that nothing differs.
            (a, b) if a == b => (ComparedValue::Hidden, ComparedValue::Hidden),
            shown => shown,
        },
        (left, right) => {
            let value = |own: Option<&Worth>| own.map_or(ComparedValue::Absent, alone);
            (value(left), value(right))
        }
    }
}

/// The group and the plural of a kind.
fn resource(kind: ComparedKind) -> (&'static str, &'static str) {
    match kind {
        ComparedKind::Deployment => ("apps", "deployments"),
        ComparedKind::StatefulSet => ("apps", "statefulsets"),
        ComparedKind::DaemonSet => ("apps", "daemonsets"),
        ComparedKind::CronJob => ("batch", "cronjobs"),
        ComparedKind::Ingress => ("networking.k8s.io", "ingresses"),
        ComparedKind::Service => ("", "services"),
        ComparedKind::ConfigMap => ("", "configmaps"),
        ComparedKind::Secret | ComparedKind::Release => ("", "secrets"),
        ComparedKind::ExternalSecret => ("external-secrets.io", "externalsecrets"),
    }
}

fn key(kind: ComparedKind, place: &Place, name: &str) -> ObjectKey {
    if kind == ComparedKind::Release {
        return kd_api::helm::release_key(&place.namespace, name);
    }
    let (group, plural) = resource(kind);
    let kind: Kind = engine_kind(group, plural);
    ObjectKey::namespaced(kind, &place.namespace, name)
}

/// What a side refused, for the page: a refusal has the command that says the same.
fn gap(side: Side, place: &Place, read: ComparedRead, why: GapWhy) -> CompareGap {
    let (group, plural) = match read {
        ComparedRead::Kind(kind) => resource(kind),
        ComparedRead::Autoscalers => ("autoscaling", "horizontalpodautoscalers"),
    };
    let refused = why == GapWhy::Forbidden;
    let check = CanICheck {
        verb: "list".to_string(),
        resource: match group {
            "" => plural.to_string(),
            group => format!("{plural}.{group}"),
        },
        namespace: Some(place.namespace.clone()),
    };
    CompareGap {
        side,
        read,
        why,
        command: refused
            .then(|| check.command_line(Some(&place.context)))
            .flatten(),
        user: place.user.clone().filter(|_| refused),
        unchecked: false,
    }
}

#[cfg(test)]
mod tests;
