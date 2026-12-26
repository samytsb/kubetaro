//! What a group action needs before its popup opens: the target of every checked object,
//! the consequences grouped, and what is skipped. Private: it reads the engine and the
//! generic browser. Nothing here sends a request.
//!
//! - The objects are the ones checked in the table the host holds, never a list the UI
//!   sends.
//! - Each object is resolved by the resolver of its single action
//!   ([`super::delete_target`], [`super::write_target`]), from one index of the rows
//!   ([`HeldIndex`]): a group sends what a single action would send.
//! - An object is skipped, with its reason, when that resolver refuses it (its name
//!   cannot be sent, its uid is not known), or when the app knows it is already in the
//!   state asked for. A state the app does not know is no reason to skip.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use kd_api::codes::param;
use kd_api::group::{
    GROUP_NOTE_NAMES, GroupAction, GroupNote, GroupObject, GroupReason, MAX_GROUP_OBJECTS,
    OwnerCount,
};
use kd_api::protected::{DeleteConsequence, ProtectedAction, WriteNote};
use kd_api::view::TableId;
use kd_api::{Code, ObjectKey, Params, UnixMillis};
use kd_core::engine::Engine;
use kd_core::trigger::manual_job_name;

use super::delete_target::{self, DeleteTarget};
use super::held_index::{Dependents, HeldIndex, HeldRow};
use super::operator_target;
use super::write_target::{self, WriteTarget};
use crate::group::Reasons;
use crate::kinds::KindHost;
use crate::protected::target_params;

/// The marker of a cordoned Node in its `Status` (`Ready,SchedulingDisabled`).
const SCHEDULING_DISABLED: &str = "SchedulingDisabled";

/// The time between two names tried for the Job of a trigger: its suffix counts seconds.
const JOB_NAME_STEP_MS: UnixMillis = 1_000;

/// A group action ready for its popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedGroup {
    /// What will be sent, in the order of the list. Never empty.
    pub(crate) objects: Vec<ResolvedObject>,
    /// The consequences, grouped.
    pub(crate) notes: Vec<GroupNote>,
    /// What will not be sent, by reason.
    pub(crate) skipped: Vec<GroupReason>,
}

/// One object of a group: its key and what its request is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedObject {
    /// The object.
    pub(crate) key: ObjectKey,
    /// Its target, as the single action has it.
    pub(crate) target: GroupTarget,
}

/// The target of one object: what the popup shows is what the request carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GroupTarget {
    /// Of a delete.
    Delete(DeleteTarget),
    /// Of any other action.
    Write(WriteTarget),
}

impl ResolvedObject {
    /// The Kubernetes kind (`Pod`).
    pub(crate) fn kind_name(&self) -> &str {
        match &self.target {
            GroupTarget::Delete(target) => &target.kind_name,
            GroupTarget::Write(target) => &target.kind_name,
        }
    }

    /// What the popup shows of it.
    pub(crate) fn shown(&self, action: GroupAction) -> GroupObject {
        match &self.target {
            GroupTarget::Delete(target) => GroupObject {
                namespace: target.namespace.clone(),
                name: target.name.clone(),
                uid: target.uid.clone(),
                replicas: None,
                job: None,
            },
            GroupTarget::Write(target) => GroupObject {
                namespace: target.namespace.clone(),
                name: target.name.clone(),
                uid: target.uid.clone(),
                replicas: target
                    .replicas
                    .filter(|_| matches!(action, GroupAction::Scale { .. })),
                job: target.job.clone(),
            },
        }
    }
}

/// The group of `action` on what is checked in `table`, or why there is none (a code and
/// its params); `now` names the Jobs of a trigger.
pub(crate) fn resolve(
    engine: &Engine,
    kinds: &KindHost,
    table: TableId,
    action: GroupAction,
    now: UnixMillis,
) -> Result<ResolvedGroup, (Code, Params)> {
    let checked = match table {
        TableId::Resources => kinds.checked(),
        TableId::Pods | TableId::ExternalSecrets => engine.checked(table),
    };
    if checked.len() > MAX_GROUP_OBJECTS {
        return Err((
            Code::GroupTooMany,
            Params::from([
                (param::COUNT.to_string(), MAX_GROUP_OBJECTS.to_string()),
                (param::TOTAL.to_string(), checked.len().to_string()),
            ]),
        ));
    }
    let held = HeldIndex::of(kinds, &checked);
    let dependents = match action {
        GroupAction::Delete => {
            let uids: Vec<String> = checked
                .iter()
                .filter_map(|object| delete_target::uid_of(engine, kinds, object, &held))
                .collect();
            Dependents::of(engine, kinds, uids.iter().map(String::as_str))
        }
        _ => Dependents::default(),
    };
    let mut objects = Vec::with_capacity(checked.len());
    let mut skipped = Reasons::default();
    let mut notes = Notes::default();
    let mut jobs: HashSet<(Option<String>, String)> = HashSet::new();
    for (index, key) in checked.into_iter().enumerate() {
        let single = action.on(key.clone());
        let target = if single.has_valid_target() {
            match action {
                GroupAction::Delete => {
                    delete_target::resolve_in(engine, kinds, &key, &held, &dependents)
                        .map(GroupTarget::Delete)
                }
                GroupAction::Refresh { .. } | GroupAction::Sync { .. } | GroupAction::Resync => {
                    operator_target::resolve_in(engine, kinds, &single, &held)
                        .map(GroupTarget::Write)
                }
                _ => write_target::resolve_in(kinds, &single, now, &held).map(GroupTarget::Write),
            }
        } else {
            Err((Code::ProtectedInvalidTarget, target_params(&key)))
        };
        let mut target = match target {
            Ok(target) => target,
            Err((code, params)) => {
                skipped.add(index, key, code, params, Vec::new());
                continue;
            }
        };
        if let Some(code) = already_there(&single, &target, held.row(&key).as_ref()) {
            skipped.add(index, key, code, Params::new(), Vec::new());
            continue;
        }
        match &mut target {
            GroupTarget::Delete(target) => {
                notes.of_delete(target);
                if let Some(application) = tracked_by_argo(engine, kinds, &held, &key) {
                    notes.argo(application);
                }
            }
            GroupTarget::Write(target) => {
                if let Some(job) = target.job.take() {
                    let mut at = now;
                    let mut taken = (target.namespace.clone(), job);
                    // Two long names cut to the same one: the next second is free.
                    while !jobs.insert(taken.clone()) {
                        at += JOB_NAME_STEP_MS;
                        taken.1 = manual_job_name(&target.name, at);
                    }
                    target.job = Some(taken.1);
                }
                notes.of_write(target);
            }
        }
        objects.push(ResolvedObject { key, target });
    }
    if objects.is_empty() {
        return Err((Code::GroupNothingToSend, Params::new()));
    }
    Ok(ResolvedGroup {
        objects,
        notes: notes.finish(),
        skipped: skipped.finish(),
    })
}

/// Why the action would change nothing on this object, when the app knows its state.
fn already_there(
    action: &ProtectedAction,
    target: &GroupTarget,
    row: Option<&HeldRow<'_>>,
) -> Option<Code> {
    match action {
        ProtectedAction::Cordon { unschedulable, .. } => {
            let cells = row?.cells();
            let cordoned = cells
                .text("Status")?
                .split(',')
                .any(|part| part.trim() == SCHEDULING_DISABLED);
            match (cordoned, unschedulable) {
                (true, true) => Some(Code::GroupAlreadyCordoned),
                (false, false) => Some(Code::GroupAlreadyUncordoned),
                _ => None,
            }
        }
        ProtectedAction::Suspend { suspend, .. } => match (row?.boolean("Suspend")?, suspend) {
            (true, true) => Some(Code::GroupAlreadySuspended),
            (false, false) => Some(Code::GroupAlreadyActive),
            _ => None,
        },
        ProtectedAction::Scale { replicas, .. } => match target {
            GroupTarget::Write(target) if target.replicas == Some(*replicas) => {
                Some(Code::GroupAlreadyScaled)
            }
            _ => None,
        },
        _ => None,
    }
}

/// The Argo CD application of an object to delete (`Some(None)`: tracked, its name is not
/// known): its generic detail and its row, then what the engine holds of it.
fn tracked_by_argo(
    engine: &Engine,
    kinds: &KindHost,
    held: &HeldIndex<'_>,
    object: &ObjectKey,
) -> Option<Option<String>> {
    let row = held.row(object).map(|held| held.row);
    if let Some(WriteNote::ArgoCd { application }) =
        write_target::argo_note(kinds.detail_object(object), row)
    {
        return Some(application);
    }
    let meta = engine.state().meta(object)?;
    let tracking = meta.annotations.get(write_target::ARGO_TRACKING_ID);
    let application = match tracking {
        Some(id) => id.as_str().split(':').next().unwrap_or_default(),
        None => meta.labels.get(write_target::ARGO_INSTANCE_LABEL)?.as_str(),
    };
    Some(Some(application.to_string()).filter(|application| !application.is_empty()))
}

/// The consequences of the objects of a group, while they are counted.
#[derive(Debug, Default)]
struct Notes {
    namespaces: Vec<String>,
    definitions: Vec<String>,
    /// By kind and name of the controller: the objects it manages.
    owners: BTreeMap<(String, String), u32>,
    recreated: u32,
    owning: u32,
    dependents: u32,
    autoscaled: u32,
    autoscalers: BTreeSet<String>,
    argo_objects: u32,
    applications: BTreeSet<String>,
    no_periodic_refresh: u32,
}

impl Notes {
    fn of_delete(&mut self, target: &DeleteTarget) {
        for consequence in &target.consequences {
            match consequence {
                DeleteConsequence::Namespace { name } => self.namespaces.push(name.clone()),
                DeleteConsequence::Definition { kind } => self.definitions.push(kind.clone()),
                DeleteConsequence::Recreated {
                    owner_kind,
                    owner_name,
                } => {
                    self.recreated += 1;
                    *self
                        .owners
                        .entry((owner_kind.clone(), owner_name.clone()))
                        .or_default() += 1;
                }
                DeleteConsequence::Dependents { known } => {
                    self.owning += 1;
                    self.dependents = self.dependents.saturating_add(known.unwrap_or(0));
                }
                // One object at a time only.
                DeleteConsequence::Forced { .. } => {}
            }
        }
    }

    fn of_write(&mut self, target: &WriteTarget) {
        let mut autoscaled = false;
        for note in &target.notes {
            match note {
                WriteNote::Autoscaler { name } => {
                    autoscaled = true;
                    self.autoscalers.insert(name.clone());
                }
                WriteNote::ArgoCd { application } => self.argo(application.clone()),
                WriteNote::NoPeriodicRefresh => self.no_periodic_refresh += 1,
            }
        }
        self.autoscaled += u32::from(autoscaled);
    }

    fn argo(&mut self, application: Option<String>) {
        self.argo_objects += 1;
        if let Some(application) = application {
            self.applications.insert(application);
        }
    }

    /// The notes, in the order of the popup of one object.
    fn finish(self) -> Vec<GroupNote> {
        let mut notes = Vec::new();
        if !self.namespaces.is_empty() {
            let count = count_of(self.namespaces.len());
            let (names, more) = first_names(self.namespaces);
            notes.push(GroupNote::Namespaces { count, names, more });
        }
        if !self.definitions.is_empty() {
            let count = count_of(self.definitions.len());
            let (kinds, more) = first_names(self.definitions);
            notes.push(GroupNote::Definitions { count, kinds, more });
        }
        if self.recreated > 0 {
            let mut owners: Vec<OwnerCount> = self
                .owners
                .into_iter()
                .map(|((kind, name), count)| OwnerCount { kind, name, count })
                .collect();
            // The one with the most objects first; the order of the names otherwise.
            owners.sort_by_key(|owner| std::cmp::Reverse(owner.count));
            let (owners, more) = first_names(owners);
            notes.push(GroupNote::Recreated {
                objects: self.recreated,
                owners,
                more,
            });
        }
        if self.owning > 0 {
            notes.push(GroupNote::Dependents {
                objects: self.owning,
                known: Some(self.dependents).filter(|known| *known > 0),
            });
        }
        if self.autoscaled > 0 {
            let (names, more) = first_names(self.autoscalers.into_iter().collect());
            notes.push(GroupNote::Autoscalers {
                objects: self.autoscaled,
                names,
                more,
            });
        }
        if self.argo_objects > 0 {
            let (applications, more) = first_names(self.applications.into_iter().collect());
            notes.push(GroupNote::ArgoCd {
                objects: self.argo_objects,
                applications,
                more,
            });
        }
        if self.no_periodic_refresh > 0 {
            notes.push(GroupNote::NoPeriodicRefresh {
                objects: self.no_periodic_refresh,
            });
        }
        notes
    }
}

/// The first names of a note, and how many are not listed.
fn first_names<T>(mut names: Vec<T>) -> (Vec<T>, u32) {
    let more = count_of(names.len().saturating_sub(GROUP_NOTE_NAMES));
    names.truncate(GROUP_NOTE_NAMES);
    (names, more)
}

/// A number of objects of a group: at most [`MAX_GROUP_OBJECTS`].
fn count_of(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}
