//! The peek pane, without drawing: the pane on the right of a list that a selected row
//! opens (a click, j/k), in the slot of the chain panel ([`Region::Chain`]). Drawn by
//! [`crate::ui::peek`].
//!
//! # Rules
//!
//! - A selection opens the pane or moves it to the new object; the list itself does not
//!   move (its scroll stays, the row is scrolled into view only when it left the
//!   view). Escape closes it (the row stays selected, the focus on it); Enter (or
//!   "Open") opens the full detail; ⌘[ from the detail comes back to the list with the
//!   row selected and the pane open (it stays open under the detail).
//! - `w` swaps the content of the pane for the shared "Why?" of its object (a Pod, an
//!   ExternalSecret: the chain of the core; an Application, a Certificate: read from its
//!   detail); `w` again or Escape goes back to the content. A selection of
//!   another object shows its content, but on the External Secrets list, where the
//!   selection asks for its chain as the docked panel did, so the chain view follows.
//! - What the pane reads must not cost a request: a Pod of the Pods list and an
//!   ExternalSecret of the External Secrets list have their detail built by the core
//!   from its own state (`OpenDetail`, no request to the cluster, [`detail_due`]); the
//!   rows of a generic table (an ExternalSecret listed with the custom resources
//!   included) show their cells (their detail is a request to the cluster, sent only by
//!   the click on an Argo CD or cert-manager row and by `w`, as before). The cause banner reads a chain the app
//!   already holds for this object ([`known_chain`]); it never asks for one, since a
//!   chain request adds the namespace of its start to the namespaces whose Secrets are
//!   watched (the selection of a Pod only ever adds its own namespace, one at a time,
//!   as `Select` always did; never cluster-wide, S1/ENG-24). With no known chain, there
//!   is no banner until `w`.

use kd_api::chain::{ChainDocument, ChainNode, ChainOutcome};
use kd_api::view::TableId;
use kd_api::{Command, ObjectKey};

use crate::keys::{Effect, focus_region, request_chain};
use crate::state::{Region, Screen, UiState};

/// A selection of `key` in `table`: the pane opens on it (or follows it). The chain
/// view stays only when it shows this object.
pub fn follow(ui: &mut UiState, key: &ObjectKey) {
    ui.peek.open = true;
    if ui.peek.key.as_ref() != Some(key) {
        ui.peek.key = Some(key.clone());
        ui.peek.menu = false;
    }
    let shows_key = if ui.screen.has_why() {
        ui.why.key.as_ref() == Some(key)
    } else {
        ui.chain.start.as_ref() == Some(key)
    };
    if !shows_key {
        ui.chain.open = false;
        ui.chain.copied = None;
    }
}

/// Escape: the pane closes, the row stays selected and takes the focus. Its detail
/// updates stop (the core's, or the "Pourquoi ?" of an Application or a Certificate).
pub fn close(ui: &mut UiState) -> Vec<Effect> {
    let mut effects = Vec::new();
    ui.peek.open = false;
    ui.peek.menu = false;
    ui.chain.open = false;
    ui.chain.copied = None;
    ui.chain.row_click = None;
    ui.chain_copy_pending = None;
    if ui.peek.detail_sent.take().is_some() && ui.detail.is_none() {
        effects.push(Effect::Send {
            table: ui.active_table(),
            command: Command::CloseDetail,
        });
    }
    if ui.screen.has_why() {
        effects.extend(crate::why::close_why(ui));
    }
    effects.extend(focus_region(ui, Region::Table));
    effects
}

/// `w` on `key` (a row of a list with a chain, or the object of the pane): the pane
/// shows its chain, or goes back to its content when it already does. A Pod or an
/// ExternalSecret asks the core for its chain (as `w` always did); an Application or a
/// Certificate shows its "Pourquoi ?" (its detail, as a click on its row does).
pub fn toggle_chain(ui: &mut UiState, table: TableId, key: ObjectKey) -> Vec<Effect> {
    follow(ui, &key);
    if ui.chain.open && (ui.chain.start.as_ref() == Some(&key) || ui.screen.has_why()) {
        return back_to_content(ui);
    }
    ui.chain.open = true;
    ui.peek.menu = false;
    if ui.screen.has_why() {
        return crate::why::ask_why(ui, key);
    }
    request_chain(ui, table, key)
}

/// The chain view goes back to the content of the pane (`w` again, Escape, the back
/// button); the focus stays where it is.
pub fn back_to_content(ui: &mut UiState) -> Vec<Effect> {
    ui.chain.open = false;
    // The "⋯" menu of the chain view goes with it.
    ui.peek.menu = false;
    ui.chain.copied = None;
    ui.chain.row_click = None;
    Vec::new()
}

/// The object the pane shows: the selection of the list (the one in flight first),
/// else the object it was opened on. None on the Issues screen: its pane shows an issue
/// ([`crate::issues`]), never a row of a list, and asks for no detail.
pub fn object(ui: &UiState, table: TableId, published: Option<&ObjectKey>) -> Option<ObjectKey> {
    if ui.screen == Screen::Issues {
        return None;
    }
    ui.table(table)
        .displayed_selection(published)
        .or_else(|| ui.peek.key.clone())
}

/// Whether the core builds the detail of the rows of `table` from its own state,
/// without a request to the cluster: the pane may ask for it on every selection. Only
/// the Pods and External Secrets lists, whose rows the engine holds: a row of a
/// generic table (an ExternalSecret listed with the custom resources too, in a
/// namespace the engine may not watch) has its detail fetched from the cluster by the
/// generic browser, so the pane shows its cells instead.
pub fn detail_from_state(table: TableId) -> bool {
    matches!(table, TableId::Pods | TableId::ExternalSecrets)
}

/// The `OpenDetail` (or `CloseDetail`) the pane needs now, once per object: the
/// detail of its object when the core builds it from its state (the rows of
/// [`detail_from_state`] lists) and the pane is shown on its own (the full detail asks
/// for its object itself), else nothing. A pane that went away stops its detail.
pub fn detail_due(ui: &mut UiState, table: TableId, object: Option<&ObjectKey>) -> Option<Command> {
    if ui.detail.is_some() {
        return None;
    }
    let wanted = object
        .filter(|_| ui.peek_visible())
        .filter(|_| detail_from_state(table));
    if wanted == ui.peek.detail_sent.as_ref() {
        return None;
    }
    match wanted {
        Some(key) => {
            ui.peek.detail_sent = Some(key.clone());
            Some(Command::OpenDetail { key: key.clone() })
        }
        None => {
            ui.peek.detail_sent = None;
            Some(Command::CloseDetail)
        }
    }
}

/// The chain the app already holds for `object` (the last chain the core sent, when it
/// starts there): the cause banner reads only this one.
pub fn known_chain<'a>(
    chain: Option<&'a ChainDocument>,
    object: &ObjectKey,
) -> Option<&'a ChainDocument> {
    chain.filter(|document| &document.start == object)
}

/// The cause of a known chain that found an anomaly: the first node of its main track.
pub fn cause(document: &ChainDocument) -> Option<&ChainNode> {
    if document.outcome != ChainOutcome::Anomaly {
        return None;
    }
    let track = crate::chain::main_track(document)?;
    let first = *track.nodes.first()?;
    crate::chain::node(document, first).filter(|cause| cause.object != document.start)
}

/// Whether the list of `screen` has a chain view in its pane (`w`).
pub fn has_chain_view(screen: Screen) -> bool {
    screen.has_chain() || screen.has_why()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;

    fn pod(name: &str) -> ObjectKey {
        ObjectKey::namespaced(Kind::Pod, "payments", name)
    }

    #[test]
    fn a_selection_opens_the_pane_and_a_new_object_shows_its_content() {
        let mut ui = UiState::default();
        follow(&mut ui, &pod("a"));
        assert!(ui.peek.open && ui.peek_visible());
        let effects = toggle_chain(&mut ui, TableId::Pods, pod("a"));
        assert!(ui.chain.open);
        assert_eq!(
            effects,
            vec![Effect::Send {
                table: TableId::Pods,
                command: Command::RequestChain { start: pod("a") }
            }]
        );
        follow(&mut ui, &pod("b"));
        assert!(
            !ui.chain.open,
            "another Pod shows its content, no chain asked"
        );
        follow(&mut ui, &pod("a"));
        assert!(!ui.chain.open);
        // `w` twice: the chain, then the content again (no second request).
        toggle_chain(&mut ui, TableId::Pods, pod("a"));
        assert!(ui.chain.open);
        assert!(toggle_chain(&mut ui, TableId::Pods, pod("a")).is_empty());
        assert!(!ui.chain.open);
    }

    #[test]
    fn escape_closes_the_pane_and_stops_its_detail() {
        let mut ui = UiState::default();
        follow(&mut ui, &pod("a"));
        assert_eq!(
            detail_due(&mut ui, TableId::Pods, Some(&pod("a"))),
            Some(Command::OpenDetail { key: pod("a") })
        );
        assert_eq!(
            detail_due(&mut ui, TableId::Pods, Some(&pod("a"))),
            None,
            "asked once"
        );
        let effects = close(&mut ui);
        assert!(!ui.peek.open && ui.focus == Region::Table);
        assert!(effects.contains(&Effect::Send {
            table: TableId::Pods,
            command: Command::CloseDetail
        }));
        assert_eq!(detail_due(&mut ui, TableId::Pods, Some(&pod("a"))), None);
    }

    #[test]
    fn only_kinds_built_from_the_state_ask_for_their_detail() {
        let mut ui = UiState::default();
        let deployment = ObjectKey::namespaced(
            Kind::Resource(kd_api::resources::ResourceId::of("apps", "deployments")),
            "web",
            "api",
        );
        ui.peek.open = true;
        assert_eq!(
            detail_due(&mut ui, TableId::Resources, Some(&deployment)),
            None
        );
        let secret = ObjectKey::namespaced(Kind::Secret, "web", "token");
        assert_eq!(detail_due(&mut ui, TableId::Resources, Some(&secret)), None);
        // An ExternalSecret of the generic table (custom resources): its detail is a
        // request to the cluster (the generic browser fetches it), never asked by a
        // selection. The same ExternalSecret on the External Secrets list is built by
        // the core from its state.
        let es = ObjectKey::namespaced(Kind::ExternalSecret, "auth", "token");
        assert_eq!(detail_due(&mut ui, TableId::Resources, Some(&es)), None);
        assert_eq!(
            detail_due(&mut ui, TableId::ExternalSecrets, Some(&es)),
            Some(Command::OpenDetail { key: es.clone() })
        );
        // Under the full detail, the detail asks for itself.
        ui.detail = Some(crate::state::DetailUi::new(
            pod("a"),
            kd_api::detail::DetailTab::Overview,
            Region::Table,
        ));
        assert_eq!(detail_due(&mut ui, TableId::Pods, Some(&pod("a"))), None);
    }
}
