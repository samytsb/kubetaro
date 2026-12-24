//! The content of the Helm release open in the detail, as plain data.
//!
//! The list and the history of the releases come from labels; the chart, the values, the
//! notes and the objects of a revision are in its Secret. "Afficher le contenu" sends ONE
//! [`Command::ReadRelease`] ([`show_click`]): the host reads that Secret with one `GET`
//! and answers [`Event::ReleaseShown`] or [`Event::ReleaseFailed`], and later
//! [`Event::ReleaseHidden`] when the content must go.
//!
//! The rules are those of the values of a Secret ([`crate::secret_values`]): an answer is
//! taken only while that revision is read; the content goes when the detail shows another
//! object ([`forget_elsewhere`]), on "Masquer", on any change of the release, and with the
//! connection. Its texts are [`kd_api::RevealedValue`]s: never in a `Debug` form, a log or
//! an attribute, wiped when dropped, and never sent to the assistant.

use kd_api::helm::{ReleaseContent, ReleaseRevision};
use kd_api::rows::Severity;
use kd_api::secret_values::{HideReason, RevealedValue};
use kd_api::{Code, Command, Event, ObjectKey, Params};

use crate::clipboard::Copied;
use crate::state::UiState;

/// The id of the element that holds the text shown ("Copier" outside macOS copies it from
/// there, so that it never goes into a script).
pub const TEXT_ELEMENT_ID: &str = "kd-release-text";

/// The content of one revision, or its read.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseData {
    /// The release.
    pub release: ObjectKey,
    /// The revision.
    pub revision: u32,
    /// Where it stands.
    pub state: ReleaseState,
}

/// Where the read of a content stands.
#[derive(Debug, Clone, PartialEq)]
pub enum ReleaseState {
    /// The command was sent; the host reads the Secret.
    Reading,
    /// The content (its `Debug` form holds counts only).
    Shown(Box<ReleaseContent>),
    /// The read failed.
    Failed {
        /// Why (`reveal.forbidden`, `protected.offline`, …).
        code: Code,
        /// Its parameters (never a value).
        params: Params,
    },
    /// The host hid the content: the release changed.
    Changed,
}

/// The part of the content shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContentTab {
    /// The values the user set.
    #[default]
    Set,
    /// All the values, the defaults of the chart included.
    All,
    /// The notes of the chart.
    Notes,
    /// The objects of the manifest.
    Objects,
}

impl ContentTab {
    /// The parts, in order.
    pub const ALL: [ContentTab; 4] = [
        ContentTab::Set,
        ContentTab::All,
        ContentTab::Notes,
        ContentTab::Objects,
    ];

    /// The text of the part in `content`; `None` when it is empty, or not a text.
    pub fn text(self, content: &ReleaseContent) -> Option<&RevealedValue> {
        match self {
            ContentTab::Set => content.user_values.as_ref(),
            ContentTab::All => content.all_values.as_ref(),
            ContentTab::Notes => content.notes.as_ref(),
            ContentTab::Objects => None,
        }
    }
}

/// What the UI owns about the content: the part chosen (kept from one revision to the
/// next, to compare them), and the "Copié" note.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReleaseUi {
    /// The part shown.
    pub tab: ContentTab,
    /// The part last copied, and whether the clipboard clears by itself.
    pub copied: Option<(ContentTab, bool)>,
}

/// "Afficher le contenu" of `revision` clicked: the command to send; `None` while the
/// click guard of a detail just opened runs.
pub fn show_click(ui: &UiState, release: &ObjectKey, revision: u32) -> Option<Command> {
    (!ui.detail_click_guarded()).then(|| Command::ReadRelease {
        release: release.clone(),
        revision,
    })
}

/// The read of `revision` of `release` was sent to the host.
pub fn sent(
    data: &mut Option<ReleaseData>,
    ui: &mut ReleaseUi,
    release: &ObjectKey,
    revision: u32,
) {
    ui.copied = None;
    *data = Some(ReleaseData {
        release: release.clone(),
        revision,
        state: ReleaseState::Reading,
    });
}

/// "Masquer" clicked: the content goes now. Returns the command that tells the host.
pub fn hide_click(data: &mut Option<ReleaseData>, ui: &mut ReleaseUi) -> Command {
    *data = None;
    ui.copied = None;
    Command::HideRelease
}

/// Folds one event of the host.
pub fn apply(data: &mut Option<ReleaseData>, event: Event) {
    match event {
        Event::ReleaseShown {
            release,
            revision,
            content,
        } => answer(data, &release, revision, ReleaseState::Shown(content)),
        Event::ReleaseFailed {
            release,
            revision,
            code,
            params,
        } => answer(
            data,
            &release,
            revision,
            ReleaseState::Failed { code, params },
        ),
        Event::ReleaseHidden { release, reason } => {
            let Some(ours) = data.as_mut().filter(|data| data.release == release) else {
                return;
            };
            match reason {
                HideReason::Changed => ours.state = ReleaseState::Changed,
                // The echo of a "Masquer" already applied: a new read may be on its way.
                HideReason::Asked if ours.state == ReleaseState::Reading => {}
                HideReason::Asked | HideReason::Navigation | HideReason::SessionEnded => {
                    *data = None;
                }
            }
        }
        _ => {}
    }
}

/// Takes the answer of the read under way of that revision; any other is dropped.
fn answer(data: &mut Option<ReleaseData>, release: &ObjectKey, revision: u32, state: ReleaseState) {
    if let Some(data) = data.as_mut().filter(|data| {
        &data.release == release && data.revision == revision && data.state == ReleaseState::Reading
    }) {
        data.state = state;
    }
}

/// Drops the content of a release the detail no longer shows. Returns whether the host
/// must be told ([`Command::HideRelease`]).
pub fn forget_elsewhere(ui: &mut UiState, data: &mut Option<ReleaseData>) -> bool {
    let open = ui.detail.as_ref().map(|detail| &detail.key);
    if data.as_ref().is_none_or(|data| Some(&data.release) == open) {
        return false;
    }
    let tell_host = matches!(
        data.take().map(|data| data.state),
        Some(ReleaseState::Reading | ReleaseState::Shown(_))
    );
    ui.release = ReleaseUi::default();
    tell_host
}

/// What "Copier" of the part `tab` says ([`crate::secret_values::copy_note`]).
pub fn copy_note(tab: ContentTab, copied: Copied) -> Option<(ContentTab, bool)> {
    match copied {
        Copied::ClearedLater => Some((tab, true)),
        Copied::Unsupported => Some((tab, false)),
        Copied::Failed => None,
    }
}

/// The severity of a past or present revision, for its dot: the one of the core for the
/// latest, else only a failure says something.
pub fn revision_severity(revision: &ReleaseRevision) -> Severity {
    match revision.status.as_str() {
        "deployed" => Severity::Healthy,
        "failed" => Severity::Failing,
        "uninstalling" => Severity::Progressing,
        status if status.starts_with("pending-") => Severity::Progressing,
        _ => Severity::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{DetailUi, Region};
    use kd_api::detail::DetailTab;
    use kd_api::helm::release_key;

    fn content() -> Box<ReleaseContent> {
        Box::new(crate::fixture::helm::content())
    }

    fn shown(name: &str, revision: u32) -> Event {
        Event::ReleaseShown {
            release: release_key("shop", name),
            revision,
            content: content(),
        }
    }

    fn state(data: &Option<ReleaseData>) -> Option<&ReleaseState> {
        data.as_ref().map(|data| &data.state)
    }

    #[test]
    fn only_the_read_under_way_takes_its_answer() {
        let mut data = None;
        let mut ui = ReleaseUi::default();
        apply(&mut data, shown("web", 3));
        assert_eq!(data, None, "nobody asked");
        sent(&mut data, &mut ui, &release_key("shop", "web"), 3);
        apply(&mut data, shown("web", 2));
        apply(&mut data, shown("api", 3));
        assert_eq!(state(&data), Some(&ReleaseState::Reading));
        apply(&mut data, shown("web", 3));
        assert!(matches!(state(&data), Some(ReleaseState::Shown(_))));
        assert!(!format!("{data:?}").contains(crate::fixture::helm::WITNESS));
    }

    #[test]
    fn a_hide_applies_to_its_own_release() {
        let hidden = |name: &str, reason| Event::ReleaseHidden {
            release: release_key("shop", name),
            reason,
        };
        let mut data = None;
        let mut ui = ReleaseUi::default();
        sent(&mut data, &mut ui, &release_key("shop", "web"), 3);
        apply(&mut data, hidden("api", HideReason::SessionEnded));
        apply(&mut data, hidden("web", HideReason::Asked));
        assert_eq!(state(&data), Some(&ReleaseState::Reading));
        apply(&mut data, shown("web", 3));
        apply(&mut data, hidden("web", HideReason::Changed));
        assert_eq!(state(&data), Some(&ReleaseState::Changed));
        apply(&mut data, hidden("web", HideReason::SessionEnded));
        assert_eq!(data, None);
    }

    #[test]
    fn leaving_the_release_drops_its_content_and_tells_the_host() {
        let release = release_key("shop", "web");
        let mut ui = UiState {
            detail: Some(DetailUi::new(
                release.clone(),
                DetailTab::Overview,
                Region::Table,
            )),
            ..UiState::default()
        };
        let mut data = None;
        sent(&mut data, &mut ui.release, &release, 3);
        apply(&mut data, shown("web", 3));
        ui.release.tab = ContentTab::Notes;
        assert!(!forget_elsewhere(&mut ui, &mut data));
        assert!(data.is_some());
        ui.detail = None;
        assert!(forget_elsewhere(&mut ui, &mut data));
        assert_eq!(data, None);
        assert_eq!(ui.release, ReleaseUi::default());
        assert!(!forget_elsewhere(&mut ui, &mut data));
    }
}
