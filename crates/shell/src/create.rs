//! The host side of a creation from a text of manifests: its dry runs, its popup, the
//! requests it sends and its report. Private: [`crate::protected::ProtectedHost`] owns one
//! and gives it the ids and the outbox of the single actions, as for [`crate::group`].
//!
//! - The popup holds the objects read from the text ([`ResolvedCreate`]). The confirmation
//!   sends these ones: the text is not read again.
//! - A check, then a creation, runs only connected, in its context and as its identity. The
//!   three are checked again before each request. Once one differs it stops for good, even
//!   if they come back.
//! - One request at a time: an object may need the one before it. The dry runs go on after
//!   a refusal, so that every problem is said at once; the creations stop at the first one.
//! - Every object of the popup ends in exactly one place of the report: created, what
//!   stopped the rest, or not sent.
//!
//! Its requests are answered as the ones of an edit ([`ProtectedInput::EditCheck`]) and of a
//! write ([`ProtectedInput::Write`]), so the end of a session answers them too.

use std::collections::VecDeque;
use std::sync::Arc;

use kd_api::codes::{CodeFamily, param};
use kd_api::create::{
    CreateConfirmation, CreateObject, CreateProblem, CreateProgress, CreateReport, CreateStep,
    DefaultedNamespace,
};
use kd_api::text::display_safe;
use kd_api::{Code, Event, Params};

use crate::live_runtime::create_target::{CreateTarget, ResolvedCreate};
use crate::protected::{EditResult, Gate, ProtectedInput, ProtectedTask};

/// The check in flight, the popup waiting and the creation running.
#[derive(Debug, Default)]
pub(crate) struct CreateHost {
    checking: Option<Checking>,
    pending: Option<Pending>,
    running: Option<Running>,
}

/// The session a check or a creation belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Session {
    context: String,
    identity: String,
}

/// The dry runs of a text.
#[derive(Debug)]
struct Checking {
    session: Session,
    objects: Vec<Arc<CreateTarget>>,
    defaulted: Option<DefaultedNamespace>,
    /// The place of the next object to check.
    next: usize,
    /// The id of the request sent and the place of its object.
    in_flight: Option<(u64, usize)>,
    problems: Vec<CreateProblem>,
    /// Nothing more is checked: the cluster cannot be asked.
    ended: bool,
}

/// A popup and the objects it shows.
#[derive(Debug)]
struct Pending {
    confirmation: CreateConfirmation,
    objects: Vec<Arc<CreateTarget>>,
}

/// A confirmed creation.
#[derive(Debug)]
struct Running {
    request: u64,
    session: Session,
    total: usize,
    queue: VecDeque<Arc<CreateTarget>>,
    in_flight: Option<(u64, Arc<CreateTarget>)>,
    created: Vec<CreateObject>,
    stopped: Option<CreateProblem>,
    /// Nothing more is sent.
    ended: bool,
}

impl CreateHost {
    /// Starts the dry runs of what a text creates ([`CreateHost::pump`] sends them), or says
    /// why there is none.
    pub(crate) fn review(
        &mut self,
        resolved: Result<ResolvedCreate, Vec<CreateProblem>>,
        gate: &Gate<'_>,
        outbox: &mut VecDeque<Event>,
    ) {
        self.drop_pending();
        let session = if self.running.is_some() {
            Err((Code::ProtectedRequestStale, Params::new()))
        } else {
            session_of(gate)
        };
        let checked = session
            .map_err(|(code, params)| vec![session_problem(code, params)])
            .and_then(|session| resolved.map(|resolved| (session, resolved)));
        match checked {
            Ok((session, ResolvedCreate { objects, defaulted })) => {
                self.checking = Some(Checking {
                    session,
                    objects,
                    defaulted,
                    next: 0,
                    in_flight: None,
                    problems: Vec::new(),
                    ended: false,
                });
            }
            Err(problems) => outbox.push_back(Event::CreateRejected { problems }),
        }
    }

    /// The action button of the popup `request` was pressed. [`CreateHost::pump`] sends the
    /// first request.
    pub(crate) fn confirm(&mut self, request: u64, gate: &Gate<'_>, outbox: &mut VecDeque<Event>) {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.request == request)
        {
            // The same button twice: the objects are created once.
            return;
        }
        let stale = (Code::ProtectedRequestStale, Params::new());
        let pending = self
            .pending
            .take_if(|pending| pending.confirmation.request == request);
        let checked = match (pending, session_of(gate)) {
            (None, _) => Err(stale),
            (Some(_), Err(refusal)) => Err(refusal),
            (Some(pending), Ok(session))
                if session.context == pending.confirmation.context
                    && session.identity == pending.confirmation.identity =>
            {
                Ok((session, pending))
            }
            (Some(_), Ok(_)) => Err(stale),
        };
        match checked {
            Ok((session, pending)) => {
                tracing::info!(
                    context = %display_safe(&session.context),
                    count = pending.objects.len(),
                    "creation started"
                );
                self.running = Some(Running {
                    request,
                    session,
                    total: pending.objects.len(),
                    queue: pending.objects.into(),
                    in_flight: None,
                    created: Vec::new(),
                    stopped: None,
                    ended: false,
                });
            }
            Err((code, params)) => outbox.push_back(Event::CreateRejected {
                problems: vec![session_problem(code, params)],
            }),
        }
    }

    /// Forgets the check and the popup: nothing is created for them. A creation goes on.
    pub(crate) fn drop_pending(&mut self) {
        self.checking = None;
        self.pending = None;
    }

    /// "Annuler", "Arrêter": forgets the check and the popup, and stops the creation before
    /// its next request.
    pub(crate) fn cancel(&mut self) {
        self.drop_pending();
        if let Some(running) = &mut self.running {
            running.ended = true;
        }
    }

    /// Whether requests may have to be sent.
    pub(crate) fn is_busy(&self) -> bool {
        self.checking.is_some() || self.running.is_some()
    }

    /// Whether requests are still to send: a check or a creation neither stopped nor all sent.
    pub(crate) fn sends(&self) -> bool {
        self.checking
            .as_ref()
            .is_some_and(|checking| !checking.ended && checking.next < checking.objects.len())
            || self
                .running
                .as_ref()
                .is_some_and(|running| !running.ended && !running.queue.is_empty())
    }

    /// The session changed: a check or a creation that is not for this one stops here, even
    /// if its session comes back before the next request.
    pub(crate) fn watch(&mut self, gate: &Gate<'_>) {
        if let Some(checking) = &mut self.checking
            && !checking.ended
            && let Some((code, params)) = broken(&checking.session, gate)
        {
            checking.ended = true;
            checking.problems = vec![session_problem(code, params)];
        }
        if let Some(running) = &mut self.running
            && !running.ended
            && let Some((code, params)) = broken(&running.session, gate)
        {
            running.ended = true;
            // With everything sent, only the answer awaited says how it ends.
            if !running.queue.is_empty() {
                running.stopped = Some(session_problem(code, params));
            }
        }
    }

    /// The next request, once the one before it is answered; `next_id` numbers it. Opens
    /// the popup after the last dry run, and reports a creation that is over.
    pub(crate) fn pump(
        &mut self,
        gate: &Gate<'_>,
        mut next_id: impl FnMut() -> u64,
        outbox: &mut VecDeque<Event>,
    ) -> Option<ProtectedTask> {
        self.watch(gate);
        if let Some(checking) = &mut self.checking
            && checking.in_flight.is_none()
        {
            if let Some((index, target)) = checking.next_object() {
                let id = next_id();
                checking.in_flight = Some((id, index));
                return Some(ProtectedTask::Create {
                    id,
                    target,
                    dry_run: true,
                });
            }
            if let Some(checking) = self.checking.take() {
                self.checked(checking, next_id, outbox);
            }
            return None;
        }
        let running = self
            .running
            .as_mut()
            .filter(|running| running.in_flight.is_none())?;
        if !running.ended
            && let Some(target) = running.queue.pop_front()
        {
            let id = next_id();
            running.in_flight = Some((id, Arc::clone(&target)));
            return Some(ProtectedTask::Create {
                id,
                target,
                dry_run: false,
            });
        }
        if let Some(running) = self.running.take() {
            let context = running.session.context.clone();
            let report = running.report();
            // Numbers only: the line of each request names its object.
            tracing::info!(
                context = %display_safe(&context),
                created = report.created.len(),
                stopped = report.stopped.as_ref().map(|problem| problem.code.as_str()),
                not_sent = report.not_sent.len(),
                "creation ended"
            );
            outbox.push_back(Event::CreateFinished {
                report: Box::new(report),
            });
        }
        None
    }

    /// Every dry run is answered: the popup, or what the cluster refuses.
    fn checked(
        &mut self,
        checking: Checking,
        mut next_id: impl FnMut() -> u64,
        outbox: &mut VecDeque<Event>,
    ) {
        if !checking.problems.is_empty() {
            outbox.push_back(Event::CreateRejected {
                problems: checking.problems,
            });
            return;
        }
        let confirmation = CreateConfirmation {
            request: next_id(),
            context: checking.session.context,
            identity: checking.session.identity,
            objects: checking
                .objects
                .iter()
                .map(|target| target.shown.clone())
                .collect(),
            defaulted: checking.defaulted,
        };
        self.pending = Some(Pending {
            confirmation: confirmation.clone(),
            objects: checking.objects,
        });
        outbox.push_back(Event::CreateConfirmationRequired {
            confirmation: Box::new(confirmation),
        });
    }

    /// Takes the answer of a request of a check or of a creation; gives back the answer of
    /// any other one.
    pub(crate) fn answer(
        &mut self,
        input: ProtectedInput,
        outbox: &mut VecDeque<Event>,
    ) -> Option<ProtectedInput> {
        match input {
            ProtectedInput::EditCheck { id, result } => {
                let Some(checking) = self
                    .checking
                    .as_mut()
                    .filter(|checking| checking.in_flight.is_some_and(|(sent, _)| sent == id))
                else {
                    return Some(ProtectedInput::EditCheck { id, result });
                };
                checking.answered(result);
                outbox.push_back(Event::CreateProgressed {
                    progress: progress(CreateStep::Check, checking.next, checking.objects.len()),
                });
                None
            }
            ProtectedInput::Write { id, result } => {
                let answered = self.running.as_mut().and_then(|running| {
                    let (_, target) = running.in_flight.take_if(|(sent, _)| *sent == id)?;
                    Some((running, target))
                });
                let Some((running, target)) = answered else {
                    return Some(ProtectedInput::Write { id, result });
                };
                running.answered(target, result);
                outbox.push_back(Event::CreateProgressed {
                    progress: progress(CreateStep::Create, running.created.len(), running.total),
                });
                None
            }
            other => Some(other),
        }
    }
}

impl Checking {
    /// The next object with a dry run: the ones of a Namespace that does not exist yet have
    /// none.
    fn next_object(&mut self) -> Option<(usize, Arc<CreateTarget>)> {
        if self.ended {
            return None;
        }
        while let Some(target) = self.objects.get(self.next) {
            let index = self.next;
            self.next += 1;
            if !target.shown.unchecked {
                return Some((index, Arc::clone(target)));
            }
        }
        None
    }

    fn answered(&mut self, result: EditResult) {
        let Some((_, index)) = self.in_flight.take() else {
            return;
        };
        let EditResult::Failed {
            code,
            params,
            causes,
        } = result
        else {
            return;
        };
        if self.ended {
            // The session is over: that is the reason to give.
            return;
        }
        // The cluster cannot be asked: the other objects would say the same.
        self.ended = !is_an_answer(code);
        let object = self
            .objects
            .get(index)
            .filter(|_| is_an_answer(code))
            .map(|target| target.shown.clone());
        self.problems.push(CreateProblem {
            line: object.as_ref().map(|object| object.line),
            object,
            code,
            params,
            causes,
        });
    }
}

impl Running {
    fn answered(&mut self, target: Arc<CreateTarget>, result: EditResult) {
        match result {
            EditResult::Accepted => self.created.push(target.shown.clone()),
            EditResult::Failed { code, params, .. } if !is_an_answer(code) => {
                // Never a refusal of the object: the cluster was not asked.
                self.queue.push_front(target);
                self.ended = true;
                self.stopped = Some(session_problem(code, params));
            }
            EditResult::Failed {
                code,
                mut params,
                causes,
            } => {
                self.ended = true;
                if params.is_empty() {
                    // The end of the session answers without saying what it was about.
                    params = object_params(&target.shown);
                }
                // More telling than the end of the session, which may have come first.
                self.stopped = Some(CreateProblem {
                    object: Some(target.shown.clone()),
                    line: Some(target.shown.line),
                    code,
                    params,
                    causes,
                });
            }
        }
    }

    fn report(self) -> CreateReport {
        CreateReport {
            request: self.request,
            created: self.created,
            stopped: self.stopped,
            not_sent: self
                .queue
                .iter()
                .map(|target| target.shown.clone())
                .collect(),
        }
    }
}

/// Whether the API server answered about the object: another failure is one of the
/// connection, and would be the same for every object.
fn is_an_answer(code: Code) -> bool {
    matches!(code.family(), CodeFamily::Create) || code == Code::ProtectedInvalidTarget
}

/// The session of `gate`, or why nothing can be asked now.
fn session_of(gate: &Gate<'_>) -> Result<Session, (Code, Params)> {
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
    Ok(Session {
        context: context.to_string(),
        identity: identity.to_string(),
    })
}

/// Why `gate` is not `session` any more.
fn broken(session: &Session, gate: &Gate<'_>) -> Option<(Code, Params)> {
    match session_of(gate) {
        Ok(now) if now == *session => None,
        Ok(_) => Some((Code::ProtectedRequestStale, Params::new())),
        Err(refusal) => Some(refusal),
    }
}

/// A problem of the session, not of an object.
fn session_problem(code: Code, params: Params) -> CreateProblem {
    CreateProblem {
        object: None,
        line: None,
        code,
        params,
        causes: Vec::new(),
    }
}

/// The kind, the namespace and the name of `object`.
fn object_params(object: &CreateObject) -> Params {
    let mut params = Params::from([
        (param::KIND.to_string(), object.kind_name.clone()),
        (param::NAME.to_string(), object.name.clone()),
    ]);
    if let Some(namespace) = &object.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}

fn progress(step: CreateStep, done: usize, total: usize) -> CreateProgress {
    let count = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
    CreateProgress {
        step,
        done: count(done),
        total: count(total),
    }
}
