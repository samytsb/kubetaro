//! The host side of "Afficher les valeurs": the values of the Secret open in the detail.
//! Private: it uses kd-core.
//!
//! The live host owns one [`SecretValuesHost`] on its engine thread. It checks a
//! [`Command::ShowSecretValues`] ([`SecretValuesGate`]: a readable Secret, the one open
//! in the detail, a connection), hands the read to the I/O side as a
//! [`SecretValuesTask`], and turns the answer into [`Event::SecretValuesShown`] or
//! [`Event::SecretValuesFailed`]. There is no confirmation and no identity gate: the
//! `GET`'s own RBAC answer is the gate.
//!
//! Rules:
//! - one Secret at a time, one read in flight: a second click while reading sends
//!   nothing, an answer for an older read is dropped (its values are wiped);
//! - the host never keeps a value: only the Secret, the number of the read in flight
//!   and the `resourceVersion` read. A [`Event::SecretValuesShown`] waits in the outbox
//!   until the UI channel has room, and every hide drops it from there first;
//! - the values go ([`Event::SecretValuesHidden`]) on `HideSecretValues`, when the
//!   detail moves to another object or closes ([`SecretValuesHost::navigated`]), when a
//!   watch shows another `resourceVersion` or a delete of the Secret
//!   ([`SecretValuesHost::secret_delta`], [`SecretValuesHost::kind_feed`],
//!   [`SecretValuesHost::engine_swept`]), and when the session ends
//!   ([`SecretValuesHost::session_ended`]). An answer older than a version a watch
//!   showed while it was read is never shown. Known gap: a Secret of a generic table
//!   that a relist no longer holds keeps its values until the user leaves it;
//! - nothing here reaches the assistant: it is not part of what the assistant reads
//!   (`crate::assistant_host::Held`).

use std::collections::VecDeque;

use kd_api::codes::param;
use kd_api::secret_values::{HideReason, SecretValue, is_readable};
use kd_api::{Code, Command, Event, EventMessage, Generation, ObjectKey, Params};
use kd_core::model::{Delta, DeltaOp};
use kd_core::resources::KindFeed;
use kd_core::secret_values::delta_version;

use crate::detail::EventSink;

/// Whether a command is about the values of a Secret.
pub(crate) fn is_secret_values_command(command: &Command) -> bool {
    matches!(
        command,
        Command::ShowSecretValues { .. } | Command::HideSecretValues
    )
}

/// What the I/O side must do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SecretValuesTask {
    /// Read every value of `secret`; answer [`SecretValuesInput`] with `id`.
    Read {
        /// Number of the read.
        id: u64,
        /// The Secret.
        secret: ObjectKey,
    },
    /// Forget the read in flight.
    Cancel,
}

/// What the I/O side answered for read `id`.
#[derive(Debug)]
pub(crate) struct SecretValuesInput {
    /// Number of the read.
    pub(crate) id: u64,
    /// The values or the failure.
    pub(crate) result: SecretValuesResult,
}

/// The answer of a read. `Debug` shows the key names, never a value.
#[derive(Debug)]
pub(crate) enum SecretValuesResult {
    /// Every value of the Secret, sorted by key.
    Read {
        /// `metadata.resourceVersion` of the Secret read.
        resource_version: Option<String>,
        /// The values.
        values: Vec<SecretValue>,
    },
    /// The failure.
    Failed {
        /// The code.
        code: Code,
        /// Its parameters (never a value).
        params: Params,
    },
}

/// What decides whether the values may be read now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SecretValuesGate<'a> {
    /// The session is connected.
    pub(crate) connected: bool,
    /// The full name of the context of the host (for `protected.offline`).
    pub(crate) context: Option<&'a str>,
    /// The object of the open detail (`DetailHost::open_key`: set by every
    /// `OpenDetail`, also one the generic browser answers).
    pub(crate) open_detail: Option<&'a ObjectKey>,
    /// The engine holds the Secret (its watch tells when it goes).
    pub(crate) engine_held: bool,
}

/// The Secret whose values are read or shown.
#[derive(Debug)]
struct Current {
    secret: ObjectKey,
    /// The number of the read in flight.
    reading: Option<u64>,
    /// The `resourceVersion` of the values shown.
    resource_version: Option<String>,
    /// The last version a watch showed for this Secret while it was read.
    seen_version: Option<String>,
    /// The engine held the Secret when its values were asked for.
    engine_held: bool,
}

/// The values of one host. It holds no value.
#[derive(Debug, Default)]
pub(crate) struct SecretValuesHost {
    last_id: u64,
    current: Option<Current>,
    outbox: VecDeque<Event>,
}

impl SecretValuesHost {
    /// Nothing shown.
    pub(crate) fn new() -> Self {
        SecretValuesHost::default()
    }

    /// Handles `ShowSecretValues` or `HideSecretValues` (the generation of a show
    /// already checked); returns what the I/O side must do.
    pub(crate) fn handle(
        &mut self,
        command: &Command,
        gate: &SecretValuesGate<'_>,
    ) -> Vec<SecretValuesTask> {
        match command {
            Command::ShowSecretValues { secret } => self.show(secret, gate),
            Command::HideSecretValues => self.purge(HideReason::Asked),
            _ => Vec::new(),
        }
    }

    fn show(&mut self, secret: &ObjectKey, gate: &SecretValuesGate<'_>) -> Vec<SecretValuesTask> {
        if !is_readable(secret) || gate.open_detail != Some(secret) {
            self.outbox.push_back(Event::SecretValuesFailed {
                secret: secret.clone(),
                code: Code::ProtectedInvalidTarget,
                params: target_params(secret),
            });
            return Vec::new();
        }
        if !gate.connected {
            self.outbox.push_back(Event::SecretValuesFailed {
                secret: secret.clone(),
                code: Code::ProtectedOffline,
                params: gate
                    .context
                    .map(|context| {
                        Params::from([(param::CONTEXT.to_string(), context.to_string())])
                    })
                    .unwrap_or_default(),
            });
            return Vec::new();
        }
        let mut tasks = Vec::new();
        match &self.current {
            // A double click: the read in flight answers both.
            Some(current) if current.secret == *secret && current.reading.is_some() => {
                return Vec::new();
            }
            // Shown already (the UI offers it again after "Masquer"): read again.
            Some(current) if current.secret == *secret => {}
            Some(_) => tasks.extend(self.purge(HideReason::Navigation)),
            None => {}
        }
        // Values of an older read never arrive after the new ones are asked for.
        self.drop_undelivered();
        self.last_id += 1;
        let id = self.last_id;
        self.current = Some(Current {
            secret: secret.clone(),
            reading: Some(id),
            resource_version: None,
            seen_version: None,
            engine_held: gate.engine_held,
        });
        tasks.push(SecretValuesTask::Read {
            id,
            secret: secret.clone(),
        });
        tasks
    }

    /// Takes what the I/O side answered. An answer for another read than the one in
    /// flight is dropped (its values are wiped as they are dropped).
    pub(crate) fn apply(&mut self, input: SecretValuesInput) {
        let Some(current) = self
            .current
            .as_mut()
            .filter(|current| current.reading == Some(input.id))
        else {
            return;
        };
        current.reading = None;
        match input.result {
            SecretValuesResult::Read {
                resource_version,
                values,
            } => {
                let older = matches!(
                    (&current.seen_version, &resource_version),
                    (Some(seen), Some(read)) if seen != read
                );
                if older {
                    // Served just before an update the watch already delivered.
                    drop(values);
                    self.purge(HideReason::Changed);
                    return;
                }
                current.resource_version = resource_version.clone();
                current.seen_version = None;
                self.outbox.push_back(Event::SecretValuesShown {
                    secret: current.secret.clone(),
                    resource_version,
                    values,
                });
            }
            SecretValuesResult::Failed { code, params } => {
                let secret = current.secret.clone();
                self.current = None;
                self.outbox.push_back(Event::SecretValuesFailed {
                    secret,
                    code,
                    params,
                });
            }
        }
    }

    /// The detail moved: `open` is the object now open (`None`: closed). The values of
    /// another Secret go.
    pub(crate) fn navigated(&mut self, open: Option<&ObjectKey>) -> Vec<SecretValuesTask> {
        if self
            .current
            .as_ref()
            .is_some_and(|current| open != Some(&current.secret))
        {
            return self.purge(HideReason::Navigation);
        }
        Vec::new()
    }

    /// A delta of the Secret watch, before the engine applies it: a delete of the
    /// Secret, or another known `resourceVersion`, hides its values.
    pub(crate) fn secret_delta(&mut self, delta: &Delta) -> Vec<SecretValuesTask> {
        let Some((key, version)) = delta_version(delta) else {
            return Vec::new();
        };
        if delta.op == DeltaOp::Deleted
            && self
                .current
                .as_ref()
                .is_some_and(|current| current.secret == key)
        {
            return self.purge(HideReason::Changed);
        }
        self.version_seen(&key, version)
    }

    /// The engine finished a list of Secrets: values of a Secret it held and no longer
    /// holds go (deleted while the watch was down).
    pub(crate) fn engine_swept(
        &mut self,
        holds: impl Fn(&ObjectKey) -> bool,
    ) -> Vec<SecretValuesTask> {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.engine_held && !holds(&current.secret))
        {
            return self.purge(HideReason::Changed);
        }
        Vec::new()
    }

    /// News of a table of the generic browser, before it applies it: a row of the
    /// Secret with another known `resourceVersion`, or its delete, hides its values.
    pub(crate) fn kind_feed(&mut self, feed: &KindFeed) -> Vec<SecretValuesTask> {
        let Some(secret) = self.current.as_ref().map(|current| current.secret.clone()) else {
            return Vec::new();
        };
        match feed {
            KindFeed::Upsert(row) if row.key == secret => {
                self.version_seen(&secret, row.resource_version.clone())
            }
            KindFeed::Rows(rows) => rows
                .iter()
                .filter(|row| row.key == secret)
                .flat_map(|row| self.version_seen(&secret, row.resource_version.clone()))
                .collect(),
            KindFeed::Delete(key) if *key == secret => self.purge(HideReason::Changed),
            _ => Vec::new(),
        }
    }

    /// The session ended (connection lost, state rebuilt): the values go.
    pub(crate) fn session_ended(&mut self) -> Vec<SecretValuesTask> {
        self.purge(HideReason::SessionEnded)
    }

    /// A watch showed `version` for `key`: kept while its values are read, compared
    /// once they are shown. An unknown version never hides anything.
    fn version_seen(&mut self, key: &ObjectKey, version: Option<String>) -> Vec<SecretValuesTask> {
        let Some(version) = version else {
            return Vec::new();
        };
        let Some(current) = self
            .current
            .as_mut()
            .filter(|current| current.secret == *key)
        else {
            return Vec::new();
        };
        if current.reading.is_some() {
            current.seen_version = Some(version);
            return Vec::new();
        }
        if current
            .resource_version
            .as_ref()
            .is_some_and(|shown| *shown != version)
        {
            return self.purge(HideReason::Changed);
        }
        Vec::new()
    }

    /// The values go: a read in flight is forgotten, values not yet delivered never
    /// leave the host, and the UI is told why.
    fn purge(&mut self, reason: HideReason) -> Vec<SecretValuesTask> {
        let Some(current) = self.current.take() else {
            return Vec::new();
        };
        self.drop_undelivered();
        self.outbox.push_back(Event::SecretValuesHidden {
            secret: current.secret,
            reason,
        });
        if current.reading.is_some() {
            vec![SecretValuesTask::Cancel]
        } else {
            Vec::new()
        }
    }

    /// Drops the values that wait in the outbox.
    fn drop_undelivered(&mut self) {
        self.outbox
            .retain(|event| !matches!(event, Event::SecretValuesShown { .. }));
    }

    /// The Secret whose values are read or shown (tests).
    #[cfg(test)]
    pub(crate) fn current(&self) -> Option<&ObjectKey> {
        self.current.as_ref().map(|current| &current.secret)
    }

    /// Sends what waits to `sink`, tagged with `generation`, while it has room.
    /// Returns whether anything was sent.
    pub(crate) fn flush(&mut self, generation: Generation, sink: &dyn EventSink) -> bool {
        let mut sent = false;
        while let Some(event) = self.outbox.pop_front() {
            let message = EventMessage {
                generation,
                body: event,
            };
            if let Some(kept) = sink.try_send(message) {
                self.outbox.push_front(kept.body);
                break;
            }
            sent = true;
        }
        sent
    }
}

/// The `kind`, `namespace` and `name` of a Secret, for `protected.invalid_target`.
fn target_params(secret: &ObjectKey) -> Params {
    let mut params = Params::from([
        (param::KIND.to_string(), secret.kind.as_str().to_string()),
        (param::NAME.to_string(), secret.name.clone()),
    ]);
    if let Some(namespace) = &secret.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params
}

#[cfg(test)]
mod tests;
