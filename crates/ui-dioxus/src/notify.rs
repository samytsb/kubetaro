//! The notifications of the new problems (`docs/behaviour.md`, I8): what they say, and how
//! the system shows them.
//!
//! kd-shell decides which issue is worth one, and when ([`kd_shell::issue_news`]); it asks
//! [`SystemNotifier`] on the engine thread, so what this module knows of the window (is it
//! in front, in which language) is kept outside the UI state: the UI loop waits for the page
//! to draw, and a covered window draws nothing.
//!
//! A notification holds the kind, the name and the namespace of the cause and the title of
//! the issue, as the Issues screen writes it: never a message of the cluster, a line of a
//! log, or a value.
//!
//! # Systems
//!
//! - **macOS**: `NSUserNotificationCenter`. Apple replaced it in macOS 11 and still answers
//!   to it; its successor is not in the dependency tree and refuses an app without a
//!   signature. It works from the bundle only: a binary started on its own has no
//!   identifier, and the system no name to show ([`supported`]). A click brings the app
//!   forward; which notification was clicked is told to an Objective-C delegate only, which
//!   needs `unsafe`.
//! - **Linux, Windows**: nothing yet. Both want the app registered first (a `.desktop` file
//!   named after its id, a shortcut in the Start menu).
//!
//! Where the system is not supported the switch is not shown.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use kd_api::UnixMillis;
use kd_api::issues::Issue;
use kd_catalog::notify::keys;
use kd_catalog::{Catalog, Locale};
use kd_shell::IssueNotifier;
use kd_shell::settings::PreferencesWriter;

use crate::keys::Effect;
use crate::launch::WINDOW_TITLE;
use crate::state::UiState;

/// How many problems a notification of several names.
pub const NAMED: usize = 3;

/// Whether the window is in front. True until the window says otherwise.
static IN_FRONT: AtomicBool = AtomicBool::new(true);

/// The language of the app.
static LANGUAGE: Mutex<Locale> = Mutex::new(Locale::En);

/// The window came in front, or left.
pub fn set_in_front(in_front: bool) {
    IN_FRONT.store(in_front, Ordering::Relaxed);
}

/// The app speaks `language` from now on.
pub fn speak(language: Locale) {
    *LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner) = language;
}

/// The catalog of the notifications, in the language of the app.
fn catalog() -> Catalog {
    Catalog::new(*LANGUAGE.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Whether this system can show the notifications of this process.
pub fn supported() -> bool {
    system::supported()
}

/// Who shows the notifications, for the host; `None` where the system is not supported.
/// `preferences` holds the switch.
pub fn notifier(preferences: Option<&PreferencesWriter>) -> Option<Arc<dyn IssueNotifier>> {
    let preferences = preferences.filter(|_| supported())?.clone();
    Some(Arc::new(SystemNotifier { preferences }))
}

/// Shows the new problems as notifications of the system.
#[derive(Debug)]
struct SystemNotifier {
    preferences: PreferencesWriter,
}

impl IssueNotifier for SystemNotifier {
    fn listening(&self) -> bool {
        !IN_FRONT.load(Ordering::Relaxed) && self.preferences.current().notifications
    }

    fn notify(&self, issues: Vec<Issue>, now: UnixMillis) {
        if let Some(notice) = notice(&catalog(), &issues, now) {
            deliver(notice);
        }
    }
}

/// What a notification says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Its first line.
    pub title: String,
    /// The text under it.
    pub body: String,
}

/// The notification of `issues`, the worst first; `None` when there is none.
///
/// One issue: where it is ("Pod · payments"), then its title as the Issues screen writes
/// it, which the system wraps where it would cut a first line. Several: how many, then the
/// first [`NAMED`] of them.
pub fn notice(catalog: &Catalog, issues: &[Issue], now: UnixMillis) -> Option<Notice> {
    match issues {
        [] => None,
        [issue] => {
            let key = &issue.cause.key;
            let kind = issue.cause.kind.as_str();
            let body = crate::issues::title(catalog, issue, now);
            let place = if body.contains(crate::text::display_safe(&key.name).as_ref()) {
                key.namespace.clone()
            } else {
                // The sentence of a root cause may not name its object.
                Some(crate::issues::qualified(key))
            };
            let title = match place {
                Some(place) => format!("{kind} · {}", crate::text::display_safe(&place)),
                None => kind.to_string(),
            };
            Some(Notice { title, body })
        }
        several => {
            let count = u64::try_from(several.len()).unwrap_or(u64::MAX);
            let mut body = several
                .iter()
                .take(NAMED)
                .map(|issue| {
                    let name = crate::issues::qualified(&issue.cause.key);
                    format!("{} {name}", issue.cause.kind.as_str())
                })
                .collect::<Vec<_>>()
                .join(", ");
            if several.len() > NAMED {
                body.push('…');
            }
            Some(Notice {
                title: catalog.text_count(keys::SEVERAL, count, &[]),
                body,
            })
        }
    }
}

/// Turns the switch of the "⋯" menu on or off; the menu stays open.
pub fn toggle(ui: &mut UiState) -> Vec<Effect> {
    let Some(on) = ui.notifications.as_mut() else {
        return Vec::new();
    };
    *on = !*on;
    vec![Effect::SaveNotifications(*on)]
}

/// Saves the switch. Turned on, a first notification says what the next ones will: the
/// system asks for its permission now, and not at the first problem.
pub fn save(preferences: Option<&PreferencesWriter>, on: bool) {
    if let Some(writer) = preferences {
        // Written on a thread of its own; a failure is logged there.
        let _ = writer.set_notifications(on);
    }
    if on {
        deliver(Notice {
            title: WINDOW_TITLE.to_string(),
            body: catalog().text(keys::TURNED_ON),
        });
    }
}

/// Gives `notice` to the system, on a thread of its own: the callers never wait for it.
fn deliver(notice: Notice) {
    if !supported() {
        return;
    }
    // Without a thread there is no notification: the issue stays on its screen.
    let _ = std::thread::Builder::new()
        .name("kd-notify".to_string())
        .spawn(move || system::deliver(&notice));
}

#[cfg(target_os = "macos")]
mod system {
    // Deprecated since macOS 11 and still answered: the module documentation says why it is
    // used all the same.
    #![allow(deprecated)]

    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSBundle, NSString, NSUserNotification, NSUserNotificationCenter};

    use super::Notice;

    /// The process runs from the bundle of the app: without an identifier there is no
    /// notification center.
    pub fn supported() -> bool {
        autoreleasepool(|_| NSBundle::mainBundle().bundleIdentifier().is_some())
    }

    /// Both classes may be used from any thread (their documentation says so). No sound.
    pub fn deliver(notice: &Notice) {
        autoreleasepool(|_| {
            let notification = NSUserNotification::new();
            notification.setTitle(Some(&NSString::from_str(&notice.title)));
            notification.setInformativeText(Some(&NSString::from_str(&notice.body)));
            NSUserNotificationCenter::defaultUserNotificationCenter()
                .deliverNotification(&notification);
        });
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use super::Notice;

    pub fn supported() -> bool {
        false
    }

    pub fn deliver(_notice: &Notice) {}
}

#[cfg(test)]
mod tests {
    use kd_api::issues::{IssueReason, IssueSeverity};

    use super::*;
    use crate::fixture::ESO_NOW as NOW;
    use crate::fixture::fleet::issue;

    fn said(locale: Locale, issues: &[Issue]) -> (String, String) {
        let catalog = Catalog::english_utc().with_locale(locale);
        let notice = notice(&catalog, issues, NOW).expect("a notification");
        (notice.title, notice.body)
    }

    fn pod(name: &str) -> Issue {
        issue(IssueReason::CrashLoopBackOff, "Pod", "payments", name)
    }

    #[test]
    fn one_problem_says_where_it_is_and_what_is_broken() {
        let issues = [pod("api-7f9c4d-x2x9p")];
        let catalog = Catalog::french_utc();
        let title = crate::issues::title(&catalog, &issues[0], NOW);
        assert!(title.contains("api-7f9c4d-x2x9p"), "{title}");
        assert_eq!(
            said(Locale::Fr, &issues),
            ("Pod · payments".to_string(), title)
        );
        // An object of the cluster has no namespace.
        let node = issue(IssueReason::NodeNotReady, "Node", "", "node-2");
        let (title, body) = said(Locale::En, &[node]);
        assert_eq!(title, "Node");
        assert!(body.contains("node-2"), "{body}");
    }

    /// The sentence of a root cause may name something else: the object is in the title.
    #[test]
    fn the_object_is_always_named() {
        let mut cause = issue(IssueReason::ChainCause, "SecretStore", "checkout", "aws-sm");
        cause.facts.chain_rule = Some(kd_api::Code::GenericEngineOffline);
        let (title, body) = said(Locale::En, &[cause]);
        assert!(!body.contains("aws-sm"), "{body}");
        assert_eq!(title, "SecretStore · checkout/aws-sm");
    }

    #[test]
    fn several_problems_are_counted_and_the_first_ones_named() {
        let mut issues = vec![
            pod("api-0"),
            issue(IssueReason::NodeNotReady, "Node", "", "node-2"),
        ];
        assert_eq!(
            said(Locale::Fr, &issues),
            (
                "2 nouveaux problèmes".to_string(),
                "Pod payments/api-0, Node node-2".to_string()
            )
        );
        issues.extend([pod("api-1"), pod("api-2")]);
        assert_eq!(
            said(Locale::En, &issues),
            (
                "4 new issues".to_string(),
                "Pod payments/api-0, Node node-2, Pod payments/api-1…".to_string()
            )
        );
        assert_eq!(notice(&Catalog::english_utc(), &[], NOW), None);
    }

    /// Neither a message of the cluster nor anything but the names and the title.
    #[test]
    fn a_message_of_the_cluster_is_never_in_a_notification() {
        use IssueReason::*;
        for reason in [
            SecretStoreDenied,
            SecretStoreNotReady,
            ExternalSecretFailing,
            ExternalSecretLate,
            CrashLoopBackOff,
            ImagePull,
            CannotStart,
            ContainerFailed,
            Evicted,
            Unschedulable,
            DeploymentUnavailable,
            NodeNotReady,
            ClaimPending,
            VolumeNearlyFull,
            CertificateNotReady,
            CertificateNeverIssued,
            CertificateRenewalOverdue,
            CertificateExpired,
            CertificateExpiring,
            ApplicationDegraded,
            ApplicationMissing,
            ApplicationOutOfSync,
            ApplicationProgressing,
            ApplicationSuspended,
            ChainCause,
            Unknown,
        ] {
            let mut one = issue(reason, "Secret", "payments", "db-password");
            one.severity = IssueSeverity::Critical;
            one.cause.message = Some("token=hunter2 rejected".to_string());
            let mut other = pod("api-0");
            other.cause.message = Some("panic: hunter2".to_string());
            for locale in Locale::ALL {
                for issues in [vec![one.clone()], vec![one.clone(), other.clone()]] {
                    let (title, body) = said(locale, &issues);
                    assert!(
                        !title.contains("hunter2") && !body.contains("hunter2"),
                        "{reason:?} in {locale:?}: {title} / {body}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_switch_goes_from_off_to_on_and_back() {
        let mut ui = UiState {
            notifications: Some(false),
            more_menu: true,
            ..UiState::default()
        };
        assert_eq!(toggle(&mut ui), [Effect::SaveNotifications(true)]);
        assert_eq!(ui.notifications, Some(true));
        assert_eq!(toggle(&mut ui), [Effect::SaveNotifications(false)]);
        assert_eq!(ui.notifications, Some(false));
        assert!(ui.more_menu, "the menu stays open to show it");
        // No switch where the system shows no notification.
        ui.notifications = None;
        assert!(toggle(&mut ui).is_empty());
        assert_eq!(ui.notifications, None);
    }

    /// A test binary is no bundle: it never shows a notification, and offers none.
    #[test]
    fn a_process_out_of_the_bundle_shows_nothing() {
        assert!(!supported());
        assert!(notifier(None).is_none());
    }
}
