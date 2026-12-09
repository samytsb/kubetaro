//! The LIST scheduler shared by every watch of a context: at most
//! [`super::MAX_CONCURRENT_LISTS`] lists in flight, the visible view first.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::oneshot;

/// Which lists go first (the visible view first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ListPriority {
    /// A kind of the view on screen.
    Visible,
    /// Everything else.
    Background,
}

/// Whether the API server accepts streaming lists, as learnt by the watches of the
/// context (stored in an `AtomicU8`).
const STREAMING_UNKNOWN: u8 = 0;
/// A streaming list was refused (400 or 422) or ended without its final bookmark.
const STREAMING_REFUSED: u8 = 1;

/// Limits the LIST requests in flight, shared by every watch of a context.
///
/// A permit is taken for each LIST page (and for the initial phase of a streaming
/// list) and given back when the [`ListPermit`] is dropped. When no permit is free,
/// waiters queue: every [`ListPriority::Visible`] waiter is served before any
/// [`ListPriority::Background`] one, each queue in arrival order.
pub struct ListScheduler {
    max_in_flight: usize,
    shared: Arc<Mutex<Slots>>,
    streaming: AtomicU8,
}

/// The state behind the scheduler lock.
#[derive(Default)]
struct Slots {
    in_flight: usize,
    visible: VecDeque<oneshot::Sender<ListPermit>>,
    background: VecDeque<oneshot::Sender<ListPermit>>,
}

impl Slots {
    /// The next waiter: visible ones first.
    fn pop_waiter(&mut self) -> Option<oneshot::Sender<ListPermit>> {
        self.visible
            .pop_front()
            .or_else(|| self.background.pop_front())
    }
}

/// A permit to send one LIST page; released on drop.
pub struct ListPermit {
    /// `None` once released, or for a permit that a gone waiter never received.
    shared: Option<Arc<Mutex<Slots>>>,
}

/// Locks the slots. A panic while holding this short lock cannot leave the counters
/// half-updated, so a poisoned lock is used as is.
fn lock(shared: &Mutex<Slots>) -> MutexGuard<'_, Slots> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl ListScheduler {
    /// A scheduler with at most `max_in_flight` lists ([`super::MAX_CONCURRENT_LISTS`]).
    /// Zero is taken as one, so that lists always make progress.
    pub fn new(max_in_flight: usize) -> Self {
        ListScheduler {
            max_in_flight: max_in_flight.max(1),
            shared: Arc::new(Mutex::new(Slots::default())),
            streaming: AtomicU8::new(STREAMING_UNKNOWN),
        }
    }

    /// How many permits are held right now (for tests and diagnostics).
    pub fn in_flight(&self) -> usize {
        lock(&self.shared).in_flight
    }

    /// Waits for a permit; [`ListPriority::Visible`] waiters are served first.
    pub async fn acquire(&self, priority: ListPriority) -> ListPermit {
        loop {
            let receiver = {
                let mut slots = lock(&self.shared);
                // A free slot is always handed to a waiter on release, so free slots and
                // waiters never exist at the same time.
                if slots.in_flight < self.max_in_flight {
                    slots.in_flight += 1;
                    return ListPermit {
                        shared: Some(Arc::clone(&self.shared)),
                    };
                }
                let (sender, receiver) = oneshot::channel();
                match priority {
                    ListPriority::Visible => slots.visible.push_back(sender),
                    ListPriority::Background => slots.background.push_back(sender),
                }
                receiver
            };
            // A released permit is sent to us; an error would mean the sender was
            // dropped without a permit, so queue again.
            if let Ok(permit) = receiver.await {
                return permit;
            }
        }
    }

    /// Whether watches should still try a streaming list first.
    pub(crate) fn streaming_list_allowed(&self) -> bool {
        self.streaming.load(Ordering::Relaxed) == STREAMING_UNKNOWN
    }

    /// Remembers that this API server does not serve streaming lists: the next initial
    /// lists of the context are paginated.
    pub(crate) fn note_streaming_list_refused(&self) {
        self.streaming.store(STREAMING_REFUSED, Ordering::Relaxed);
    }
}

impl fmt::Debug for ListScheduler {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ListScheduler")
            .field("max_in_flight", &self.max_in_flight)
            .field("in_flight", &self.in_flight())
            .finish()
    }
}

impl Drop for ListPermit {
    fn drop(&mut self) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        // Hand the slot to the next waiter that is still there, or free it.
        loop {
            let waiter = {
                let mut slots = lock(&shared);
                match slots.pop_waiter() {
                    Some(waiter) => waiter,
                    None => {
                        slots.in_flight = slots.in_flight.saturating_sub(1);
                        return;
                    }
                }
            };
            let permit = ListPermit {
                shared: Some(Arc::clone(&shared)),
            };
            match waiter.send(permit) {
                Ok(()) => return,
                // The waiter stopped waiting: disarm the permit it never got (so that its
                // drop does not release the slot a second time) and try the next one.
                Err(mut unclaimed) => unclaimed.shared = None,
            }
        }
    }
}

impl fmt::Debug for ListPermit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ListPermit")
            .field("held", &self.shared.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn permits_are_limited_and_visible_waiters_go_first() {
        let scheduler = Arc::new(ListScheduler::new(1));
        let first = scheduler.acquire(ListPriority::Background).await;
        assert_eq!(scheduler.in_flight(), 1);

        let order = Arc::new(Mutex::new(Vec::new()));
        let mut tasks = Vec::new();
        for (name, priority) in [
            ("background", ListPriority::Background),
            ("visible", ListPriority::Visible),
        ] {
            let scheduler = Arc::clone(&scheduler);
            let order = Arc::clone(&order);
            tasks.push(tokio::spawn(async move {
                let _permit = scheduler.acquire(priority).await;
                order.lock().unwrap().push(name);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }));
            // Let the task queue before the next one.
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        drop(first);
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(*order.lock().unwrap(), ["visible", "background"]);
        assert_eq!(scheduler.in_flight(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_gone_waiter_does_not_keep_a_slot() {
        let scheduler = Arc::new(ListScheduler::new(1));
        let first = scheduler.acquire(ListPriority::Visible).await;
        let waiting = {
            let scheduler = Arc::clone(&scheduler);
            tokio::spawn(async move {
                let _permit = scheduler.acquire(ListPriority::Visible).await;
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        waiting.abort();
        let _ = waiting.await;
        drop(first);
        assert_eq!(scheduler.in_flight(), 0);
        let _again = scheduler.acquire(ListPriority::Background).await;
        assert_eq!(scheduler.in_flight(), 1);
    }

    #[test]
    fn zero_is_taken_as_one() {
        assert_eq!(ListScheduler::new(0).max_in_flight, 1);
    }
}
