//! The bounded channel from the core to the UI, and what happens when it is full.
//!
//! The engine never blocks on the UI. When the channel is full:
//! - a view notification is merged into a [`Event::Resync`] for each (kind, namespace)
//!   whose deltas it carried. The UI then reads the published view again: views live in
//!   [`kd_api::ViewCell`]s, so the data it reads is always the latest;
//! - a chain, an ESO summary, a detail or an overview update is kept pending, and a
//!   newer one replaces it:
//!   only the latest is ever sent;
//! - notices are kept in order.
//!
//! Pending items are sent before anything newer, Resyncs first, so the UI never applies
//! a newer event and then an older one: stale data is never shown as live.

use std::collections::{BTreeSet, VecDeque};

use crossbeam_channel::{Sender, TrySendError};
use kd_api::changes::ChangeList;
use kd_api::charts::{EsoHistory, EsoKpis, EsoSegments};
use kd_api::issues::IssueList;
use kd_api::overview::{OverviewSeries, OverviewSummary};
use kd_api::{
    ChainDocument, Code, DetailView, Event, EventMessage, Generation, Kind, Params, Scope,
};

/// Above this number of pending namespaces of one kind, they are merged into one
/// Resync of the whole kind.
pub const MAX_RESYNC_NAMESPACES_PER_KIND: usize = 16;

/// Whether an event reached the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// The event is in the channel (or the UI is gone: nothing to keep).
    Yes,
    /// The channel is full; the event was handed back.
    Full,
}

/// The core side of the event channel.
#[derive(Debug)]
pub(crate) struct Outbox {
    sender: Sender<EventMessage>,
    /// Scopes whose view notifications were merged, to send as Resyncs.
    resyncs: BTreeSet<Scope>,
    /// Notices not sent yet, oldest first.
    notices: VecDeque<(Code, Params)>,
    /// The latest ESO summary not sent yet.
    summary: Option<(EsoKpis, EsoSegments)>,
    /// The latest chain not sent yet.
    chain: Option<ChainDocument>,
    /// The latest detail view not sent yet.
    detail: Option<DetailView>,
    /// The latest overview summary not sent yet.
    overview_summary: Option<OverviewSummary>,
    /// The latest overview series not sent yet.
    overview_series: Option<OverviewSeries>,
    /// The latest 24 h history of the ExternalSecrets not sent yet.
    eso_history: Option<EsoHistory>,
    /// The latest issue list not sent yet.
    issues: Option<IssueList>,
    changes: Option<ChangeList>,
    /// Number of times the channel was found full.
    overflows: u64,
}

impl Outbox {
    /// An outbox that sends on `sender`.
    pub(crate) fn new(sender: Sender<EventMessage>) -> Self {
        Outbox {
            sender,
            resyncs: BTreeSet::new(),
            notices: VecDeque::new(),
            summary: None,
            chain: None,
            detail: None,
            overview_summary: None,
            overview_series: None,
            eso_history: None,
            issues: None,
            changes: None,
            overflows: 0,
        }
    }

    /// How many times the channel was found full.
    pub(crate) fn overflows(&self) -> u64 {
        self.overflows
    }

    /// Whether anything waits for room in the channel.
    pub(crate) fn has_pending(&self) -> bool {
        !self.resyncs.is_empty()
            || !self.notices.is_empty()
            || self.summary.is_some()
            || self.chain.is_some()
            || self.detail.is_some()
            || self.overview_summary.is_some()
            || self.overview_series.is_some()
            || self.eso_history.is_some()
            || self.issues.is_some()
            || self.changes.is_some()
    }

    /// Announces a new view of `table`. `scopes` are the (kind, namespace) whose deltas
    /// the view carries; they become Resyncs when the notification cannot be sent.
    pub(crate) fn send_view(
        &mut self,
        generation: Generation,
        table: kd_api::TableId,
        scopes: BTreeSet<Scope>,
    ) {
        self.flush(generation);
        if self.has_pending()
            || self.try_send(generation, Event::ViewPublished { table }) == Sent::Full
        {
            for scope in scopes {
                self.add_resync(scope);
            }
        }
    }

    /// Sends a notice, after the pending ones.
    pub(crate) fn send_notice(&mut self, generation: Generation, code: Code, params: Params) {
        self.notices.push_back((code, params));
        self.flush(generation);
    }

    /// Sends a new ESO summary; a pending older one is dropped.
    pub(crate) fn send_summary(
        &mut self,
        generation: Generation,
        kpis: EsoKpis,
        segments: EsoSegments,
    ) {
        self.summary = Some((kpis, segments));
        self.flush(generation);
    }

    /// Sends a new chain; a pending older one is dropped.
    pub(crate) fn send_chain(&mut self, generation: Generation, chain: ChainDocument) {
        self.chain = Some(chain);
        self.flush(generation);
    }

    /// Sends a new detail view; a pending older one is dropped.
    pub(crate) fn send_detail(&mut self, generation: Generation, detail: DetailView) {
        self.detail = Some(detail);
        self.flush(generation);
    }

    /// Drops a detail view not sent yet (the detail was closed or another one opened).
    pub(crate) fn clear_detail(&mut self) {
        self.detail = None;
    }

    /// Sends a new overview summary; a pending older one is dropped.
    pub(crate) fn send_overview_summary(
        &mut self,
        generation: Generation,
        summary: OverviewSummary,
    ) {
        self.overview_summary = Some(summary);
        self.flush(generation);
    }

    /// Sends a new overview series; a pending older one is dropped.
    pub(crate) fn send_overview_series(&mut self, generation: Generation, series: OverviewSeries) {
        self.overview_series = Some(series);
        self.flush(generation);
    }

    /// Sends a new 24 h history of the ExternalSecrets; a pending older one is dropped.
    pub(crate) fn send_eso_history(&mut self, generation: Generation, history: EsoHistory) {
        self.eso_history = Some(history);
        self.flush(generation);
    }

    /// Sends a new issue list; a pending older one is dropped.
    pub(crate) fn send_issues(&mut self, generation: Generation, issues: IssueList) {
        self.issues = Some(issues);
        self.flush(generation);
    }

    /// Drops the issue list not sent yet (the UI unsubscribed).
    pub(crate) fn clear_issues(&mut self) {
        self.issues = None;
    }

    /// Sends the page of what changed; a pending older one is dropped.
    pub(crate) fn send_changes(&mut self, generation: Generation, changes: ChangeList) {
        self.changes = Some(changes);
        self.flush(generation);
    }

    /// Drops the page of what changed not sent yet (the UI unsubscribed).
    pub(crate) fn clear_changes(&mut self) {
        self.changes = None;
    }

    /// Drops the overview events not sent yet (the UI unsubscribed).
    pub(crate) fn clear_overview(&mut self) {
        self.overview_summary = None;
        self.overview_series = None;
    }

    /// Sends what is pending, in order (Resyncs, notices, summary, chain, detail, issues,
    /// overview summary and series, ESO history, changes), until the channel is full.
    pub(crate) fn flush(&mut self, generation: Generation) {
        while let Some(scope) = self.resyncs.pop_first() {
            let event = Event::Resync {
                kind: scope.kind,
                namespace: scope.namespace.clone(),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.resyncs.insert(scope);
                return;
            }
        }
        while let Some((code, params)) = self.notices.pop_front() {
            let event = Event::Notice {
                code,
                params: params.clone(),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.notices.push_front((code, params));
                return;
            }
        }
        if let Some((kpis, segments)) = self.summary.take() {
            let event = Event::EsoSummaryUpdated {
                kpis: kpis.clone(),
                segments,
            };
            if self.try_send(generation, event) == Sent::Full {
                self.summary = Some((kpis, segments));
                return;
            }
        }
        if let Some(chain) = self.chain.take() {
            let event = Event::ChainUpdated {
                chain: Box::new(chain.clone()),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.chain = Some(chain);
                return;
            }
        }
        if let Some(detail) = self.detail.take() {
            let event = Event::DetailUpdated {
                detail: Box::new(detail.clone()),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.detail = Some(detail);
                return;
            }
        }
        // Before the summary, which says what was read.
        if let Some(issues) = self.issues.take() {
            let event = Event::IssuesUpdated {
                issues: Box::new(issues.clone()),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.issues = Some(issues);
                return;
            }
        }
        if let Some(summary) = self.overview_summary.take() {
            let event = Event::OverviewUpdated {
                summary: Box::new(summary.clone()),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.overview_summary = Some(summary);
                return;
            }
        }
        if let Some(series) = self.overview_series.take() {
            let event = Event::OverviewSeriesUpdated {
                series: Box::new(series.clone()),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.overview_series = Some(series);
                return;
            }
        }
        if let Some(history) = self.eso_history.take() {
            let event = Event::EsoHistoryUpdated {
                history: Box::new(history.clone()),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.eso_history = Some(history);
                return;
            }
        }
        if let Some(changes) = self.changes.take() {
            let event = Event::ChangesUpdated {
                changes: Box::new(changes.clone()),
            };
            if self.try_send(generation, event) == Sent::Full {
                self.changes = Some(changes);
            }
        }
    }

    /// Adds a scope to the pending Resyncs, merging narrower scopes into wider ones.
    fn add_resync(&mut self, scope: Scope) {
        let whole_kind = Scope {
            kind: scope.kind,
            namespace: None,
        };
        if self.resyncs.contains(&whole_kind) {
            return;
        }
        if scope.namespace.is_none() {
            self.resyncs.retain(|pending| pending.kind != scope.kind);
            self.resyncs.insert(scope);
            return;
        }
        self.resyncs.insert(scope);
        if self.namespaces_pending(whole_kind.kind) > MAX_RESYNC_NAMESPACES_PER_KIND {
            self.resyncs
                .retain(|pending| pending.kind != whole_kind.kind);
            self.resyncs.insert(whole_kind);
        }
    }

    fn namespaces_pending(&self, kind: Kind) -> usize {
        self.resyncs
            .iter()
            .filter(|pending| pending.kind == kind)
            .count()
    }

    /// Tries to put one event in the channel.
    fn try_send(&mut self, generation: Generation, body: Event) -> Sent {
        match self.sender.try_send(EventMessage { generation, body }) {
            Ok(()) => Sent::Yes,
            Err(TrySendError::Full(_)) => {
                self.overflows = self.overflows.saturating_add(1);
                Sent::Full
            }
            // The UI is gone: nobody will read what is pending.
            Err(TrySendError::Disconnected(_)) => Sent::Yes,
        }
    }
}

#[cfg(test)]
mod tests {
    use crossbeam_channel::bounded;
    use kd_api::TableId;

    use super::*;

    fn scope(kind: Kind, namespace: Option<&str>) -> Scope {
        Scope {
            kind,
            namespace: namespace.map(str::to_string),
        }
    }

    fn generation() -> Generation {
        Generation {
            context_gen: 1,
            view_gen: 1,
        }
    }

    #[test]
    fn a_full_channel_turns_views_into_resyncs() {
        let (sender, receiver) = bounded(1);
        let mut outbox = Outbox::new(sender);
        let payments = BTreeSet::from([scope(Kind::Pod, Some("payments"))]);
        outbox.send_view(generation(), TableId::Pods, payments.clone());
        outbox.send_view(generation(), TableId::Pods, payments);
        assert_eq!(outbox.overflows(), 1);
        assert!(outbox.has_pending());

        let first = receiver.try_recv().unwrap();
        assert_eq!(
            first.body,
            Event::ViewPublished {
                table: TableId::Pods
            }
        );
        outbox.flush(generation());
        let second = receiver.try_recv().unwrap();
        assert_eq!(
            second.body,
            Event::Resync {
                kind: Kind::Pod,
                namespace: Some("payments".to_string())
            }
        );
        assert!(!outbox.has_pending());
    }

    #[test]
    fn many_namespaces_merge_into_the_whole_kind() {
        let (sender, _receiver) = bounded(0);
        let mut outbox = Outbox::new(sender);
        for index in 0..=MAX_RESYNC_NAMESPACES_PER_KIND {
            let namespace = format!("ns-{index}");
            let scopes = BTreeSet::from([scope(Kind::Pod, Some(&namespace))]);
            outbox.send_view(generation(), TableId::Pods, scopes);
        }
        assert_eq!(outbox.resyncs, BTreeSet::from([scope(Kind::Pod, None)]));
    }

    #[test]
    fn only_the_latest_chain_is_kept() {
        let (sender, receiver) = bounded(1);
        let mut outbox = Outbox::new(sender);
        outbox.send_notice(generation(), Code::StoreIo, Params::new());
        let start = kd_api::ObjectKey::namespaced(Kind::Pod, "payments", "api-0");
        let state = crate::model::State::new();
        let first = crate::chain::compute_chain(&state, &start, 1);
        let second = crate::chain::compute_chain(&state, &start, 2);
        outbox.send_chain(generation(), first);
        outbox.send_chain(generation(), second);
        receiver.try_recv().unwrap();
        outbox.flush(generation());
        let Event::ChainUpdated { chain } = receiver.try_recv().unwrap().body else {
            panic!("expected a chain");
        };
        assert_eq!(chain.computed_at, 2);
    }
}
