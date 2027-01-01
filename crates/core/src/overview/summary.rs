//! The summary and the series the engine sends ([`build_summary`], [`build_series`]).

use std::collections::{BTreeSet, HashMap};

use kd_api::overview::{
    ExternalSecretsOverview, FailingExternalSecret, OVERVIEW_MAX_FAILING, OVERVIEW_MAX_WARNINGS,
    OVERVIEW_MESSAGE_MAX_CHARS, OVERVIEW_TOP_NAMESPACES, OverviewBucket, OverviewRange,
    OverviewSeries, OverviewSummary, OverviewWarning, PodsOverview, SecretsOverview,
    WarningsOverview,
};
use kd_api::rows::EsoSyncState;
use kd_api::text::display_safe;
use kd_api::{Freshness, Kind, Scope, UnixMillis};

use super::sampler::{Gauges, Sampler};
use crate::model::eso::CreationPolicy;
use crate::model::event::EventType;
use crate::model::{EventCompact, State, sync_state};
use crate::store::overview::{HOUR_MS, MINUTE_MS, Sample, hour_start, minute_start};
use crate::table::eso_segments;

/// How far from "24 hours ago" a sample may be to stand for it.
const DAY_AGO_TOLERANCE_MS: i64 = 15 * MINUTE_MS;

const DAY_MS: i64 = 24 * HOUR_MS;

/// The freshness of a kind as a whole: its cluster-wide scope, else the first of its
/// namespace scopes that is not live, else live; untracked without any scope.
pub fn kind_freshness(state: &State, kind: Kind) -> Freshness {
    let cluster = Scope {
        kind,
        namespace: None,
    };
    if let Some(freshness) = state.freshness.get(&cluster) {
        return freshness.clone();
    }
    let mut scopes = state
        .freshness
        .iter()
        .filter(|(scope, _)| scope.kind == kind)
        .map(|(_, freshness)| freshness)
        .peekable();
    if scopes.peek().is_none() {
        return Freshness::Untracked;
    }
    scopes
        .find(|freshness| !freshness.is_live())
        .cloned()
        .unwrap_or(Freshness::Live)
}

/// Whether the sources of the minute counters (Pods for the restarts, Events for the
/// warnings and the failed syncs) are live: no Pod or Event scope that a watch of this
/// session serves (`served`) is read from the snapshot or possibly stale, and at least
/// one of them is live. One whose first list failed was never read: it holds them back too, a
/// count without it would be too low. A kind without any scope, or refused, is not a source;
/// neither is a scope only read from the snapshot (its namespace is not watched now: it would
/// never be live again).
pub fn counter_sources_live(state: &State, served: impl Fn(&Scope) -> bool) -> bool {
    let mut live = false;
    for (scope, freshness) in &state.freshness {
        if !matches!(scope.kind, Kind::Pod | Kind::Event) || !served(scope) {
            continue;
        }
        match freshness {
            Freshness::Live => live = true,
            Freshness::Cache { .. } | Freshness::PossiblyStale { .. } | Freshness::Untracked => {
                return false;
            }
            _ => {}
        }
    }
    live
}

/// The gauges of `state` now: Pods by status and failing ExternalSecrets, each only
/// when its list is live, or is read again after a moment (`just_lost`).
pub fn gauges(
    state: &State,
    sampler: &Sampler,
    just_lost: impl Fn(&Scope) -> bool,
    now: UnixMillis,
) -> Gauges {
    let is_known = |kind: Kind| {
        let cluster = Scope {
            kind,
            namespace: None,
        };
        let held =
            |(scope, freshness): (&Scope, &Freshness)| freshness.is_live() || just_lost(scope);
        if let Some(entry) = state.freshness.get_key_value(&cluster) {
            return held(entry);
        }
        let mut scopes = (state.freshness.iter()).filter(|(scope, _)| scope.kind == kind);
        scopes.clone().next().is_some() && scopes.all(held)
    };
    let pods = is_known(Kind::Pod).then(|| sampler.pods().counts());
    let eso_failing = is_known(Kind::ExternalSecret).then(|| {
        let failing = state
            .external_secrets
            .values()
            .filter(|external_secret| sync_state(external_secret, now) == EsoSyncState::Failing)
            .count();
        u32::try_from(failing).unwrap_or(u32::MAX)
    });
    Gauges { pods, eso_failing }
}

/// The summary at `now`.
pub fn build_summary(state: &State, sampler: &Sampler, now: UnixMillis) -> OverviewSummary {
    OverviewSummary {
        at: now,
        pods: pods_overview(state, sampler, now),
        kinds: sampler.readings().clone(),
        secrets: secrets_overview(state),
        external_secrets: external_secrets_overview(state, now),
        warnings: WarningsOverview {
            freshness: match kind_freshness(state, Kind::Event) {
                Freshness::Live if state.awaits_events() || state.events_failed() => {
                    Freshness::Untracked
                }
                freshness => freshness,
            },
            failed: state.events_failed(),
            latest: latest_warnings(state),
        },
        collecting_since: sampler.history().oldest(),
    }
}

fn pods_overview(state: &State, sampler: &Sampler, now: UnixMillis) -> PodsOverview {
    let history = sampler.history();
    let open = sampler.open_minute();
    let window = (open - 59 * MINUTE_MS)..open;
    let (minutes, restarts) = history
        .minutes
        .range(window)
        .fold((0i64, 0u32), |(minutes, restarts), (_, sample)| {
            (minutes + 1, restarts.saturating_add(sample.restarts))
        });
    let open = sampler.open_sample(&Gauges::default(), now);
    let day_ago = now - DAY_MS;
    let failing_day_ago = history
        .minutes
        .range(day_ago - DAY_AGO_TOLERANCE_MS..=day_ago)
        .rev()
        .find_map(|(_, sample)| sample.pods)
        .or_else(|| {
            history
                .hours
                .get(&hour_start(day_ago))
                .and_then(|hour| hour.pods)
        })
        .map(|pods| pods.failing());
    // The same 60 minutes as the last hour, a day earlier: all of them are still kept
    // (the oldest one starts less than 25 hours ago).
    let same_minute = minute_start(day_ago);
    let hour_before: Vec<&Sample> = history
        .minutes
        .range(same_minute - 59 * MINUTE_MS..=same_minute)
        .map(|(_, sample)| sample)
        .collect();
    let restarts_day_ago = (!hour_before.is_empty()).then(|| {
        hour_before
            .iter()
            .fold(0u32, |total, sample| total.saturating_add(sample.restarts))
    });
    PodsOverview {
        freshness: kind_freshness(state, Kind::Pod),
        counts: sampler.pods().counts(),
        restarts_last_hour: restarts.saturating_add(open.restarts),
        // Whole minutes (the open one counts unless its sources are not live), so the
        // summary only changes when a minute closes or a count changes.
        restarts_covered: ((minutes + i64::from(open.minutes)) * MINUTE_MS).min(HOUR_MS),
        failing_day_ago,
        restarts_day_ago,
        failing_namespaces: sampler
            .pods()
            .top_failing_namespaces(OVERVIEW_TOP_NAMESPACES),
    }
}

/// The Secrets the engine holds, in the namespaces whose Secrets it watches (never a
/// cluster-wide count), and those of them an ExternalSecret of the same
/// namespace writes: the managed share is computed on that same scope.
///
/// A namespace whose Secret watch was refused (403) is left out and counted in
/// `refused_namespaces`: the count is then partial, and when every followed namespace
/// refused, the freshness is the refusal (never a measured 0). The freshness is that
/// of the namespaces counted: the first of them that is not live, else live.
pub fn secrets_overview(state: &State) -> SecretsOverview {
    let mut namespaces: BTreeSet<&str> = BTreeSet::new();
    let mut not_live: Option<&Freshness> = None;
    let mut refused: Option<UnixMillis> = None;
    let mut refused_namespaces = 0usize;
    for (scope, freshness) in &state.freshness {
        let Some(namespace) = scope.namespace.as_deref() else {
            continue;
        };
        if scope.kind != Kind::Secret {
            continue;
        }
        match freshness {
            Freshness::Forbidden { at } => {
                refused_namespaces += 1;
                refused = Some(refused.map_or(*at, |latest| latest.max(*at)));
            }
            Freshness::Untracked => {}
            freshness => {
                namespaces.insert(namespace);
                if !freshness.is_live() && not_live.is_none() {
                    not_live = Some(freshness);
                }
            }
        }
    }
    let freshness = match (namespaces.is_empty(), refused) {
        (true, Some(at)) => Freshness::Forbidden { at },
        (true, None) => Freshness::Untracked,
        (false, _) => not_live.cloned().unwrap_or(Freshness::Live),
    };
    let targets: BTreeSet<(&str, &str)> = state
        .external_secrets
        .iter()
        .filter(|(_, external_secret)| {
            external_secret.target.creation_policy != CreationPolicy::None
        })
        .filter_map(|(key, external_secret)| {
            let namespace = key.namespace.as_deref()?;
            Some((namespace, external_secret.target_secret_name().as_str()))
        })
        .collect();
    let (mut total, mut managed) = (0usize, 0usize);
    for key in state.secrets.keys() {
        let Some(namespace) = key.namespace.as_deref() else {
            continue;
        };
        if !namespaces.contains(namespace) {
            continue;
        }
        total += 1;
        if targets.contains(&(namespace, key.name.as_str())) {
            managed += 1;
        }
    }
    let count = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    SecretsOverview {
        freshness,
        total: count(total),
        managed: count(managed),
        refused_namespaces: count(refused_namespaces),
    }
}

fn external_secrets_overview(state: &State, now: UnixMillis) -> ExternalSecretsOverview {
    let mut failing: Vec<FailingExternalSecret> = state
        .external_secrets
        .iter()
        .filter(|(_, external_secret)| sync_state(external_secret, now) == EsoSyncState::Failing)
        .map(|(key, external_secret)| FailingExternalSecret {
            key: key.clone(),
            since: external_secret
                .ready_condition()
                .and_then(|condition| condition.last_transition_at),
        })
        .collect();
    // Oldest failure first; an unknown start last.
    failing.sort_by(|first, second| {
        (first.since.is_none(), first.since, &first.key).cmp(&(
            second.since.is_none(),
            second.since,
            &second.key,
        ))
    });
    failing.truncate(OVERVIEW_MAX_FAILING);
    ExternalSecretsOverview {
        freshness: kind_freshness(state, Kind::ExternalSecret),
        total: u32::try_from(state.external_secrets.len()).unwrap_or(u32::MAX),
        segments: eso_segments(state, now),
        failing,
    }
}

/// The latest Warning Events of each namespace, newest first: the page shows those of the
/// namespaces picked.
fn latest_warnings(state: &State) -> Vec<OverviewWarning> {
    let mut warnings: Vec<&EventCompact> = state
        .events
        .values()
        .filter(|event| event.event_type == EventType::Warning)
        .collect();
    warnings.sort_by(|first, second| first.newest_first(second));
    let mut kept: HashMap<Option<&str>, usize> = HashMap::new();
    warnings
        .into_iter()
        .filter(|event| {
            let kept = kept.entry(event.involved.namespace.as_deref()).or_default();
            *kept += 1;
            *kept <= OVERVIEW_MAX_WARNINGS
        })
        .map(|event| OverviewWarning {
            at: event.sort_time(),
            reason: clean(
                event.reason.as_ref().map_or("", |reason| reason.as_str()),
                128,
            ),
            kind: clean(event.involved.kind.as_str(), 128),
            namespace: event
                .involved
                .namespace
                .as_ref()
                .map(|namespace| clean(namespace.as_str(), 253)),
            name: clean(event.involved.name.as_str(), 253),
            count: event.count.max(1),
            message: clean(
                event
                    .message
                    .as_ref()
                    .map_or("", |message| message.as_str()),
                OVERVIEW_MESSAGE_MAX_CHARS,
            ),
        })
        .collect()
}

/// `text` cleaned for display and cut at `max` characters.
fn clean(text: &str, max: usize) -> String {
    display_safe(text).chars().take(max).collect()
}

/// The series of `range` at `now`: closed samples from the history, the open minute
/// (its counters so far and the gauges of now) in the last bucket.
pub fn build_series(
    range: OverviewRange,
    sampler: &Sampler,
    gauges: &Gauges,
    now: UnixMillis,
) -> OverviewSeries {
    let history = sampler.history();
    let open = sampler.open_sample(gauges, now);
    let open_minute = sampler.open_minute();
    let bucket_ms = range.bucket_ms();
    let buckets = range
        .bucket_starts(now)
        .into_iter()
        .map(|start| {
            let mut merged = Sample::default();
            match range {
                OverviewRange::Hour => {
                    if let Some(sample) = history.minutes.get(&start) {
                        merged.absorb(sample);
                    }
                }
                OverviewRange::Day | OverviewRange::Week => {
                    for (_, hour) in history.hours.range(start..start + bucket_ms) {
                        merged.absorb(hour);
                    }
                }
            }
            if (start..start + bucket_ms).contains(&open_minute) {
                merged.absorb(&open);
            }
            bucket(&merged, start)
        })
        .collect();
    OverviewSeries {
        range,
        bucket_ms,
        at: now,
        buckets,
        collecting_since: history.oldest(),
    }
}

fn bucket(sample: &Sample, start: UnixMillis) -> OverviewBucket {
    if sample.minutes == 0 {
        return OverviewBucket {
            start,
            ..OverviewBucket::default()
        };
    }
    sample.to_bucket(start)
}

#[cfg(test)]
mod tests {
    use kd_api::overview::PodCounts;

    use super::*;

    const START: UnixMillis = 2_000 * HOUR_MS;

    fn running(running: u32) -> Gauges {
        Gauges {
            pods: Some(PodCounts {
                running,
                ..PodCounts::default()
            }),
            eso_failing: Some(0),
        }
    }

    /// A sampler that ran `minutes` minutes from `START`, one restart per minute.
    fn sampled(minutes: i64) -> Sampler {
        let mut sampler = Sampler::new(START);
        for minute in 1..=minutes {
            sampler.note_restarts(1);
            sampler.tick(
                START + minute * MINUTE_MS,
                &running(u32::try_from(minute).unwrap()),
            );
        }
        sampler
    }

    #[test]
    fn the_hour_range_has_one_bucket_per_minute() {
        let sampler = sampled(90);
        let now = START + 90 * MINUTE_MS + 20_000;
        let series = build_series(OverviewRange::Hour, &sampler, &running(91), now);
        assert_eq!(series.buckets.len(), 60);
        assert!(
            series
                .buckets
                .iter()
                .all(|bucket| bucket.covered == MINUTE_MS)
        );
        let last = series.buckets.last().unwrap();
        assert_eq!(last.start, START + 90 * MINUTE_MS);
        assert_eq!(last.pods.map(|pods| pods.running), Some(91));
        assert_eq!(series.buckets[58].restarts, 1);
        assert_eq!(series.collecting_since, Some(START));
    }

    #[test]
    fn day_and_week_ranges_merge_hours_and_show_gaps() {
        let sampler = sampled(150);
        let now = START + 150 * MINUTE_MS;
        let day = build_series(OverviewRange::Day, &sampler, &running(0), now);
        assert_eq!(day.buckets.len(), 24);
        let hours: Vec<i64> = day.buckets[21..]
            .iter()
            .map(|bucket| bucket.covered)
            .collect();
        // Hours 0 and 1 are full, hour 2 has 30 closed minutes and the open one.
        assert_eq!(hours, vec![60 * MINUTE_MS, 60 * MINUTE_MS, 31 * MINUTE_MS]);
        assert_eq!(day.buckets[20].covered, 0, "before the first sample: a gap");
        assert_eq!(day.buckets[21].restarts, 60);
        assert_eq!(day.buckets[21].pods.map(|pods| pods.running), Some(60));
        let week = build_series(OverviewRange::Week, &sampler, &running(0), now);
        assert_eq!(week.buckets.len(), 28);
        let last = week.buckets.last().unwrap();
        assert_eq!(last.restarts, 150);
    }

    #[test]
    fn the_summary_reads_the_last_hour_and_the_day_before() {
        let sampler = sampled(26 * 60);
        let now = START + 26 * 60 * MINUTE_MS + 30_000;
        let summary = build_summary(&State::new(), &sampler, now);
        assert_eq!(summary.pods.restarts_last_hour, 59);
        assert_eq!(summary.pods.restarts_covered, HOUR_MS);
        assert_eq!(summary.pods.restarts_day_ago, Some(60));
        assert_eq!(summary.pods.failing_day_ago, Some(0));
        assert_eq!(summary.pods.freshness, Freshness::Untracked);
        assert!(summary.collecting_since.is_some());
        assert!(!summary.secrets.tracked(), "no Secret watch: not tracked");
    }

    /// The page shows the warnings of the namespaces picked: a noisy one leaves room for those of
    /// the others, and so do the objects without a namespace.
    #[test]
    fn a_noisy_namespace_leaves_the_warnings_of_the_others() {
        let warning = |namespace: Option<&str>, number: i64| {
            serde_json::json!({
                "meta": {"name": format!("event-{number}"), "namespace": "default"},
                "involved": {"kind": "Pod", "namespace": namespace, "name": "p"},
                "event_type": "Warning",
                "reason": format!("R{number}"),
                "last_at": START + number * MINUTE_MS,
            })
        };
        let mut events: Vec<serde_json::Value> = (0..3)
            .map(|number| warning(Some("calm"), number))
            .chain([warning(None, 3)])
            .chain((10..22).map(|number| warning(Some("noisy"), number)))
            .collect();
        events.push(serde_json::json!({
            "meta": {"name": "normal", "namespace": "calm"},
            "involved": {"kind": "Pod", "namespace": "calm", "name": "p"},
            "reason": "Pulled", "last_at": START + HOUR_MS,
        }));
        let fixture: crate::model::StateFixture =
            serde_json::from_value(serde_json::json!({"events": events})).expect("a state");
        let latest = latest_warnings(&fixture.into_state());
        let of = |namespace: Option<&str>| -> Vec<&str> {
            (latest.iter())
                .filter(|warning| warning.namespace.as_deref() == namespace)
                .map(|warning| warning.reason.as_str())
                .collect()
        };
        assert_eq!(of(Some("calm")), ["R2", "R1", "R0"]);
        assert_eq!(of(None), ["R3"]);
        let noisy = of(Some("noisy"));
        assert_eq!(noisy.len(), OVERVIEW_MAX_WARNINGS);
        assert_eq!(noisy[..2], ["R21", "R20"]);
        assert!(latest.is_sorted_by(|first, second| first.at >= second.at));
    }

    #[test]
    fn secrets_are_counted_in_the_watched_namespaces_only() {
        // `web` has no Secret watch any more: its cached Secret is not counted.
        let fixture: crate::model::StateFixture = serde_json::from_value(serde_json::json!({
            "external_secrets": [
                {"meta": {"name": "db", "namespace": "payments"}},
                {"meta": {"name": "api", "namespace": "payments"}, "target": {"name": "api-creds"}},
                {"meta": {"name": "legacy", "namespace": "payments"},
                    "target": {"creation_policy": "None"}},
                {"meta": {"name": "cache", "namespace": "web"}}
            ],
            "secrets": [
                {"meta": {"name": "db", "namespace": "payments"}},
                {"meta": {"name": "api-creds", "namespace": "payments"}},
                {"meta": {"name": "legacy", "namespace": "payments"}},
                {"meta": {"name": "tls", "namespace": "payments"}},
                {"meta": {"name": "cache", "namespace": "web"}}
            ],
            "freshness": [
                {"kind": "Secret", "namespace": "payments", "freshness": {"state": "live"}}
            ]
        }))
        .unwrap();
        let secrets = secrets_overview(&fixture.into_state());
        assert_eq!(secrets.freshness, Freshness::Live);
        assert!(secrets.tracked());
        assert_eq!((secrets.total, secrets.managed), (4, 2));
        let untracked = secrets_overview(&State::new());
        assert_eq!(untracked.freshness, Freshness::Untracked);
        assert_eq!((untracked.total, untracked.managed), (0, 0));
    }

    #[test]
    fn a_namespace_that_refuses_its_secrets_is_left_out_of_the_count() {
        let fixture: crate::model::StateFixture = serde_json::from_value(serde_json::json!({
            "external_secrets": [
                {"meta": {"name": "db", "namespace": "payments"}},
                {"meta": {"name": "cache", "namespace": "web"}}
            ],
            "secrets": [
                {"meta": {"name": "db", "namespace": "payments"}},
                {"meta": {"name": "tls", "namespace": "payments"}},
                {"meta": {"name": "cache", "namespace": "web"}}
            ],
            "freshness": [
                {"kind": "Secret", "namespace": "payments", "freshness": {"state": "live"}},
                {"kind": "Secret", "namespace": "web",
                    "freshness": {"state": "forbidden", "at": 1000}}
            ]
        }))
        .unwrap();
        // One namespace refused: a partial count of the other one, still live.
        let state = fixture.into_state();
        let partial = secrets_overview(&state);
        assert_eq!(partial.freshness, Freshness::Live);
        assert_eq!((partial.total, partial.managed), (2, 1));
        assert_eq!(partial.refused_namespaces, 1);
        assert!(partial.tracked() && partial.partial() && !partial.forbidden());
        // Every namespace refused: the refusal, never a measured 0.
        let mut state = state;
        state.set_freshness(
            Scope {
                kind: Kind::Secret,
                namespace: Some("payments".to_string()),
            },
            Freshness::Forbidden { at: 2000 },
        );
        let refused = secrets_overview(&state);
        assert_eq!(refused.freshness, Freshness::Forbidden { at: 2000 });
        assert_eq!((refused.total, refused.managed), (0, 0));
        assert_eq!(refused.refused_namespaces, 2);
        assert!(refused.forbidden() && !refused.partial());
        // A namespace still read from the cache gives its freshness.
        state.set_freshness(
            Scope {
                kind: Kind::Secret,
                namespace: Some("payments".to_string()),
            },
            Freshness::Cache { at: 500 },
        );
        let cached = secrets_overview(&state);
        assert_eq!(cached.freshness, Freshness::Cache { at: 500 });
        assert_eq!(cached.total, 2);
    }
}
