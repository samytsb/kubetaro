//! The "Why?" of an Argo CD Application or a cert-manager Certificate, without drawing:
//! the object picked (a click on its row, or `w`) has its detail asked for, and the
//! shared "Why?" ([`crate::why_chain`], drawn by `ui::why`) reads its summary (the hooks
//! of kd-core). Closing it, or leaving the view, stops the updates of that detail.

use kd_api::view::TableId;
use kd_api::{Command, ObjectKey};

use crate::keys::Effect;
use crate::state::UiState;

/// Shows the "Pourquoi ?" panel of `key`: its detail is asked for (the panel reads its
/// summary).
pub fn ask_why(ui: &mut UiState, key: ObjectKey) -> Vec<Effect> {
    if ui.why.key.as_ref() == Some(&key) {
        return Vec::new();
    }
    ui.why.key = Some(key.clone());
    vec![Effect::Send {
        table: TableId::Resources,
        command: Command::OpenDetail { key },
    }]
}

/// Closes the panel (the drawer under 1 360 px), and stops the updates of its detail.
pub fn close_why(ui: &mut UiState) -> Vec<Effect> {
    if ui.why.key.take().is_none() || ui.detail.is_some() {
        return Vec::new();
    }
    vec![Effect::Send {
        table: TableId::Resources,
        command: Command::CloseDetail,
    }]
}
