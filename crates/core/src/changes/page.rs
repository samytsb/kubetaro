//! The lines of the page for one [`ChangeQuery`]: the records of its period and its
//! namespaces, the last first, with the times nobody watched between them.

use kd_api::changes::{
    CHANGES_MAX, Change, ChangeFocus, ChangeId, ChangeLine, ChangeList, ChangeQuery, ChangeWhat,
    FOCUS_AFTER_MS, FOCUS_BEFORE_MS,
};
use kd_api::{ObjectKey, UnixMillis};

use super::failures::only_unschedulable;
use super::{ChangeRecord, ChangeRecorder, Recorded, SHORT_MS};

/// Builds the page of `query` at `now`.
pub fn build(recorder: &ChangeRecorder, query: &ChangeQuery, now: UnixMillis) -> ChangeList {
    let mut query = query.clone();
    let mut current = None;
    if let Some(focus) = query.focus.as_mut()
        && let Some(record) = failure_of(recorder, focus, now)
    {
        focus.at = record.at;
        current = Some(ChangeId {
            record: record.id,
            end: false,
        });
    }
    let (from, to) = match &query.focus {
        Some(focus) => (
            focus.at - FOCUS_BEFORE_MS,
            (focus.at + FOCUS_AFTER_MS).min(now.max(focus.at)),
        ),
        None => (now - query.range.span(), now),
    };
    let namespaces: Vec<&str> = match &query.focus {
        Some(focus) => focus.object.namespace.as_deref().into_iter().collect(),
        None => query.namespaces.iter().map(String::as_str).collect(),
    };
    // The clock of the cluster may be a little ahead: what it dates after now is shown.
    let last = if query.focus.is_some() {
        to
    } else {
        UnixMillis::MAX
    };
    let gaps = recorder.watched().gaps(from, to, now);

    let mut changes: Vec<Change> = Vec::new();
    for record in recorder.records() {
        if !is_in(record, &namespaces) {
            continue;
        }
        lines_of(record, now, |change| {
            if (from..=last).contains(&change.at) {
                changes.push(change);
            }
        });
    }
    let first = recorder.watched().first();
    for change in &mut changes {
        change.unseen = !change.exact
            // Before the app ever watched: only the cluster dates it.
            || first.is_none_or(|first| change.at < first - SHORT_MS)
            || gaps
                .iter()
                .any(|gap| change.at >= gap.from && gap.to.is_none_or(|end| change.at < end));
    }
    changes.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
    let cut = changes.len() > CHANGES_MAX;
    changes.truncate(CHANGES_MAX);
    let oldest = if cut {
        changes.last().map_or(from, |change| change.at)
    } else {
        from
    };

    let mut lines: Vec<ChangeLine> = Vec::with_capacity(changes.len() + gaps.len());
    let mut gaps = gaps
        .into_iter()
        .rev()
        .filter(|gap| gap.to.unwrap_or(now) >= oldest)
        .peekable();
    for change in changes {
        while let Some(gap) = gaps.next_if(|gap| gap.to.unwrap_or(now) >= change.at) {
            lines.push(ChangeLine::Gap(gap));
        }
        lines.push(ChangeLine::Change(Box::new(change)));
    }
    lines.extend(gaps.map(ChangeLine::Gap));

    ChangeList {
        at: now,
        from,
        to,
        lines,
        cut,
        followed_since: match recorder.watched().first() {
            Some(first) => (first > from).then_some(first),
            // Not watched yet at all.
            None => Some(now),
        },
        external_secrets_only_before: recorder
            .external_secrets_only_before()
            .filter(|until| *until > from),
        current: current.filter(|_| query.focus.is_some()),
        query,
    }
}

/// The failure recorded the focus is about: the one of its object that lasts at that time,
/// else the one that started the closest to it.
fn failure_of<'a>(
    recorder: &'a ChangeRecorder,
    focus: &ChangeFocus,
    now: UnixMillis,
) -> Option<&'a ChangeRecord> {
    recorder
        .records()
        .filter(|record| {
            record.object == focus.object
                && matches!(
                    record.change,
                    Recorded::Failing { .. } | Recorded::NotReady { .. }
                )
        })
        .filter_map(|record| {
            // The issue list may date a failure a little before the app saw it.
            let from = record.at - FOCUS_BEFORE_MS;
            let distance = (from..=record.last_at(now))
                .contains(&focus.at)
                .then(|| focus.at.abs_diff(record.at))?;
            Some((distance, record))
        })
        .min_by_key(|(distance, record)| (*distance, std::cmp::Reverse(record.id)))
        .map(|(_, record)| record)
}

/// Whether a record is of one of `namespaces` (none: all of them). What has no namespace
/// is in all of them, and an Application is in the one it deploys to as well.
fn is_in(record: &ChangeRecord, namespaces: &[&str]) -> bool {
    if namespaces.is_empty() {
        return true;
    }
    let ObjectKey { namespace, .. } = &record.object;
    match namespace.as_deref() {
        None => true,
        Some(own) => {
            namespaces.contains(&own)
                || record
                    .deploys_to
                    .as_deref()
                    .is_some_and(|to| namespaces.contains(&to))
        }
    }
}

/// The lines of one record: one, or two for a failure that lasted and is over.
fn lines_of(record: &ChangeRecord, now: UnixMillis, mut give: impl FnMut(Change)) {
    let line = |end: bool, at: UnixMillis, exact: bool, what: ChangeWhat| Change {
        id: ChangeId {
            record: record.id,
            end,
        },
        at,
        exact,
        unseen: false,
        object: record.object.clone(),
        kind: record.kind.clone(),
        deploys_to: record.deploys_to.clone(),
        what,
    };
    let end = record.change.end();
    let long = end.is_some_and(|end| end.recovered && end.at - record.at >= SHORT_MS);
    // A failure without a line for its end says how long it lasted.
    let lasted = end.filter(|_| !long).map(|end| end.at - record.at);
    let what = match &record.change {
        Recorded::Version {
            number,
            image,
            before,
        } => ChangeWhat::Version {
            number: *number,
            image: image.clone(),
            before: before.clone(),
        },
        Recorded::Synced {
            revision,
            automated,
        } => ChangeWhat::Synced {
            revision: revision.clone(),
            automated: *automated,
        },
        Recorded::SyncFailed {
            revision,
            automated,
        } => ChangeWhat::SyncFailed {
            revision: revision.clone(),
            automated: *automated,
        },
        Recorded::Failing { pods, reasons, .. } => {
            let duration = record.last_at(now) - record.at;
            if only_unschedulable(reasons) && duration < SHORT_MS {
                return;
            }
            ChangeWhat::Failing {
                pods: *pods,
                reasons: reasons.clone(),
                lasted,
            }
        }
        Recorded::NotReady { reason, .. } => ChangeWhat::NotReady {
            reason: reason.clone(),
            lasted,
        },
        Recorded::Written { times } => ChangeWhat::Written { times: *times },
        Recorded::Deleted { count, names, .. } => ChangeWhat::Deleted {
            count: *count,
            names: names.clone(),
        },
    };
    let is_pods = matches!(what, ChangeWhat::Failing { .. });
    give(line(false, record.at, record.exact, what));
    if let Some(end) = end.filter(|_| long) {
        let after = end.at - record.at;
        let what = if is_pods {
            ChangeWhat::Recovered { after }
        } else {
            ChangeWhat::Ready { after }
        };
        give(line(true, end.at, end.exact, what));
    }
}
