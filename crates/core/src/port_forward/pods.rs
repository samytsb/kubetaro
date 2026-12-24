//! The Pods behind a forward, from what the app watches: kubectl never says which Pod it
//! picked, and stays silent when that Pod dies while nobody connects.
//!
//! The object of a forward says how to find its Pods: a Pod is itself, a Service, a
//! Deployment or a StatefulSet has a selector, read once for the dialog. Nothing here
//! sends a request; a list that is not live answers `None`.

use std::collections::BTreeMap;

use kd_api::port_forward::ForwardKind;
use kd_api::{Freshness, Kind, ObjectKey};
use serde_json::Value;

use crate::model::{Pod, State, Uid};

/// How to find the Pods of the object of a forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardPods {
    namespace: String,
    picked: Picked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Picked {
    /// The Pod of this name.
    Name(String),
    /// The Pods with these labels. `fixed`: the selector of the object cannot change
    /// (that of a Service can, since it was read).
    Labels {
        labels: BTreeMap<String, String>,
        fixed: bool,
    },
}

impl ForwardPods {
    /// The Pods of `object`, the `kind` named `name` in `namespace`. `None` without a
    /// selector the app can follow (`matchExpressions`).
    pub fn of(kind: ForwardKind, namespace: &str, name: &str, object: &Value) -> Option<Self> {
        let picked = match kind {
            ForwardKind::Pod => Picked::Name(name.to_string()),
            ForwardKind::Service => Picked::Labels {
                labels: labels(object.pointer("/spec/selector"))?,
                fixed: false,
            },
            ForwardKind::Deployment | ForwardKind::StatefulSet => {
                let expressions = object
                    .pointer("/spec/selector/matchExpressions")
                    .and_then(Value::as_array);
                if expressions.is_some_and(|expressions| !expressions.is_empty()) {
                    return None;
                }
                Picked::Labels {
                    labels: labels(object.pointer("/spec/selector/matchLabels"))?,
                    fixed: true,
                }
            }
        };
        Some(ForwardPods {
            namespace: namespace.to_string(),
            picked,
        })
    }

    /// The Pods kubectl can pick now: it takes a running one, a ready one first, and one
    /// that is not being deleted before one that is. So these are the running Pods of the
    /// best of those ranks that has any.
    pub fn pickable(&self, state: &State) -> Option<BTreeMap<ObjectKey, Uid>> {
        let rank = |pod: &Pod| (pod.is_ready(), pod.meta.deleted_at.is_none());
        let pods: Vec<(&ObjectKey, &Pod)> = self
            .held(state)?
            .filter(|(_, pod)| pod.phase == Some(crate::model::pod::PodPhase::Running))
            .collect();
        let best = pods.iter().map(|(_, pod)| rank(pod)).max();
        Some(
            pods.into_iter()
                .filter(|(_, pod)| Some(rank(pod)) == best)
                .map(|(key, pod)| (key.clone(), pod.meta.uid))
                .collect(),
        )
    }

    /// Whether every Pod of `seen` is gone: not held any more under its uid, or ended.
    /// `false` when that cannot be told.
    pub fn all_gone(&self, state: &State, seen: &BTreeMap<ObjectKey, Uid>) -> bool {
        self.live(state)
            && !seen.is_empty()
            && seen.iter().all(|(key, uid)| {
                state.pods.get(key).is_none_or(|pod| {
                    pod.meta.uid != *uid
                        || pod.phase.as_ref().is_some_and(|phase| phase.is_terminal())
                })
            })
    }

    /// Whether a new run of kubectl would find a ready Pod. `None` when that cannot be
    /// told, and for a Pod: it is forwarded to, ready or not.
    pub fn any_ready(&self, state: &State) -> Option<bool> {
        let Picked::Labels { fixed, .. } = &self.picked else {
            return None;
        };
        let mut pods = self.held(state)?.peekable();
        if pods.peek().is_none() && !fixed {
            // The selector may point elsewhere by now: kubectl reads it again.
            return None;
        }
        Some(pods.any(|(_, pod)| pod.is_ready() && pod.meta.deleted_at.is_none()))
    }

    /// Whether the app watches the Pods of the namespace now.
    fn live(&self, state: &State) -> bool {
        state.freshness_for(Kind::Pod, Some(&self.namespace)) == Freshness::Live
    }

    /// The Pods of the object the app holds; `None` when their list is not live.
    fn held<'a>(
        &'a self,
        state: &'a State,
    ) -> Option<impl Iterator<Item = (&'a ObjectKey, &'a Pod)>> {
        let first = ObjectKey::namespaced(Kind::Pod, &self.namespace, "");
        self.live(state).then(|| {
            state
                .pods
                .range(first..)
                .take_while(|(key, _)| key.namespace.as_deref() == Some(&self.namespace))
                .filter(|(key, pod)| match &self.picked {
                    Picked::Name(name) => key.name == *name,
                    Picked::Labels { labels, .. } => labels.iter().all(|(label, value)| {
                        pod.meta
                            .labels
                            .get(label)
                            .is_some_and(|held| held.as_str() == value)
                    }),
                })
        })
    }
}

/// The labels of a selector; `None` when there is none (it would match every Pod).
fn labels(selector: Option<&Value>) -> Option<BTreeMap<String, String>> {
    let labels: BTreeMap<String, String> = selector?
        .as_object()?
        .iter()
        .filter_map(|(label, value)| Some((label.clone(), value.as_str()?.to_string())))
        .collect();
    (!labels.is_empty()).then_some(labels)
}
