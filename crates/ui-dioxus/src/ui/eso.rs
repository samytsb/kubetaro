//! The External Secrets view, a list like the others (Triage, frame A2): the
//! ExternalSecrets table under its main bar (the saved views Failing and Late, counted
//! by the core) and its filter row, then the peek of the ExternalSecret picked, whose
//! chain view (`w`) shows its chain. Selecting an ExternalSecret asks for its chain, as
//! the docked panel did: the cause banner of its peek reads it. The "24 h" column of the
//! table ([`super::eso_history`]) stays.

use dioxus::prelude::*;

use super::View;
use super::tables::{ExternalSecretsTable, table_page};

/// The ESO view.
pub fn eso_screen(view: &View) -> Element {
    table_page::<ExternalSecretsTable>(view)
}
