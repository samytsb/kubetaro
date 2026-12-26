//! The reading of a group of namespaces from the Prometheus (M16 and M17), and what was
//! measured ([`Measures`]).

use std::collections::{BTreeSet, HashMap};

use kd_api::time::DurationMillis;
use kd_api::usage_history::PrometheusTarget;
use kd_api::{Code, UnixMillis, codes::param};

use super::answer::{self, Answer, Sample};
use super::query::Asked;
use super::rule::Used;
use crate::live::ApiTransport;
use crate::usage_history::{READ_DEADLINE, Unreadable, code_of, instant_request, is_status, send};

/// The most bytes of an answer: about 20 000 numbers with their labels.
pub const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;

/// The instant asked for falls on five whole minutes: the three queries are about the same
/// one, and the server can reuse its answer.
const INSTANT_MS: DurationMillis = 5 * 60_000;

/// Whether another group may be asked after one that failed with `code`: it was only too much
/// for the Prometheus.
pub fn is_about_the_group(code: Code) -> bool {
    matches!(
        code,
        Code::UsageHistoryTimeout | Code::UsageHistoryTooLarge | Code::UsageHistoryQueryFailed
    )
}

/// What was used, by namespace, then by the label of the workload and the container.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Measures {
    namespaces: HashMap<String, HashMap<(String, String), Used>>,
}

impl Measures {
    /// Nothing measured yet in `namespaces`, which are read.
    pub fn new(namespaces: &[String]) -> Measures {
        Measures {
            namespaces: namespaces
                .iter()
                .map(|name| (name.clone(), HashMap::new()))
                .collect(),
        }
    }

    /// Notes what `container` used in the Pods labelled `owner` (tests and fixtures: a reading
    /// notes one number at a time).
    pub fn insert(&mut self, namespace: &str, owner: &str, container: &str, used: Used) {
        if let Some(measured) = self.namespaces.get_mut(namespace) {
            measured.insert((owner.to_string(), container.to_string()), used);
        }
    }

    /// Whether `namespace` was read.
    pub fn has(&self, namespace: &str) -> bool {
        self.namespaces.contains_key(namespace)
    }

    /// Adds what another group gave.
    pub fn absorb(&mut self, other: Measures) {
        self.namespaces.extend(other.namespaces);
    }

    /// What `container` used under any of the labels `owners`.
    pub(super) fn of(&self, namespace: &str, owners: &BTreeSet<String>, container: &str) -> Used {
        let Some(measured) = self.namespaces.get(namespace) else {
            return Used::default();
        };
        owners
            .iter()
            .filter_map(|owner| measured.get(&(owner.clone(), container.to_string())))
            .fold(Used::default(), |sum, own| Used {
                cpu_milli: sum.cpu_milli.max(own.cpu_milli),
                memory_mib: sum.memory_mib.max(own.memory_mib),
                hours: sum.hours.max(own.hours),
            })
    }

    fn note(&mut self, asked: Asked, sample: Sample) {
        let Some(namespace) = self.namespaces.get_mut(&sample.namespace) else {
            return;
        };
        let used = namespace
            .entry((sample.owner, sample.container))
            .or_default();
        // `as` keeps a number too large at the largest one.
        match asked {
            Asked::Peak => {
                used.memory_mib = Some((sample.value / (1024.0 * 1024.0)).ceil() as u32);
            }
            Asked::Hours => used.hours = sample.value.round() as u32,
            Asked::Cpu => used.cpu_milli = Some(whole_milli(sample.value)),
        }
    }
}

/// `cores` in thousandths, rounded up. A rate is a division: 20 thousandths come as
/// 20.000000000005, and what is under a thousandth of a thousandth is not one more.
fn whole_milli(cores: f64) -> u32 {
    // `as` keeps a number too large at the largest one.
    ((cores * 1_000_000.0).round() / 1_000.0).ceil() as u32
}

/// Reads what the containers of `namespaces` used over the 7 days before `now`, with three
/// queries one after the other. The first that fails ends it: a Prometheus that gave up on a
/// light query is not asked for a heavier one.
pub async fn read_group(
    transport: &dyn ApiTransport,
    target: &PrometheusTarget,
    namespaces: &[String],
    now: UnixMillis,
) -> Result<Measures, Unreadable> {
    let at = now.div_euclid(INSTANT_MS) * INSTANT_MS;
    let mut measures = Measures::new(namespaces);
    for asked in Asked::ALL {
        for sample in ask(transport, target, &asked.query(namespaces), at).await? {
            measures.note(asked, sample);
        }
    }
    Ok(measures)
}

/// The numbers of one query.
async fn ask(
    transport: &dyn ApiTransport,
    target: &PrometheusTarget,
    query: &str,
    at: UnixMillis,
) -> Result<Vec<Sample>, Unreadable> {
    let failed = |code: Code| Unreadable::of(target, code);
    let request =
        instant_request(target, query, at).ok_or_else(|| failed(Code::UsageHistoryNotFound))?;
    let (status, body) = send(transport, request, MAX_ANSWER_BYTES, READ_DEADLINE, failed).await?;
    match answer::read(&body) {
        Answer::Numbers(numbers) if status.is_success() => Ok(numbers),
        Answer::SeveralClusters if status.is_success() => {
            Err(failed(Code::UsageHistorySeveralClusters))
        }
        Answer::Error(reason) => {
            let mut refused = failed(Code::UsageHistoryQueryFailed);
            if !reason.is_empty() {
                refused.params.insert(param::MESSAGE.to_string(), reason);
            }
            Err(refused)
        }
        _ => Err(failed(code_of(status, is_status(&body)))),
    }
}
