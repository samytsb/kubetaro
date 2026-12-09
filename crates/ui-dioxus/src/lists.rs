//! The list screens (Triage), without drawing: the saved views of each list (the tabs
//! of its main bar, keys `1` to `4`) and the filter tokens of its filter row.
//!
//! # Saved views
//!
//! Each list has "All" and the views its rows can be sorted into, counted by the core
//! from what it already holds (`TableSnapshot::view_counts`, no request):
//!
//! | List | Views after "All" |
//! |---|---|
//! | Pods | Failing, Pending, Restarting ([`ListView::PODS`]) |
//! | External Secrets | Failing, Late ([`ListView::EXTERNAL_SECRETS`]) |
//! | Argo CD, cert-manager, a generic kind | from the hook of the kind in kd-core (`KindView::views`): Degraded, Out of sync, Progressing; Not ready, Expiring; Unavailable, Progressing (Deployments); Failing, Pending (PersistentVolumeClaims); Failing and/or Warning, as the severity of the kind can give them; none otherwise |
//!
//! A list whose only view is "All" has no tabs. A view with no row keeps its tab (its
//! count is 0) and the list says so. The view is sent to the core (`SetView`), which
//! filters with the namespace and the filter text: switching views is a filter change
//! of the core, which takes milliseconds at 50 000 Pods (`tests/views_timing.rs`).
//!
//! # Tokens
//!
//! Everything that filters a list is visible in its filter row: the namespace token
//! (always there, "Namespace any ▾", its × once a namespace is picked), the status
//! token of a view other than "All" (its × goes back to "All"), then the filter text.

use kd_api::resources::KindView;
use kd_api::view::{ListView, TableId};
use kd_api::{Command, Kind};

use crate::keys::{Effect, KeyInput, KeyName};
use crate::state::{Screen, UiState};

/// The saved views of the list of `screen`, "All" first: the fixed views of the Pods and
/// ExternalSecrets lists, or those the core announces for the kind of a generic table
/// (`kind_views`, read from the kind view of that screen). The dashboard has none.
pub fn views(screen: Screen, kind_views: &[ListView]) -> Vec<ListView> {
    let more: &[ListView] = match screen {
        Screen::Issues | Screen::Overview => return Vec::new(),
        Screen::Pods => &ListView::PODS,
        Screen::ExternalSecrets => &ListView::EXTERNAL_SECRETS,
        Screen::Argo | Screen::CertManager | Screen::Kind(_) => kind_views,
    };
    std::iter::once(ListView::All)
        .chain(more.iter().copied().filter(|view| *view != ListView::All))
        .collect()
}

/// The views a generic table announces for `screen`: those of the kind view when it is
/// the kind of that screen (nothing while another kind, or none, is open).
pub fn kind_views(screen: Screen, kind_view: &KindView) -> Vec<ListView> {
    match screen.kind() {
        Some(kind) if kind_view.kind == Some(kind) => kind_view.views.clone(),
        _ => Vec::new(),
    }
}

/// Whether the list of `screen` shows view tabs: it has more views than "All".
pub fn has_tabs(views: &[ListView]) -> bool {
    views.len() > 1
}

/// The saved view of `key` pressed on a list: `1` to `4` by the produced character or
/// by the physical digit key (AZERTY gives `&`, `é`, `"`, `'` without Shift), with no
/// command or Alt modifier. The index is 0 for `1`.
pub fn digit(input: &KeyInput) -> Option<usize> {
    if input.command || input.alt {
        return None;
    }
    let produced = match &input.key {
        KeyName::Char(text) => match text.as_str() {
            "1" => Some(1),
            "2" => Some(2),
            "3" => Some(3),
            "4" => Some(4),
            _ => None,
        },
        _ => None,
    };
    let digit = produced.or(input.digit.filter(|digit| (1..=4).contains(digit)))?;
    Some(usize::from(digit) - 1)
}

/// Shows `view` of the list `table`: its tab at once, then the core filters
/// (`SetView`). Nothing when it is the view shown.
pub fn set_view(ui: &mut UiState, table: TableId, view: ListView) -> Vec<Effect> {
    let state = ui.table_mut(table);
    if state.view == view {
        return Vec::new();
    }
    state.view = view;
    vec![Effect::Send {
        table,
        command: Command::SetView { table, view },
    }]
}

/// The `index`-th view of the list (`1` to `4`): nothing when the list has fewer views.
pub fn set_view_at(
    ui: &mut UiState,
    table: TableId,
    views: &[ListView],
    index: usize,
) -> Vec<Effect> {
    match views.get(index) {
        Some(view) if has_tabs(views) => set_view(ui, table, *view),
        _ => Vec::new(),
    }
}

/// The view to land on for a figure of the dashboard: the failing objects of a list.
pub fn failing_view(kind: Kind) -> ListView {
    match kind {
        Kind::Pod | Kind::ExternalSecret => ListView::Failing,
        _ => ListView::All,
    }
}

/// The views of the list shown, with the generic table of the frame.
pub fn shown_views(ui: &UiState, kind_view: &KindView) -> Vec<ListView> {
    views(ui.screen, &kind_views(ui.screen, kind_view))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_list_has_its_views_and_all_comes_first() {
        assert_eq!(
            views(Screen::Pods, &[]),
            [
                ListView::All,
                ListView::Failing,
                ListView::Pending,
                ListView::Restarting
            ]
        );
        assert_eq!(
            views(Screen::ExternalSecrets, &[]),
            [ListView::All, ListView::Failing, ListView::Late]
        );
        assert!(views(Screen::Overview, &[ListView::Failing]).is_empty());
        let argo = [
            ListView::Degraded,
            ListView::OutOfSync,
            ListView::Progressing,
        ];
        assert_eq!(views(Screen::Argo, &argo)[1..], argo);
        let id = kd_api::resources::ResourceId::of("", "configmaps");
        assert_eq!(views(Screen::Kind(id), &[]), [ListView::All]);
        assert!(!has_tabs(&views(Screen::Kind(id), &[])));
    }

    #[test]
    fn a_kind_view_announces_views_for_its_own_screen_only() {
        let deployments = kd_api::resources::ResourceId::of("apps", "deployments");
        let mut kind_view = KindView::closed();
        kind_view.kind = Some(deployments);
        kind_view.views = vec![ListView::Unavailable, ListView::Progressing];
        assert_eq!(
            kind_views(Screen::Kind(deployments), &kind_view),
            kind_view.views
        );
        assert!(kind_views(Screen::Argo, &kind_view).is_empty());
        assert!(kind_views(Screen::Pods, &kind_view).is_empty());
    }

    #[test]
    fn digits_pick_a_view_by_character_or_physical_key() {
        assert_eq!(digit(&KeyInput::char("1")), Some(0));
        assert_eq!(digit(&KeyInput::char("4")), Some(3));
        assert_eq!(digit(&KeyInput::char("5")), None);
        // AZERTY: the Digit2 key produces "é" without Shift.
        let azerty = KeyInput {
            digit: Some(2),
            ..KeyInput::char("é")
        };
        assert_eq!(digit(&azerty), Some(1));
        assert_eq!(digit(&KeyInput::command_digit(1)), None, "⌘1 is a region");
    }

    #[test]
    fn a_view_is_sent_once_and_a_missing_one_does_nothing() {
        let mut ui = UiState::default();
        let pods = views(Screen::Pods, &[]);
        let effects = set_view_at(&mut ui, TableId::Pods, &pods, 1);
        assert_eq!(ui.pods.view, ListView::Failing);
        assert_eq!(
            effects,
            vec![Effect::Send {
                table: TableId::Pods,
                command: Command::SetView {
                    table: TableId::Pods,
                    view: ListView::Failing
                }
            }]
        );
        assert!(set_view_at(&mut ui, TableId::Pods, &pods, 1).is_empty());
        let eso = views(Screen::ExternalSecrets, &[]);
        assert!(set_view_at(&mut ui, TableId::ExternalSecrets, &eso, 3).is_empty());
        assert_eq!(ui.external_secrets.view, ListView::All);
    }
}
