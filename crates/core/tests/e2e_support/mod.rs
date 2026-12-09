//! Helpers shared by the `e2e_*` integration tests: raw cluster fixtures (Kubernetes
//! objects in API server form) turned into the deltas of one initial list per watch.
//!
//! Use from a test file with `mod common;` and `mod e2e_support;`.
//!
//! A raw cluster fixture (`tests/fixtures/e2e/*.yaml`) has the time of the lists, the
//! object the chain starts from, and one entry per watch:
//!
//! ```yaml
//! now: "2025-11-14T08:00:00Z"
//! start: {kind: Pod, namespace: payments, name: api-0}
//! watches:
//!   - kind: Secret          # the watch, as the engine sees it
//!     namespace: payments   # absent for a cluster-wide watch
//!     items: [...]          # raw objects; absent for an empty list
//! ```

#![allow(dead_code)]

use kd_api::{ChainDocument, Command, CommandMessage, Kind, ObjectKey, UnixMillis};
use kd_core::engine::{DEFAULT_EVENT_CAPACITY, Engine, EngineConfig, UiHandles};
use kd_core::model::time::parse_rfc3339_millis;
use kd_core::model::{Delta, DeltaOp};
use serde::Deserialize;
use serde_json::Value;

use crate::common;

/// Time between the lists and the tick that computes the chain: short enough for every
/// watch to stay live.
pub const SETTLE_MS: i64 = 1_000;

/// A raw cluster fixture.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawCluster {
    /// Time of every delta, RFC 3339.
    pub now: String,
    /// The object the chain starts from.
    pub start: ObjectKey,
    /// One initial list per watch.
    pub watches: Vec<RawWatch>,
}

/// The initial list of one watch.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawWatch {
    /// The watched kind.
    pub kind: Kind,
    /// The watched namespace; `None` for a cluster-wide watch.
    #[serde(default)]
    pub namespace: Option<String>,
    /// The raw objects of the list.
    #[serde(default)]
    pub items: Vec<Value>,
}

impl RawCluster {
    /// The time of the lists in Unix milliseconds.
    pub fn now_ms(&self) -> UnixMillis {
        parse_rfc3339_millis(&self.now).expect("valid fixture time")
    }

    /// The deltas of every list, in order: `init_started`, one `init_applied` per
    /// object, `init_done`, all at [`RawCluster::now_ms`].
    pub fn deltas(&self) -> Vec<Delta> {
        let at_ms = self.now_ms();
        let mut deltas = Vec::new();
        for watch in &self.watches {
            push_list(&mut deltas, watch, at_ms);
        }
        deltas
    }
}

/// Appends the deltas of one complete initial list.
fn push_list(deltas: &mut Vec<Delta>, watch: &RawWatch, at_ms: UnixMillis) {
    let empty = Delta {
        seq: 0,
        at_ms,
        kind: watch.kind,
        namespace: watch.namespace.clone(),
        op: DeltaOp::InitStarted,
        object: None,
        error: None,
    };
    deltas.push(numbered(deltas.len(), empty.clone()));
    for item in &watch.items {
        let object = serde_json::value::to_raw_value(item).expect("JSON object");
        let applied = Delta {
            op: DeltaOp::InitApplied,
            object: Some(object),
            ..empty.clone()
        };
        deltas.push(numbered(deltas.len(), applied));
    }
    let done = Delta {
        op: DeltaOp::InitDone,
        ..empty
    };
    deltas.push(numbered(deltas.len(), done));
}

/// Gives `delta` the sequence number that follows `previous_count` deltas.
fn numbered(previous_count: usize, delta: Delta) -> Delta {
    let seq = u64::try_from(previous_count).expect("small fixture") + 1;
    Delta { seq, ..delta }
}

/// Reads a raw cluster fixture from its path under `tests/fixtures/`.
pub fn raw_cluster(relative: &str) -> RawCluster {
    serde_saphyr::from_str(&common::read_fixture(relative)).expect("valid raw cluster fixture")
}

/// A memory-only engine built at `now`.
pub fn memory_engine(now: UnixMillis) -> (Engine, UiHandles) {
    let config = EngineConfig {
        store_path: None,
        event_capacity: DEFAULT_EVENT_CAPACITY,
    };
    Engine::new(config, now).expect("memory engine")
}

/// Asks `engine` for the chain of `start`, as the UI does, and drives it to `at` so that
/// the chain is computed and published.
pub fn request_chain(engine: &mut Engine, start: &ObjectKey, at: UnixMillis) -> ChainDocument {
    let request = CommandMessage {
        generation: engine.generation(),
        body: Command::RequestChain {
            start: start.clone(),
        },
    };
    engine.handle_command(&request);
    engine.tick(at);
    engine.publish(at);
    engine.chain_document().expect("a computed chain").clone()
}

/// Replays the raw cluster in a memory engine and returns the engine and the chain of
/// the fixture's start, computed [`SETTLE_MS`] after the lists.
pub fn run_raw_cluster(cluster: &RawCluster) -> (Engine, UiHandles, ChainDocument) {
    let now = cluster.now_ms();
    let (mut engine, handles) = memory_engine(now);
    engine.replay(&cluster.deltas());
    let chain = request_chain(&mut engine, &cluster.start, now + SETTLE_MS);
    (engine, handles, chain)
}
