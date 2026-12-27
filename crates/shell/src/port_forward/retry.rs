//! When a lost forward runs again, and when it does not any more (rule L8 of
//! `docs/behaviour.md`): plain numbers, no clock and no process.

use kd_api::{Code, UnixMillis};

/// The pauses before the runs of an outage; the last one repeats.
const PAUSES_MS: [i64; 6] = [1_000, 2_000, 4_000, 8_000, 16_000, LONGEST_PAUSE_MS];

/// The longest pause.
const LONGEST_PAUSE_MS: i64 = 30_000;

/// How long an outage may last before the forward is given up.
const GIVE_UP_MS: i64 = 5 * 60_000;

/// How long an object may be missing: the Pod of a StatefulSet is deleted, then made
/// again under the same name.
const MISSING_MS: i64 = 10_000;

/// How long a forward stays active before its outage is over: one that is lost again
/// sooner goes on with the longer pauses.
pub(super) const SETTLED_MS: i64 = 10_000;

/// A forward that was active and is not, from its loss until it is active again for
/// [`SETTLED_MS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Outage {
    /// When it was lost.
    pub(super) since: UnixMillis,
    /// When the next run may start.
    pub(super) next_at: UnixMillis,
    ends_at: UnixMillis,
    runs: usize,
    missing_since: Option<UnixMillis>,
    sign_in_refused: bool,
}

impl Outage {
    pub(super) fn new(now: UnixMillis) -> Self {
        Outage {
            since: now,
            next_at: now + PAUSES_MS[0],
            ends_at: now + GIVE_UP_MS,
            runs: 0,
            missing_since: None,
            sign_in_refused: false,
        }
    }

    /// The same outage after a sleep: its pauses and its end count from now.
    pub(super) fn woken(&self, now: UnixMillis) -> Self {
        Outage {
            since: self.since,
            ..Outage::new(now)
        }
    }

    /// The forward was lost, or a run of the outage failed, for `code`. Returns whether
    /// another run may help; it waits until [`Outage::next_at`].
    pub(super) fn failed(&mut self, code: Code, now: UnixMillis) -> bool {
        let pause = PAUSES_MS[self.runs.min(PAUSES_MS.len() - 1)];
        self.next_at = now + pause;
        if code != Code::PortForwardTargetGone {
            self.missing_since = None;
        }
        let refused_before =
            std::mem::replace(&mut self.sign_in_refused, code == Code::PortForwardSignIn);
        match code {
            // The user acts first: another port, a right, a program, a new "Démarrer".
            Code::PortForwardLocalPortBusy
            | Code::PortForwardForbidden
            | Code::PortForwardDenied
            | Code::PortForwardKubectlNotFound
            | Code::PortForwardSpawnFailed
            | Code::PortForwardChanged
            | Code::ProtectedInvalidTarget => false,
            Code::PortForwardTargetGone => {
                now - *self.missing_since.get_or_insert(now) < MISSING_MS
            }
            // The network may still be coming back after a sleep: one more run, late. A
            // plugin that asks the user to log in must not run again and again.
            Code::PortForwardSignIn => {
                self.next_at = now + LONGEST_PAUSE_MS;
                !refused_before
            }
            _ => true,
        }
    }

    /// Nothing may run for now (the app is not connected), or the clock was set back: `elapsed`
    /// does not count.
    pub(super) fn hold(&mut self, elapsed: i64) {
        self.next_at += elapsed;
        self.ends_at += elapsed;
        self.missing_since = self.missing_since.map(|at| at + elapsed);
    }

    /// Whether it lasted too long.
    pub(super) fn is_over(&self, now: UnixMillis) -> bool {
        now >= self.ends_at
    }

    /// For how long the app tried: without what [`Outage::hold`] left out, nor a sleep.
    pub(super) fn tried(&self, now: UnixMillis) -> i64 {
        GIVE_UP_MS - (self.ends_at - now)
    }

    /// A run starts.
    pub(super) fn run(&mut self) {
        self.runs += 1;
    }
}
