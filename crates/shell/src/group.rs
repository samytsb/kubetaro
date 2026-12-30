//! The host side of a group action: its popup, the requests it sends and its report.
//! Private: [`crate::protected::ProtectedHost`] owns one and gives it the ids and the
//! outbox of the single actions.
//!
//! A group is many single actions behind one confirmation, so it must be at least as
//! strict as one of them:
//! - the popup holds the targets ([`ResolvedGroup`]) with their uids. The confirmation
//!   sends these ones: nothing is resolved again, so an object replaced in between
//!   answers 409, and a row checked in between is not touched;
//! - a confirmation runs only for the pending popup, connected, in its context and as its
//!   identity. The same three are checked again before each request. Once one differs,
//!   the group stops for good: it never resumes, even if they come back;
//! - each object gets the task of its single action ([`ProtectedTask::Delete`],
//!   [`ProtectedTask::Write`]), at most [`GROUP_IN_FLIGHT`] at a time, in the order of the
//!   list, without a retry. The I/O side does not know about groups;
//! - every object of the popup ends in exactly one place of the report: accepted, refused
//!   (or without an answer), or not sent.
//!
//! A refusal does not stop a group (the rights can differ by namespace). "Arrêter", a lost
//! connection (or a request that finds the cluster out of reach), another identity and
//! [`GROUP_NO_ANSWER_LIMIT`] requests in a row without an answer do. What is already sent
//! cannot be cancelled: the report waits for it.

use std::collections::{BTreeMap, VecDeque};

use kd_api::codes::{CodeFamily, param};
use kd_api::edit::EditCause;
use kd_api::group::{
    GROUP_IN_FLIGHT, GROUP_NO_ANSWER_LIMIT, GROUP_PROGRESS_INTERVAL_MS, GroupAction,
    GroupConfirmation, GroupEnd, GroupObject, GroupProgress, GroupReason, GroupReport,
    NamespaceCount,
};
use kd_api::text::display_safe;
use kd_api::view::TableId;
use kd_api::{Code, Event, ObjectKey, Params, UnixMillis};

use crate::live_runtime::group_target::{GroupTarget, ResolvedGroup, ResolvedObject};
use crate::protected::{
    DeleteResult, EditResult, Gate, ProtectedInput, ProtectedTask, add_object_params,
};

/// The group popup waiting, the group running, and what the last one was accepted for.
#[derive(Debug, Default)]
pub(crate) struct GroupHost {
    pending: Option<Pending>,
    running: Option<Running>,
    accepted: Option<(TableId, Vec<ObjectKey>)>,
}

/// A popup and the targets it shows.
#[derive(Debug)]
struct Pending {
    confirmation: GroupConfirmation,
    objects: Vec<ResolvedObject>,
}

/// A confirmed group.
#[derive(Debug)]
struct Running {
    request: u64,
    table: TableId,
    action: GroupAction,
    context: String,
    identity: String,
    kind_name: String,
    total: usize,
    /// Not sent yet, in the order of the list. The number is the place in the list.
    queue: VecDeque<(usize, ResolvedObject)>,
    /// Sent, by id of the task.
    in_flight: BTreeMap<u64, (usize, ObjectKey)>,
    accepted: Vec<ObjectKey>,
    refused: Reasons,
    /// Given to the I/O side, which had no session and sent nothing.
    not_sent: Vec<(usize, ObjectKey)>,
    /// Requests without an answer since the last answer.
    unanswered: u32,
    /// Why nothing more is sent. Never taken back.
    ending: Option<GroupEnd>,
    /// The last progress sent, and when.
    shown: Option<(GroupProgress, UnixMillis)>,
}

impl GroupHost {
    /// Opens the popup `request`, or says why there is none.
    pub(crate) fn request(
        &mut self,
        request: u64,
        table: TableId,
        action: GroupAction,
        resolved: Result<ResolvedGroup, (Code, Params)>,
        gate: &Gate<'_>,
        outbox: &mut VecDeque<Event>,
    ) {
        self.pending = None;
        let resolved = match session_of(gate) {
            Err(refusal) => Err(refusal),
            Ok(_) if self.running.is_some() => Err((Code::GroupRunning, Params::new())),
            Ok(session) => resolved.map(|resolved| (session, resolved)),
        };
        let ((context, identity), resolved) = match resolved {
            Ok(resolved) => resolved,
            Err((code, params)) => {
                outbox.push_back(Event::GroupUnavailable {
                    table,
                    action,
                    code,
                    params,
                });
                return;
            }
        };
        let objects: Vec<GroupObject> = resolved
            .objects
            .iter()
            .map(|object| object.shown(action))
            .collect();
        let confirmation = GroupConfirmation {
            request,
            table,
            action,
            context: context.to_string(),
            identity: identity.to_string(),
            kind_name: resolved
                .objects
                .first()
                .map(|object| object.kind_name().to_string())
                .unwrap_or_default(),
            namespaces: namespaces_of(&objects),
            objects,
            notes: resolved.notes,
            skipped: resolved.skipped,
        };
        self.pending = Some(Pending {
            confirmation: confirmation.clone(),
            objects: resolved.objects,
        });
        outbox.push_back(Event::GroupConfirmationRequired {
            confirmation: Box::new(confirmation),
        });
    }

    /// The action button of the popup `request` was pressed. Returns whether the group
    /// starts; [`GroupHost::pump`] sends its first requests.
    pub(crate) fn confirm(
        &mut self,
        request: u64,
        gate: &Gate<'_>,
        outbox: &mut VecDeque<Event>,
    ) -> bool {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.request == request)
        {
            // The same button twice: the group is sent once.
            return false;
        }
        let stale = (Code::ProtectedRequestStale, Params::new());
        let pending = self
            .pending
            .take_if(|pending| pending.confirmation.request == request);
        let checked = match pending {
            None => Err(stale),
            Some(pending) => match session_of(gate) {
                Err(refusal) => Err(refusal),
                Ok(session) if pending.still_as_shown(session) => Ok(pending),
                Ok(_) => Err(stale),
            },
        };
        let Pending {
            confirmation,
            objects,
        } = match checked {
            Ok(pending) => pending,
            Err((code, params)) => {
                outbox.push_back(Event::GroupRejected {
                    request,
                    code,
                    params,
                });
                return false;
            }
        };
        let skipped: usize = confirmation
            .skipped
            .iter()
            .map(|reason| reason.objects.len())
            .sum();
        tracing::info!(
            context = %display_safe(&confirmation.context),
            action = confirmation.action.name(),
            kind = %display_safe(&confirmation.kind_name),
            count = objects.len(),
            skipped,
            "group started"
        );
        self.running = Some(Running {
            request,
            table: confirmation.table,
            action: confirmation.action,
            context: confirmation.context,
            identity: confirmation.identity,
            kind_name: confirmation.kind_name,
            total: objects.len(),
            queue: objects.into_iter().enumerate().collect(),
            in_flight: BTreeMap::new(),
            accepted: Vec::new(),
            refused: Reasons::default(),
            not_sent: Vec::new(),
            unanswered: 0,
            ending: None,
            shown: None,
        });
        true
    }

    /// Forgets the popup: nothing is sent for it. A running group goes on.
    pub(crate) fn drop_pending(&mut self) {
        self.pending = None;
    }

    /// "Arrêter": what is not sent yet is not sent. Nothing changes when everything is.
    pub(crate) fn stop(&mut self, request: u64) {
        if let Some(running) = self
            .running
            .as_mut()
            .filter(|running| running.request == request)
        {
            running.end(GroupEnd::Stopped);
        }
    }

    /// The session changed: a group whose context, identity or connection is not the one
    /// of its popup any more stops here, even if they come back before the next request.
    pub(crate) fn watch(&mut self, gate: &Gate<'_>) {
        if let Some(running) = &mut self.running
            && let Some(end) = running.broken_by(gate)
        {
            running.end(end);
        }
    }

    /// The next requests, while there is room; `next_id` numbers them. Ends the group,
    /// with its report, when nothing is in flight and nothing more goes.
    pub(crate) fn pump(
        &mut self,
        gate: &Gate<'_>,
        mut next_id: impl FnMut() -> u64,
        outbox: &mut VecDeque<Event>,
    ) -> Vec<ProtectedTask> {
        self.watch(gate);
        let Some(running) = &mut self.running else {
            return Vec::new();
        };
        let mut tasks = Vec::new();
        while running.ending.is_none() && running.in_flight.len() < GROUP_IN_FLIGHT {
            let Some((index, ResolvedObject { key, target })) = running.queue.pop_front() else {
                break;
            };
            let id = next_id();
            running.in_flight.insert(id, (index, key.clone()));
            tasks.push(match target {
                GroupTarget::Delete(target) => ProtectedTask::Delete { id, target },
                GroupTarget::Write(target) => ProtectedTask::Write {
                    id,
                    action: running.action.on(key),
                    target,
                },
            });
        }
        if running.in_flight.is_empty()
            && let Some(running) = self.running.take()
        {
            self.accepted = Some((running.table, running.accepted.clone()));
            let refused = running.refused.count();
            let context = running.context.clone();
            let report = running.report();
            // Numbers only: the line of each request names its object.
            tracing::info!(
                context = %display_safe(&context),
                action = report.action.name(),
                kind = %display_safe(&report.kind_name),
                accepted = report.accepted,
                refused,
                not_sent = report.not_sent.len(),
                end = ?report.end,
                "group ended"
            );
            forget_progress(outbox);
            outbox.push_back(Event::GroupFinished {
                report: Box::new(report),
            });
        }
        tasks
    }

    /// Takes the answer of a request of the group; gives back the answer of any other
    /// one.
    pub(crate) fn answer(&mut self, input: ProtectedInput) -> Option<ProtectedInput> {
        let Some(running) = &mut self.running else {
            return Some(input);
        };
        let (id, failure) = match input {
            ProtectedInput::Delete { id, ref result } if running.in_flight.contains_key(&id) => {
                match result {
                    DeleteResult::Requested => (id, None),
                    DeleteResult::Failed { code, params } => {
                        (id, Some((*code, params.clone(), Vec::new())))
                    }
                }
            }
            ProtectedInput::Write { id, ref result } if running.in_flight.contains_key(&id) => {
                match result {
                    EditResult::Accepted => (id, None),
                    EditResult::Failed {
                        code,
                        params,
                        causes,
                    } => (id, Some((*code, params.clone(), causes.clone()))),
                }
            }
            other => return Some(other),
        };
        if let Some((index, key)) = running.in_flight.remove(&id) {
            running.answered(index, key, failure);
        }
        None
    }

    /// Queues where the running group is: at once when it starts, then at most once per
    /// [`GROUP_PROGRESS_INTERVAL_MS`], when a number changed.
    pub(crate) fn tick(&mut self, now: UnixMillis, outbox: &mut VecDeque<Event>) {
        let Some(running) = &mut self.running else {
            return;
        };
        let progress = running.progress();
        if let Some((shown, at)) = running.shown {
            // A clock set back does not hold the progress.
            let too_soon = (0..GROUP_PROGRESS_INTERVAL_MS).contains(&(now - at));
            if shown == progress || too_soon {
                return;
            }
        }
        running.shown = Some((progress, now));
        // The UI did not read the previous one yet: this one replaces it.
        forget_progress(outbox);
        outbox.push_back(Event::GroupProgressed { progress });
    }

    /// The objects the last group was accepted for, once: they lose their check.
    pub(crate) fn take_accepted(&mut self) -> Option<(TableId, Vec<ObjectKey>)> {
        self.accepted.take()
    }

    /// Whether the running group still has requests to send: neither stopped, nor all sent.
    pub(crate) fn sends(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.ending.is_none() && !running.queue.is_empty())
    }

    /// Whether a group runs.
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

impl Pending {
    /// Whether the session is the one of the popup, and the targets still are the objects
    /// it shows, with the same uids (and the same names of Jobs).
    fn still_as_shown(&self, (context, identity): (&str, &str)) -> bool {
        let shown = &self.confirmation;
        context == shown.context
            && identity == shown.identity
            && self.objects.len() == shown.objects.len()
            && self
                .objects
                .iter()
                .zip(&shown.objects)
                .all(|(object, shown_object)| object.shown(shown.action) == *shown_object)
    }
}

impl Running {
    /// Stops sending, for the first reason given (a lost connection explains requests
    /// without an answer). Nothing changes when everything is sent already.
    fn end(&mut self, end: GroupEnd) {
        let explained = match self.ending {
            None => true,
            Some(GroupEnd::NoAnswer) => end == GroupEnd::Disconnected,
            Some(_) => false,
        };
        if explained && !self.queue.is_empty() {
            self.ending = Some(end);
        }
    }

    /// Why the session is not the one of the popup any more.
    fn broken_by(&self, gate: &Gate<'_>) -> Option<GroupEnd> {
        if !gate.connected {
            return Some(GroupEnd::Disconnected);
        }
        let same = gate.context == Some(self.context.as_str())
            && gate.identity.user() == Some(self.identity.as_str());
        (!same).then_some(GroupEnd::IdentityChanged)
    }

    /// The request of the object at `index` was answered; `failure`: why it was not
    /// accepted.
    fn answered(
        &mut self,
        index: usize,
        key: ObjectKey,
        failure: Option<(Code, Params, Vec<EditCause>)>,
    ) {
        let Some((code, mut params, causes)) = failure else {
            self.unanswered = 0;
            self.accepted.push(key);
            return;
        };
        match code {
            // Never a refusal: the cluster was not asked. The rest stops too.
            code if never_reached(code) => {
                self.not_sent.push((index, key));
                self.ending = match self.ending {
                    None | Some(GroupEnd::NoAnswer) => Some(GroupEnd::Disconnected),
                    ending => ending,
                };
                return;
            }
            // The object is gone, which is what was asked for.
            Code::DeleteNotFound if self.action == GroupAction::Delete => {
                self.unanswered = 0;
                self.accepted.push(key);
                return;
            }
            _ => {}
        }
        if names_its_object(code) {
            add_object_params(&mut params, &key, &self.kind_name);
        }
        self.refused.add(index, key, code, params, causes);
        if is_no_answer(code) {
            self.unanswered += 1;
            if self.unanswered >= GROUP_NO_ANSWER_LIMIT {
                self.end(GroupEnd::NoAnswer);
            }
        } else {
            self.unanswered = 0;
        }
    }

    fn progress(&self) -> GroupProgress {
        GroupProgress {
            request: self.request,
            total: count_of(self.total),
            accepted: count_of(self.accepted.len()),
            refused: count_of(self.refused.count()),
            in_flight: count_of(self.in_flight.len()),
            stopping: self.ending.is_some(),
        }
    }

    /// The report, once nothing is in flight.
    fn report(self) -> GroupReport {
        let mut not_sent = self.not_sent;
        not_sent.extend(
            self.queue
                .into_iter()
                .map(|(index, object)| (index, object.key)),
        );
        not_sent.sort_by_key(|(index, _)| *index);
        GroupReport {
            request: self.request,
            table: self.table,
            action: self.action,
            kind_name: self.kind_name,
            total: count_of(self.total),
            accepted: count_of(self.accepted.len()),
            refused: self.refused.finish(),
            not_sent: not_sent.into_iter().map(|(_, key)| key).collect(),
            end: self.ending.unwrap_or(GroupEnd::Done),
        }
    }
}

/// The context and the identity a group can run with now, or why it cannot: the gates of
/// a single action, in the same order.
fn session_of<'a>(gate: &Gate<'a>) -> Result<(&'a str, &'a str), (Code, Params)> {
    let Some(identity) = gate.identity.user() else {
        return Err((Code::ProtectedIdentityUnconfirmed, Params::new()));
    };
    let Some(context) = gate.context else {
        return Err((Code::ProtectedOffline, Params::new()));
    };
    if !gate.connected {
        return Err((
            Code::ProtectedOffline,
            Params::from([(param::CONTEXT.to_string(), context.to_string())]),
        ));
    }
    Ok((context, identity))
}

/// The objects of each namespace, by name.
fn namespaces_of(objects: &[GroupObject]) -> Vec<NamespaceCount> {
    let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
    for namespace in objects
        .iter()
        .filter_map(|object| object.namespace.as_deref())
    {
        *counts.entry(namespace).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(name, count)| NamespaceCount {
            name: name.to_string(),
            count,
        })
        .collect()
}

/// Whether the request may have reached the cluster without an answer.
fn is_no_answer(code: Code) -> bool {
    matches!(
        code,
        Code::DeleteNoAnswer
            | Code::ScaleNoAnswer
            | Code::RestartNoAnswer
            | Code::CordonNoAnswer
            | Code::SuspendNoAnswer
            | Code::TriggerNoAnswer
            | Code::WriteNoAnswer
    )
}

/// Whether nothing was changed because the cluster was out of reach: no session, no
/// connection, no credentials. A 401 is an answer of the cluster, so a refusal.
fn never_reached(code: Code) -> bool {
    code == Code::ProtectedOffline
        || (matches!(code.family(), CodeFamily::Auth | CodeFamily::Watch)
            && code != Code::AuthUnauthorized)
}

/// Whether the message of the code names the object, as the ones of a single action.
fn names_its_object(code: Code) -> bool {
    matches!(
        code.family(),
        CodeFamily::Delete
            | CodeFamily::Scale
            | CodeFamily::Restart
            | CodeFamily::Cordon
            | CodeFamily::Suspend
            | CodeFamily::Trigger
            | CodeFamily::Read
            | CodeFamily::Write
    )
}

/// Drops the progress the UI did not read yet.
fn forget_progress(outbox: &mut VecDeque<Event>) {
    outbox.retain(|event| !matches!(event, Event::GroupProgressed { .. }));
}

/// A number of objects of a group ([`kd_api::group::MAX_GROUP_OBJECTS`] at most).
fn count_of(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The objects skipped or refused, by reason: the code, the command to check the right
/// (one per namespace: it is pasted as it is) and the HTTP status.
#[derive(Debug, Default)]
pub(crate) struct Reasons(BTreeMap<(Code, Option<String>, Option<String>), Reason>);

/// One reason: its objects by place in the list, with what was said of the first one.
#[derive(Debug, Default)]
struct Reason(BTreeMap<usize, (ObjectKey, Params, Vec<EditCause>)>);

impl Reasons {
    /// Adds the object at `index` of the list.
    pub(crate) fn add(
        &mut self,
        index: usize,
        object: ObjectKey,
        code: Code,
        params: Params,
        causes: Vec<EditCause>,
    ) {
        let part = |name: &str| params.get(name).cloned();
        let reason = (code, part(param::COMMAND), part(param::STATUS));
        self.0
            .entry(reason)
            .or_default()
            .0
            .insert(index, (object, params, causes));
    }

    /// How many objects were added.
    fn count(&self) -> usize {
        self.0.values().map(|reason| reason.0.len()).sum()
    }

    /// The reasons, the one of the first object of the list first.
    pub(crate) fn finish(self) -> Vec<GroupReason> {
        let mut reasons: Vec<(Option<usize>, GroupReason)> = self
            .0
            .into_iter()
            .map(|((code, _, _), reason)| {
                let first = reason.0.keys().next().copied();
                (first, reason.into_api(code))
            })
            .collect();
        reasons.sort_by_key(|(first, _)| *first);
        reasons.into_iter().map(|(_, reason)| reason).collect()
    }
}

impl Reason {
    fn into_api(self, code: Code) -> GroupReason {
        let mut objects = Vec::with_capacity(self.0.len());
        let mut said = None;
        for (object, params, causes) in self.0.into_values() {
            objects.push(object);
            said.get_or_insert((params, causes));
        }
        let (mut params, causes) = said.unwrap_or_default();
        if objects.len() > 1 {
            // They are the ones of the first object only.
            params.remove(param::NAME);
            params.remove(param::NAMESPACE);
        }
        GroupReason {
            code,
            params,
            objects,
            causes,
        }
    }
}
