//! "Copier" of a Secret value.
//!
//! On macOS the value goes to the general pasteboard with the
//! `org.nspasteboard.ConcealedType` marker (clipboard history managers skip it), and
//! the pasteboard is cleared after [`CLIPBOARD_CLEAR_MS`] only if its change count did
//! not move (nothing else was copied since), and also when the app quits. The value is
//! never kept here: only the change count and the time to clear.
//!
//! Elsewhere the OS gives no change count: [`copy_secret`] answers
//! [`Copied::Unsupported`] and the UI copies the text of the value on screen inside the
//! webview, then says the clipboard is not cleared by itself.
//!
//! "Copier la chaîne" copies plain text with [`copy_text`]: on macOS the
//! general pasteboard without the concealed marker and never cleared (the chain holds no
//! Secret value); elsewhere ([`COPIES_IN_WEBVIEW`]) the UI copies an off-screen
//! element of the page inside the webview. The text is never put into a script.
//!
//! Tests never call [`copy_secret`] or [`copy_text`] (they would write the clipboard of
//! the machine); the decision to clear is the pure [`should_clear`].

use std::sync::Mutex;
use std::time::{Duration, Instant};

use kd_api::secret_values::CLIPBOARD_CLEAR_MS;

/// What "Copier" did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    /// On the clipboard, cleared after 30 s if nothing else was copied (macOS).
    ClearedLater,
    /// This OS gives no change count: the UI copies inside the webview, and the
    /// clipboard is not cleared by itself.
    Unsupported,
    /// The clipboard refused the value.
    Failed,
}

/// A copy to clear later: the change count right after the copy, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingClear {
    /// The change count of the pasteboard just after the copy.
    pub change_count: isize,
    /// When to clear it.
    pub due: Instant,
}

/// What to do with a pending clear now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearDecision {
    /// Not yet.
    Wait,
    /// Clear the clipboard: it still holds our copy.
    Clear,
    /// Forget it: something else was copied since (never clear the user's own copy).
    Forget,
}

/// The decision for `pending` at `now`, with the change count `current` (`quitting`:
/// the app quits, the time does not matter).
pub fn should_clear(
    pending: PendingClear,
    current: isize,
    now: Instant,
    quitting: bool,
) -> ClearDecision {
    if current != pending.change_count {
        return ClearDecision::Forget;
    }
    if quitting || now >= pending.due {
        ClearDecision::Clear
    } else {
        ClearDecision::Wait
    }
}

/// The copy waiting to be cleared (one clipboard, one pending copy).
static PENDING: Mutex<Option<PendingClear>> = Mutex::new(None);

fn pending() -> std::sync::MutexGuard<'static, Option<PendingClear>> {
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How long a copied value stays on the clipboard.
pub fn clear_delay() -> Duration {
    Duration::from_millis(u64::try_from(CLIPBOARD_CLEAR_MS).unwrap_or(30_000))
}

/// Puts `text` on the clipboard, marked concealed, and plans its clearing (macOS).
pub fn copy_secret(text: &str) -> Copied {
    match system::write_concealed(text) {
        system::Write::Written(change_count) => {
            *pending() = Some(PendingClear {
                change_count,
                due: Instant::now() + clear_delay(),
            });
            Copied::ClearedLater
        }
        system::Write::Unsupported => Copied::Unsupported,
        system::Write::Failed => Copied::Failed,
    }
}

/// Plain text is copied inside the webview, from an element of the page, on this OS
/// (everything but macOS): [`copy_text`] does nothing there.
pub const COPIES_IN_WEBVIEW: bool = !cfg!(target_os = "macos");

/// Puts `text` on the clipboard as plain text, not concealed and never cleared (macOS):
/// for text that holds no Secret value, such as "Copier la chaîne". A pending clear of a
/// Secret value is then forgotten at its next check (the change count moved), the
/// value being gone from the clipboard already. Returns false when the clipboard refused
/// the text, and always on the systems of [`COPIES_IN_WEBVIEW`].
pub fn copy_text(text: &str) -> bool {
    matches!(system::write_plain(text), system::Write::Written(_))
}

/// Clears the clipboard once its time came, if it still holds our copy. Called at each
/// wake-up of the UI (at least once a second).
pub fn clear_when_due() {
    run_pending(false);
}

/// Clears the clipboard if it still holds our copy (the app quits).
pub fn clear_on_quit() {
    run_pending(true);
}

fn run_pending(quitting: bool) {
    let mut slot = pending();
    let Some(pending_clear) = *slot else {
        return;
    };
    let Some(current) = system::change_count() else {
        *slot = None;
        return;
    };
    match should_clear(pending_clear, current, Instant::now(), quitting) {
        ClearDecision::Wait => {}
        ClearDecision::Clear => {
            system::clear();
            *slot = None;
        }
        ClearDecision::Forget => *slot = None,
    }
}

/// The macOS general pasteboard.
#[cfg(target_os = "macos")]
mod system {
    use kd_api::secret_values::MACOS_CONCEALED_PASTEBOARD_TYPE;
    use objc2_app_kit::NSPasteboard;
    use objc2_foundation::NSString;

    /// The UTI of plain text (`NSPasteboardTypeString`).
    const PLAIN_TEXT_TYPE: &str = "public.utf8-plain-text";

    /// What a write did.
    pub(super) enum Write {
        Written(isize),
        #[allow(dead_code)]
        Unsupported,
        Failed,
    }

    /// Replaces the content of the general pasteboard with `text`, as plain text.
    pub(super) fn write_plain(text: &str) -> Write {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        let value = NSString::from_str(text);
        if !board.setString_forType(&value, &NSString::from_str(PLAIN_TEXT_TYPE)) {
            return Write::Failed;
        }
        Write::Written(board.changeCount())
    }

    pub(super) fn write_concealed(text: &str) -> Write {
        if let failed @ (Write::Failed | Write::Unsupported) = write_plain(text) {
            return failed;
        }
        let board = NSPasteboard::generalPasteboard();
        // The marker of nspasteboard.org: its presence is what history managers read.
        let _ = board.setString_forType(
            &NSString::from_str(""),
            &NSString::from_str(MACOS_CONCEALED_PASTEBOARD_TYPE),
        );
        Write::Written(board.changeCount())
    }

    pub(super) fn change_count() -> Option<isize> {
        Some(NSPasteboard::generalPasteboard().changeCount())
    }

    pub(super) fn clear() {
        NSPasteboard::generalPasteboard().clearContents();
    }
}

/// Other systems: no change count, so nothing is cleared by the app.
#[cfg(not(target_os = "macos"))]
mod system {
    /// What a write did.
    pub(super) enum Write {
        #[allow(dead_code)]
        Written(isize),
        Unsupported,
        #[allow(dead_code)]
        Failed,
    }

    pub(super) fn write_plain(_text: &str) -> Write {
        Write::Unsupported
    }

    pub(super) fn write_concealed(_text: &str) -> Write {
        Write::Unsupported
    }

    pub(super) fn change_count() -> Option<isize> {
        None
    }

    pub(super) fn clear() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_is_cleared_only_if_it_still_holds_the_copy() {
        let now = Instant::now();
        let pending = PendingClear {
            change_count: 41,
            due: now + clear_delay(),
        };
        assert_eq!(should_clear(pending, 41, now, false), ClearDecision::Wait);
        assert_eq!(
            should_clear(pending, 41, now + clear_delay(), false),
            ClearDecision::Clear
        );
        assert_eq!(
            should_clear(pending, 42, now + clear_delay(), false),
            ClearDecision::Forget,
            "the user copied something else: never cleared"
        );
        assert_eq!(should_clear(pending, 41, now, true), ClearDecision::Clear);
        assert_eq!(should_clear(pending, 40, now, true), ClearDecision::Forget);
        assert_eq!(clear_delay(), Duration::from_secs(30));
    }
}
