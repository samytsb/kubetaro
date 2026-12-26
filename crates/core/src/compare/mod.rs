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
//! - **A kind read on one side only is not compared**: everything would be on one side.

mod facts;
mod pair;
mod read;
mod reduce;
mod rules;

use std::collections::BTreeSet;

use kd_api::compare::{
    COMPARE_MAX_LINES, COMPARE_MAX_OBJECTS, CompareGap, ComparedField, ComparedKind, ComparedLine,
    ComparedObject, ComparedRead, ComparedValue, Comparison, GapWhy, LoneObject, SameObjects, Side,
};
use kd_api::{Kind, ObjectKey};

use self::facts::{About, Names, Worth, clean};
use self::pair::{Paired, pair};
use self::reduce::Reduced;
use self::rules::base_name;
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
    let mut kinds = Vec::new();
    let mut names = Names::new();
    for kind in ComparedKind::ALL {
        let read = |side: &mut SideRead| side.kinds.remove(&kind).unwrap_or(Ok(Vec::new()));
        match (read(&mut of_left), read(&mut of_right)) {
            (Ok(a), Ok(b)) => {
                let paired = pair(a, b);
                for (a, b) in &paired.both {
                    let (here, there) = (base_name(&a.name), base_name(&b.name));
                    if here != there {
                        let there = (kind.name().to_string(), there.to_string());
                        names.insert(there, here.to_string());
                    }
                }
                kinds.push((kind, paired));
            }
            (a, b) => {
                for (side, place, read) in [(Side::Left, &left, a), (Side::Right, &right, b)] {
                    if let Err(why) = read {
                        answer
                            .gaps
                            .push(gap(side, place, ComparedRead::Kind(kind), why));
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
    for (kind, paired) in kinds {
        put_kind(&mut answer, kind, paired, (&left, &right), &names);
    }
    answer.differ_total = answer.differ.len();
    answer.differ.truncate(COMPARE_MAX_OBJECTS);
    answer.lone_total = answer.lone.len();
    answer.lone.truncate(COMPARE_MAX_OBJECTS);
    answer
}

/// Adds what the objects of one kind say.
fn put_kind(
    answer: &mut Comparison,
    kind: ComparedKind,
    paired: Paired,
    (left, right): (&Place, &Place),
    names: &Names,
) {
    let mut same = Vec::new();
    for (a, b) in paired.both {
        let (lines, equal) = lines(&a, &b, names);
        if lines.is_empty() {
            same.push(clean(&a.name));
            continue;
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
    let mut same = 0;
    for about in abouts.into_iter().filter(|about| whole(about)) {
        let (a, b) = (left.facts.get(about), right.facts.get(about));
        if let (Some(a), Some(b)) = (a, b)
            && a.is(b, names)
        {
            same += usize::from(about.field != ComparedField::Container);
            continue;
        }
        let (a, b) = values(a, b);
        let line = ComparedLine {
            field: about.field,
            name: about.name.clone(),
            container: about.container.clone(),
            left: a,
            right: b,
        };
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
    }
}

#[cfg(test)]
mod tests;
