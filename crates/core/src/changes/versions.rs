//! The versions of the workloads, from the Pods the app already watches: the controller of
//! a Deployment, a StatefulSet or a DaemonSet writes the hash of its Pod template in a
//! label of each Pod (`pod-template-hash`, `controller-revision-hash`). A hash never seen
//! on a workload, on a Pod younger than those known, is a new version, dated by that Pod.
//! No ReplicaSet and no ControllerRevision is read.
//!
//! - What a workload runs when it is first seen is where it starts: no version. A
//!   Deployment scaled up from 0 that the app never saw run is not a new version either.
//! - A Pod of an older template that a stuck rollout creates again says nothing. The
//!   workload is back to that template once no Pod of the newer one is left
//!   ([`Versions::settle`]), or once the revision of the Deployment moved
//!   ([`Versions::go_back`]).

use std::collections::{BTreeMap, BTreeSet};

use kd_api::{ObjectKey, UnixMillis};

use super::safe_image;
use crate::model::{Pod, Sym};

/// Most templates remembered per workload (a Deployment keeps 10 ReplicaSets).
const MAX_TEMPLATES: usize = 12;

/// One Pod template: its hash and its images by container.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Template {
    hash: Sym,
    images: Vec<(Sym, Option<Sym>)>,
}

/// What is known of one workload.
#[derive(Debug, Clone)]
struct Workload {
    /// The templates seen, the current one last.
    templates: Vec<Template>,
    /// The creation of the youngest Pod of the current template.
    newest: UnixMillis,
    /// The creation of the first Pod of the current template, when it was a new version.
    started: Option<UnixMillis>,
    /// When the workload was first seen: the Pods of that same moment are where it starts.
    first_seen: UnixMillis,
    /// A younger Pod of an older template: its hash, and its creation.
    returning: Option<(Sym, UnixMillis)>,
}

/// A workload runs another Pod template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVersion {
    /// The creation of its first Pod; `None` when no Pod tells.
    pub at: Option<UnixMillis>,
    /// The image that changed.
    pub image: Option<String>,
    /// The image it replaces.
    pub before: Option<String>,
}

/// What a Pod says of the version of its workload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Noted {
    /// Nothing new.
    Known,
    /// It is the first of a new version.
    New(NewVersion),
    /// It is of the last version, which started earlier than thought: at this time.
    Earlier(UnixMillis),
}

/// The templates of every workload.
#[derive(Debug, Clone, Default)]
pub struct Versions {
    workloads: BTreeMap<ObjectKey, Workload>,
    /// The workloads with a [`Workload::returning`].
    returning: BTreeSet<ObjectKey>,
}

/// The hash of the Pod template of `pod`, when the kind of its workload has versions.
pub fn template_hash<'a>(kind: &str, pod: &'a Pod) -> Option<&'a Sym> {
    let label = match kind {
        "Deployment" => "pod-template-hash",
        "StatefulSet" | "DaemonSet" => "controller-revision-hash",
        _ => return None,
    };
    pod.meta
        .labels
        .get(label)
        .filter(|hash| !hash.as_str().is_empty())
}

impl Versions {
    /// A Pod of `workload` that was not known, seen at `now`.
    pub fn note(&mut self, workload: &ObjectKey, hash: &Sym, pod: &Pod, now: UnixMillis) -> Noted {
        let created = pod.meta.created_at;
        let template = || Template {
            hash: hash.clone(),
            images: pod
                .containers
                .iter()
                .map(|container| (container.name.clone(), container.image.clone()))
                .collect(),
        };
        let Some(known) = self.workloads.get_mut(workload) else {
            self.workloads.insert(
                workload.clone(),
                Workload {
                    templates: vec![template()],
                    newest: created,
                    started: None,
                    first_seen: now,
                    returning: None,
                },
            );
            return Noted::Known;
        };
        let Some(current) = known.templates.last() else {
            return Noted::Known;
        };
        if current.hash == *hash {
            known.newest = known.newest.max(created);
            // The newer template goes on: the older Pod was only created again.
            if known
                .returning
                .as_ref()
                .is_some_and(|(_, at)| *at <= created)
            {
                known.returning = None;
                self.returning.remove(workload);
            }
            // A list gives the Pods in the order of their names.
            if known.started.is_some_and(|started| created < started) {
                known.started = Some(created);
                return Noted::Earlier(created);
            }
            return Noted::Known;
        }
        let younger = created > known.newest;
        let seen_before = known
            .templates
            .iter()
            .position(|template| template.hash == *hash);
        if known.first_seen == now {
            // Its first list, in any order: the youngest Pod has the current template.
            let template = match seen_before {
                Some(index) => known.templates.remove(index),
                None => template(),
            };
            if younger {
                known.newest = created;
                known.templates.push(template);
            } else {
                known.templates.insert(0, template);
            }
            return Noted::Known;
        }
        match seen_before {
            Some(_) => {
                if younger && known.returning.is_none() {
                    known.returning = Some((hash.clone(), created));
                    self.returning.insert(workload.clone());
                }
                Noted::Known
            }
            None if younger => {
                let next = template();
                let (image, before) = changed_image(current, &next);
                known.templates.push(next);
                if known.templates.len() > MAX_TEMPLATES {
                    known.templates.remove(0);
                }
                known.newest = created;
                known.started = Some(created);
                known.returning = None;
                self.returning.remove(workload);
                Noted::New(NewVersion {
                    at: Some(created),
                    image,
                    before,
                })
            }
            None => {
                known.templates.insert(0, template());
                Noted::Known
            }
        }
    }

    /// Finds the workloads that are back to an older template: a younger Pod has it, and
    /// `alive` (workload, hash) finds no Pod of the current one left.
    pub fn settle(
        &mut self,
        alive: impl Fn(&ObjectKey, &Sym) -> bool,
    ) -> Vec<(ObjectKey, NewVersion)> {
        let mut back = Vec::new();
        let waiting: Vec<ObjectKey> = self.returning.iter().cloned().collect();
        for workload in waiting {
            let Some(known) = self.workloads.get(&workload) else {
                self.returning.remove(&workload);
                continue;
            };
            let (Some(current), Some((hash, _))) = (known.templates.last(), &known.returning)
            else {
                self.returning.remove(&workload);
                continue;
            };
            if alive(&workload, &current.hash) || !alive(&workload, hash) {
                continue;
            }
            if let Some(version) = self.go_back(&workload, None) {
                back.push((workload, version));
            }
        }
        back
    }

    /// The Deployment `workload` has a new revision without a new template: it is back to
    /// the one of its returning Pod, else to `running` (the only one its Pods have).
    pub fn go_back(&mut self, workload: &ObjectKey, running: Option<&Sym>) -> Option<NewVersion> {
        let known = self.workloads.get_mut(workload)?;
        let (hash, at) = match known.returning.take() {
            Some((hash, at)) => (hash, Some(at)),
            None => (running?.clone(), None),
        };
        self.returning.remove(workload);
        let index = known
            .templates
            .iter()
            .position(|template| template.hash == hash)?;
        let current = known.templates.last()?.clone();
        if current.hash == hash {
            return None;
        }
        let next = known.templates.remove(index);
        let (image, before) = changed_image(&current, &next);
        known.templates.push(next);
        known.newest = known.newest.max(at.unwrap_or(known.newest));
        known.started = None;
        Some(NewVersion { at, image, before })
    }

    /// Forgets a workload that was deleted.
    pub fn forget(&mut self, workload: &ObjectKey) {
        self.workloads.remove(workload);
        self.returning.remove(workload);
    }
}

/// The first container whose image is not the same in `after` as in `before`.
fn changed_image(before: &Template, after: &Template) -> (Option<String>, Option<String>) {
    let image = |image: Option<&Sym>| image.and_then(|image| safe_image(image.as_str()));
    for (container, now) in &after.images {
        let held = before.images.iter().find(|(name, _)| name == container);
        match held {
            Some((_, was)) if was == now => {}
            Some((_, was)) => return (image(now.as_ref()), image(was.as_ref())),
            None => return (image(now.as_ref()), None),
        }
    }
    (None, None)
}
