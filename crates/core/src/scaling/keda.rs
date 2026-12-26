//! A ScaledObject or a ScaledJob of KEDA: what it says of itself and of its triggers. The
//! metadata of a trigger is read to take its values out of the messages, and dropped.

use kd_api::ObjectKey;
use kd_api::deletion::Said;
use kd_api::resources::cert_manager::ChainRead;
use kd_api::scaling::{KedaHop, KedaPause, MAX_TRIGGERS, TriggerHop, scaled_jobs};
use kd_api::text::display_safe;
use serde_json::Value;

use super::clean::Hidden;
use super::read::{condition, number, status_of};
use crate::reach::{count, text};

/// What KEDA does when its spec does not say it.
const DEFAULT_MAXIMUM: u32 = 100;

/// The object of KEDA, and what it says of what is wrong.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct KedaFacts {
    pub(super) hop: KedaHop,
    /// Its `Ready` condition, when it is not `True`.
    pub(super) said: Option<Said>,
    /// The newest Event of a trigger that fails.
    pub(super) event: Option<Said>,
    /// `spec.fallback.replicas`.
    pub(super) fallback_replicas: Option<u32>,
    /// Its uid, to read its Events.
    pub(super) uid: String,
    /// Its condition, or an Event, says that a trigger fails, and it has only one.
    pub(super) only_one_fails: bool,
}

impl KedaFacts {
    /// An object of which nothing is known but how its read went.
    pub(super) fn unread(key: ObjectKey, read: ChainRead) -> KedaFacts {
        KedaFacts {
            hop: KedaHop {
                key,
                read,
                ready: None,
                active: None,
                paused: None,
                fallback: false,
                minimum: 0,
                maximum: DEFAULT_MAXIMUM,
                idle: None,
                triggers: Vec::new(),
                more_triggers: 0,
                autoscaler: None,
            },
            said: None,
            event: None,
            fallback_replicas: None,
            uid: String::new(),
            only_one_fails: false,
        }
    }

    /// Whether the name of a trigger can be given to the metric `name` of its autoscaler
    /// (`s0-rabbitmq-orders`): its place is written in it.
    pub(super) fn trigger_of(&self, name: &str) -> Option<&TriggerHop> {
        let index = trigger_index(name)?;
        self.hop
            .triggers
            .iter()
            .find(|trigger| trigger.index == index)
    }

    /// The places of the triggers that fail. KEDA counts the failures only where a fallback waits
    /// for them: without one, its condition tells which only when there is one trigger.
    pub(super) fn failing(&self) -> Vec<u32> {
        self.hop
            .triggers
            .iter()
            .filter(|trigger| self.only_one_fails || trigger.failures.is_some())
            .map(|trigger| trigger.index)
            .collect()
    }
}

/// `s0-rabbitmq-orders`: 0.
fn trigger_index(metric: &str) -> Option<u32> {
    let (index, _) = metric.strip_prefix('s')?.split_once('-')?;
    index.parse().ok()
}

pub(super) fn triggers_of(object: &Value) -> &[Value] {
    object
        .pointer("/spec/triggers")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub(super) fn facts(key: &ObjectKey, object: &Value, hidden: &Hidden) -> KedaFacts {
    let mut facts = KedaFacts::unread(key.clone(), ChainRead::Listed);
    let is_job = key.kind == kd_api::Kind::Resource(scaled_jobs());
    let ready = condition(object, "Ready");
    let true_of = |name: &str| condition(object, name).and_then(status_of);
    let hop = &mut facts.hop;
    hop.ready = ready.and_then(status_of);
    hop.active = true_of("Active");
    hop.fallback = true_of("Fallback") == Some(true);
    hop.paused = pause(object, true_of("Paused") == Some(true));
    hop.minimum = number(object, "/spec/minReplicaCount").unwrap_or(0);
    hop.maximum = number(object, "/spec/maxReplicaCount").unwrap_or(DEFAULT_MAXIMUM);
    hop.idle = number(object, "/spec/idleReplicaCount");
    let triggers = triggers_of(object);
    hop.more_triggers = count(triggers.len().saturating_sub(MAX_TRIGGERS));
    hop.triggers = triggers
        .iter()
        .take(MAX_TRIGGERS)
        .enumerate()
        .map(|(index, trigger)| TriggerHop {
            index: count(index),
            kind: text(trigger, "/type").unwrap_or_default(),
            name: text(trigger, "/name"),
            authentication: text(trigger, "/authenticationRef/name"),
            failures: failures(object, count(index)),
        })
        .collect();
    hop.autoscaler = text(object, "/status/hpaName").filter(|_| !is_job);
    facts.said = ready
        .filter(|ready| status_of(ready) != Some(true))
        .map(|ready| hidden.said(ready));
    let reason = ready.and_then(|ready| text(ready, "/reason"));
    facts.only_one_fails = triggers.len() == 1
        && facts.hop.ready == Some(false)
        && reason.as_deref() == Some("TriggerError");
    facts.fallback_replicas = number(object, "/spec/fallback/replicas");
    facts.uid = text(object, "/metadata/uid").unwrap_or_default();
    facts
}

/// The failures in a row of the trigger `index`, when `status.health` says that it fails.
fn failures(object: &Value, index: u32) -> Option<u32> {
    object
        .pointer("/status/health")
        .and_then(Value::as_object)?
        .iter()
        .filter(|(metric, _)| trigger_index(metric) == Some(index))
        .find(|(_, health)| health.get("status").and_then(Value::as_str) == Some("Failing"))
        .map(|(_, health)| number(health, "/numberOfFailures").unwrap_or(1))
}

/// What the annotations of KEDA stop. `said`: its condition says that it is paused.
fn pause(object: &Value, said: bool) -> Option<KedaPause> {
    let annotation = |name: &str| {
        object
            .pointer("/metadata/annotations")
            .and_then(|annotations| annotations.get(format!("autoscaling.keda.sh/{name}")))
            .and_then(Value::as_str)
            .map(|value| display_safe(value).into_owned())
    };
    let is_on = |name: &str| annotation(name).is_some_and(|value| value != "false");
    let replicas = annotation("paused-replicas").and_then(|value| value.parse().ok());
    if replicas.is_some() || is_on("paused") {
        return Some(KedaPause::Whole { replicas });
    }
    if is_on("paused-scale-out") {
        return Some(KedaPause::Out);
    }
    if is_on("paused-scale-in") {
        return Some(KedaPause::In);
    }
    said.then_some(KedaPause::Whole { replicas: None })
}
