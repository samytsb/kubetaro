//! The Argo CD view, a list like the others (Triage): the table of Applications under
//! its main bar (the saved views Degraded, Out of sync and Progressing, counted by the
//! core) and its filter row, and the peek of the Application picked, whose chain view
//! (`w`) is the shared "Why?" ([`super::why`], its Argo CD adapter
//! [`crate::why_chain::argo_chain`]).
//!
//! The table is the generic table of `applications.argoproj.io` ([`super::kinds::table`]):
//! filter, sort, namespace token, keyboard and detail work as on any kind; its
//! `Sync Status` and `Health Status` cells carry their tone. The "Why?" reads the
//! summary of the Application (the Argo CD hooks of kd-core), asked for by a click on
//! its row or `w`.

use dioxus::prelude::*;
use kd_api::resources::argo;

use super::View;

/// The Argo CD view: the list of Applications (the generic table of
/// `applications.argoproj.io`), its saved views in the main bar.
pub fn argo_screen(view: &View) -> Element {
    super::kinds::table::list_page(view, argo::applications())
}
