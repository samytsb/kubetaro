//! The new problems worth a notification (`docs/behaviour.md`, I8).
//!
//! The engine thread shows [`IssueNews`] the open issues every [`LOOK_EVERY_MS`]; it gives
//! back those to announce, and [`IssueNotifier`] shows them as the system does. The rule
//! lives here and not in the UI, whose loop waits for the page to draw: a window that is
//! covered or minimized draws nothing, just when a notification is of use.
//!
//! # The rule
//!
//! - **What was there is known.** Everything open until [`LEARN_MS`] after the first lists
//!   are complete is learnt without a word: the periodic readings (Deployments, Nodes,
//!   Applications, Certificates) come after the watches. The same after the engine moved to
//!   another partition ([`IssueNews::learn_again`]).
//! - **It must last.** A Critical issue is announced once it has been Critical for
//!   [`CRITICAL_AFTER_MS`], one that needs attention once it has been open for
//!   [`ATTENTION_AFTER_MS`] (a rollout, an Application about to be synced). Away for less
//!   than [`BRIEF_MS`], an issue has not left.
//! - **Once per object.** An issue is known by its object, not by its reason: a Pod that
//!   goes from `Error` to `CrashLoopBackOff` is one problem. It is announced again only when
//!   it becomes Critical for another reason, or when it comes back after [`QUIET_MS`]
//!   without a problem.
//! - **Once per root cause.** An issue whose merged issues were all announced says nothing
//!   new, and the issues of an announced cause are known if they split again.
//! - **One at a time.** What is due at the same look makes one notification, and the next
//!   one waits [`GAP_MS`]: what became due meanwhile, and is still open, makes one too.
//! - **Not in front.** While nobody listens (the window is in front, the switch is off),
//!   what is due counts as seen: it is not announced later.

use std::collections::HashMap;
use std::fmt::Debug;

use kd_api::issues::{Issue, IssueId, IssueSeverity};
use kd_api::time::{DurationMillis, UnixMillis};

/// Time between two looks at the open issues.
pub const LOOK_EVERY_MS: DurationMillis = 5_000;

/// How long after the first lists are complete the open issues are learnt.
pub const LEARN_MS: DurationMillis = 2 * 60_000;

/// How long an issue has been Critical when it is announced.
pub const CRITICAL_AFTER_MS: DurationMillis = 60_000;

/// How long an issue that needs attention has been open when it is announced.
pub const ATTENTION_AFTER_MS: DurationMillis = 5 * 60_000;

/// An issue not announced yet that is away for less has not left.
pub const BRIEF_MS: DurationMillis = 60_000;

/// An announced issue that comes back sooner is the same one.
pub const QUIET_MS: DurationMillis = 30 * 60_000;

/// Shortest time between two notifications.
pub const GAP_MS: DurationMillis = 5 * 60_000;

/// Shows the notifications of the system. Called on the engine thread: it never blocks.
pub trait IssueNotifier: Send + Sync + Debug {
    /// Whether a notification would be shown now: the user turned them on, and the window
    /// is not in front.
    fn listening(&self) -> bool;

    /// Shows one notification for `issues` (never empty), the worst first.
    fn notify(&self, issues: Vec<Issue>, now: UnixMillis);
}

/// What is remembered of an object that has, or had, an open issue.
#[derive(Debug, Clone)]
struct Seen {
    /// Since when it has an open issue.
    first: UnixMillis,
    /// Since when that issue is Critical.
    critical: Option<UnixMillis>,
    /// Since when it has none any more.
    gone: Option<UnixMillis>,
    /// The issue it was announced (or learnt) with.
    told: Option<(IssueId, IssueSeverity)>,
}

/// Finds the issues to announce among the open ones.
#[derive(Debug, Clone, Default)]
pub struct IssueNews {
    /// When the lists of this engine were first complete.
    ready: Option<UnixMillis>,
    /// When it last looked.
    looked: Option<UnixMillis>,
    /// When it last gave issues to announce.
    announced: Option<UnixMillis>,
    objects: HashMap<String, Seen>,
}

/// Whether `at` is less than `span` before `now` (a clock set back is not).
fn within(at: UnixMillis, span: DurationMillis, now: UnixMillis) -> bool {
    (0..span).contains(&(now - at))
}

/// The object part of an id: `Deployment:checkout/api` of
/// `Deployment:checkout/api#crash_loop_back_off`.
fn object(id: &IssueId) -> &str {
    id.as_str()
        .rsplit_once('#')
        .map_or(id.as_str(), |(object, _)| object)
}

/// The ids of an issue: its own, then those merged into it.
fn ids(issue: &Issue) -> impl Iterator<Item = &IssueId> {
    std::iter::once(&issue.id).chain(&issue.members)
}

impl IssueNews {
    /// Whether it is time to look at the open issues.
    pub fn due(&self, now: UnixMillis) -> bool {
        self.looked
            .is_none_or(|looked| !within(looked, LOOK_EVERY_MS, now))
    }

    /// The engine moved to another partition: what it finds there is learnt.
    pub fn learn_again(&mut self) {
        self.ready = None;
    }

    /// Looks at the `open` issues (Critical and Needs attention, the worst first) and
    /// returns those to announce in one notification. `loaded`: the lists are complete.
    pub fn look(
        &mut self,
        open: &[Issue],
        loaded: bool,
        listening: bool,
        now: UnixMillis,
    ) -> Vec<Issue> {
        self.looked = Some(now);
        if self.ready.is_none() && loaded {
            self.ready = Some(now);
        }
        let Some(ready) = self.ready else {
            return Vec::new();
        };
        self.remember(open, now);
        if within(ready, LEARN_MS, now) {
            open.iter().for_each(|issue| self.tell(issue));
            return Vec::new();
        }
        let waiting = listening
            && self
                .announced
                .is_some_and(|announced| within(announced, GAP_MS, now));
        let mut news = Vec::new();
        for issue in open {
            if self.known(issue) {
                self.spread(issue);
            } else if self.lasted(issue, now) && !waiting {
                self.tell(issue);
                if listening {
                    news.push(issue.clone());
                }
            }
        }
        if !news.is_empty() {
            self.announced = Some(now);
        }
        news
    }

    /// Forgets the objects that have been without an issue for long enough, then notes
    /// which ones have one now.
    fn remember(&mut self, open: &[Issue], now: UnixMillis) {
        self.objects.retain(|_, seen| {
            let kept = if seen.told.is_some() {
                QUIET_MS
            } else {
                BRIEF_MS
            };
            seen.gone.is_none_or(|gone| within(gone, kept, now))
        });
        // An object may have two issues (two reasons): the worst counts.
        let mut present: HashMap<&str, IssueSeverity> = HashMap::new();
        for issue in open {
            for id in ids(issue) {
                let worst = present.entry(object(id)).or_insert(issue.severity);
                *worst = (*worst).max(issue.severity);
            }
        }
        for (object, seen) in &mut self.objects {
            if !present.contains_key(object.as_str()) {
                seen.gone.get_or_insert(now);
            }
        }
        for (object, severity) in present {
            let seen = self.objects.entry(object.to_string()).or_insert(Seen {
                first: now,
                critical: None,
                gone: None,
                told: None,
            });
            seen.gone = None;
            seen.first = seen.first.min(now);
            seen.critical = (severity == IssueSeverity::Critical)
                .then(|| seen.critical.map_or(now, |since| since.min(now)));
        }
    }

    /// The issue the object of `id` was announced with.
    fn told(&self, id: &IssueId) -> Option<&(IssueId, IssueSeverity)> {
        self.objects.get(object(id))?.told.as_ref()
    }

    /// Whether `issue` says nothing new: its object was announced, and it did not become
    /// Critical for another reason since; or it only gathers issues that all were.
    fn known(&self, issue: &Issue) -> bool {
        match self.told(&issue.id) {
            Some((id, severity)) => *severity >= issue.severity || *id == issue.id,
            None => {
                !issue.members.is_empty() && issue.members.iter().all(|id| self.told(id).is_some())
            }
        }
    }

    /// Whether `issue` has been open for long enough, alone or as the issues it gathers.
    fn lasted(&self, issue: &Issue, now: UnixMillis) -> bool {
        let critical = issue.severity == IssueSeverity::Critical;
        let since = ids(issue)
            .filter_map(|id| self.objects.get(object(id)))
            // The issue itself, and what it gathers that was not announced.
            .enumerate()
            .filter(|(position, seen)| *position == 0 || seen.told.is_none())
            .filter_map(|(_, seen)| {
                if critical {
                    seen.critical
                } else {
                    Some(seen.first)
                }
            })
            .min();
        let after = if critical {
            CRITICAL_AFTER_MS
        } else {
            ATTENTION_AFTER_MS
        };
        since.is_some_and(|since| now - since >= after)
    }

    /// `issue` is announced, or learnt: its object and those it gathers are known.
    fn tell(&mut self, issue: &Issue) {
        for id in ids(issue) {
            if let Some(seen) = self.objects.get_mut(object(id))
                && seen
                    .told
                    .as_ref()
                    .is_none_or(|(_, severity)| *severity < issue.severity)
            {
                seen.told = Some((id.clone(), issue.severity));
            }
        }
    }

    /// `issue` is known: what it gathers since is known too.
    fn spread(&mut self, issue: &Issue) {
        for id in ids(issue) {
            if let Some(seen) = self.objects.get_mut(object(id)) {
                seen.told
                    .get_or_insert_with(|| (id.clone(), issue.severity));
            }
        }
    }
}

#[cfg(test)]
mod tests;
