//! The `PRAGMA quick_check` of the open store, on its own thread
//! [`STORE_CHECK_DELAY_MS`] after the engine opened it (in the background, after the
//! first display). It reads through its own read-only connection while the engine goes
//! on writing; a damaged file is then renamed and rebuilt by the engine, with the usual
//! notice (`Engine::store_damaged`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use kd_api::UnixMillis;
use kd_core::engine::Engine;
use kd_core::store::{SnapshotStore, StoreError, quick_check_file};

/// Time between the opening of a store and its check.
pub(crate) const STORE_CHECK_DELAY_MS: i64 = 30_000;

/// The check of the engine's store: when it is due, or the thread running it.
#[derive(Debug)]
pub(crate) struct StoreCheck {
    due_at: Option<UnixMillis>,
    running: Option<Receiver<Checked>>,
}

/// What the check thread found.
#[derive(Debug)]
struct Checked {
    path: PathBuf,
    damaged: bool,
}

impl StoreCheck {
    /// The check of a store opened at `now`.
    pub(crate) fn new(now: UnixMillis) -> Self {
        StoreCheck {
            due_at: Some(now + STORE_CHECK_DELAY_MS),
            running: None,
        }
    }

    /// The engine moved to another store at `now`: check that one. The result of a
    /// check still running is dropped.
    pub(crate) fn rearm(&mut self, now: UnixMillis) {
        *self = StoreCheck::new(now);
    }

    /// Starts the check when it is due, and hands a damaged store to the engine.
    pub(crate) fn tick(&mut self, engine: &mut Engine, now: UnixMillis) {
        if let Some(receiver) = &self.running {
            match receiver.try_recv() {
                Ok(checked) => {
                    self.running = None;
                    let same_store = store_path(engine) == Some(checked.path.as_path());
                    if checked.damaged && same_store {
                        tracing::warn!("the store failed its check: it is rebuilt");
                        engine.store_damaged(now);
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.running = None,
            }
            return;
        }
        let Some(due_at) = self.due_at else {
            return;
        };
        // A wall clock that went back does not postpone the check.
        if now < due_at && due_at - now <= STORE_CHECK_DELAY_MS {
            return;
        }
        self.due_at = None;
        let Some(path) = store_path(engine).map(Path::to_path_buf) else {
            return;
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("kd-store-check".to_string())
            .spawn(move || {
                let result = quick_check_file(&path);
                let damaged = matches!(result, Err(StoreError::Corrupt));
                if let Err(error) = &result
                    && !damaged
                {
                    tracing::warn!(code = error.code().as_str(), "the store check did not run");
                }
                let _ = sender.send(Checked { path, damaged });
            });
        match spawned {
            Ok(_) => self.running = Some(receiver),
            Err(_) => tracing::warn!("the store check thread did not start"),
        }
    }
}

/// The file of the engine's store, `None` in memory only.
fn store_path(engine: &Engine) -> Option<&Path> {
    engine.store().and_then(SnapshotStore::path)
}
