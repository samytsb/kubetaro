//! The strings of the list screens (Triage): the saved-view tabs of the main bar, the
//! filter tokens of the filter row, and the peek pane that a selected row opens on the
//! right of its list.
//!
//! Their texts are in the locale files ([`crate::tables`]): a UI asks
//! [`crate::Catalog::text`] for these keys like for any other. Kubernetes words (kinds,
//! states such as `CrashLoopBackOff`) never come from here: they are shown as the
//! cluster writes them.

/// Keys of the list screens, so that the UI never spells a key by hand.
pub mod keys {
    /// "Saved views": the accessible name of the tabs of the main bar.
    pub const VIEWS: &str = "list.views";
    /// "All": the view of every row.
    pub const VIEW_ALL: &str = "list.view.all";
    /// "Failing".
    pub const VIEW_FAILING: &str = "list.view.failing";
    /// "Warning".
    pub const VIEW_WARNING: &str = "list.view.warning";
    /// "Pending": Pods that are starting.
    pub const VIEW_PENDING: &str = "list.view.pending";
    /// "Restarting": Pods with a container that restarted.
    pub const VIEW_RESTARTING: &str = "list.view.restarting";
    /// "Unavailable": Deployments short of available replicas.
    pub const VIEW_UNAVAILABLE: &str = "list.view.unavailable";
    /// "Progressing": a rollout or a health under way.
    pub const VIEW_PROGRESSING: &str = "list.view.progressing";
    /// "Late": ExternalSecrets whose sync is late.
    pub const VIEW_LATE: &str = "list.view.late";
    /// "Degraded": Argo CD Applications degraded or missing.
    pub const VIEW_DEGRADED: &str = "list.view.degraded";
    /// "Out of sync": Argo CD Applications out of sync.
    pub const VIEW_OUT_OF_SYNC: &str = "list.view.out_of_sync";
    /// "Not ready": Certificates not ready.
    pub const VIEW_NOT_READY: &str = "list.view.not_ready";
    /// "Expiring": Certificates with less than 7 days left.
    pub const VIEW_EXPIRING: &str = "list.view.expiring";
    /// "Nothing in “{view}”": the empty state of a view without rows.
    pub const VIEW_EMPTY: &str = "list.view.empty";
    /// "View {view} ({key})": the tooltip of a view tab, with its digit key.
    pub const VIEW_TITLE: &str = "list.view.title";

    /// "Namespace": the name of the namespace token.
    pub const TOKEN_NAMESPACE: &str = "list.token.namespace";
    /// "any": the value of the namespace token on every namespace.
    pub const TOKEN_ANY: &str = "list.token.any";
    /// "Status": the name of the token of a saved view.
    pub const TOKEN_STATUS: &str = "list.token.status";
    /// "Remove the filter {filter}": the title of the × of a token.
    pub const TOKEN_REMOVE: &str = "list.token.remove";
    /// "Choose a namespace": the title of the namespace token.
    pub const TOKEN_CHOOSE_NAMESPACE: &str = "list.token.choose_namespace";

    /// "Preview": the accessible name of the peek pane.
    pub const PEEK: &str = "peek.label";
    /// "Close the preview": the title of the Escape keycap of the peek.
    pub const PEEK_CLOSE: &str = "peek.close";
    /// "Blocked by {cause}": the head of the cause banner.
    pub const PEEK_BLOCKED_BY: &str = "peek.blocked_by";
    /// "See why": the link of the cause banner (`w`).
    pub const PEEK_SEE_WHY: &str = "peek.see_why";
    /// "Properties": the section of the fields of the object.
    pub const PEEK_PROPERTIES: &str = "peek.properties";
    /// "More actions": the "⋯" button of the peek.
    pub const PEEK_MORE: &str = "peek.more";
    /// "Back to the preview": the button of the chain view of the peek (`w` or Esc).
    pub const PEEK_BACK: &str = "peek.back";
    /// "Node", "Owner", "Created"... the labels of the properties of a Pod.
    pub const PEEK_NODE: &str = "peek.field.node";
    /// "Owner".
    pub const PEEK_OWNER: &str = "peek.field.owner";
    /// "Created".
    pub const PEEK_CREATED: &str = "peek.field.created";
    /// "Phase".
    pub const PEEK_PHASE: &str = "peek.field.phase";
    /// "Ready".
    pub const PEEK_READY: &str = "peek.field.ready";
    /// "Store".
    pub const PEEK_STORE: &str = "peek.field.store";
    /// "Last sync".
    pub const PEEK_LAST_SYNC: &str = "peek.field.last_sync";
    /// "Failing since".
    pub const PEEK_FAILING_SINCE: &str = "peek.field.failing_since";
    /// "{time} · {age} ago": a creation time and its age.
    pub const PEEK_TIME_AGO: &str = "peek.time_ago";
    /// "Open {object}": the title of a linkified object name in a raw message.
    pub const PEEK_LINK_TITLE: &str = "peek.link_title";
    /// "Reading the object…": the properties before the core sent them.
    pub const PEEK_LOADING: &str = "peek.loading";

    /// "Saved views": a line of the shortcuts sheet (`1` to `4`).
    pub const SHORTCUTS_VIEWS: &str = "shortcuts.saved_views";
    /// "Close the preview": a line of the shortcuts sheet (Esc).
    pub const SHORTCUTS_CLOSE_PEEK: &str = "shortcuts.close_peek";
}

/// Every key of [`keys`] (counted keys without their `.one` / `.other` suffix).
pub const ALL_KEYS: &[&str] = &[
    keys::VIEWS,
    keys::VIEW_ALL,
    keys::VIEW_FAILING,
    keys::VIEW_WARNING,
    keys::VIEW_PENDING,
    keys::VIEW_RESTARTING,
    keys::VIEW_UNAVAILABLE,
    keys::VIEW_PROGRESSING,
    keys::VIEW_LATE,
    keys::VIEW_DEGRADED,
    keys::VIEW_OUT_OF_SYNC,
    keys::VIEW_NOT_READY,
    keys::VIEW_EXPIRING,
    keys::VIEW_EMPTY,
    keys::VIEW_TITLE,
    keys::TOKEN_NAMESPACE,
    keys::TOKEN_ANY,
    keys::TOKEN_STATUS,
    keys::TOKEN_REMOVE,
    keys::TOKEN_CHOOSE_NAMESPACE,
    keys::PEEK,
    keys::PEEK_CLOSE,
    keys::PEEK_BLOCKED_BY,
    keys::PEEK_SEE_WHY,
    keys::PEEK_PROPERTIES,
    keys::PEEK_MORE,
    keys::PEEK_BACK,
    keys::PEEK_NODE,
    keys::PEEK_OWNER,
    keys::PEEK_CREATED,
    keys::PEEK_PHASE,
    keys::PEEK_READY,
    keys::PEEK_STORE,
    keys::PEEK_LAST_SYNC,
    keys::PEEK_FAILING_SINCE,
    keys::PEEK_TIME_AGO,
    keys::PEEK_LINK_TITLE,
    keys::PEEK_LOADING,
    keys::SHORTCUTS_VIEWS,
    keys::SHORTCUTS_CLOSE_PEEK,
];

/// The catalog key of the label of a saved view.
pub fn view_key(view: kd_api::view::ListView) -> &'static str {
    use kd_api::view::ListView;
    match view {
        ListView::All => keys::VIEW_ALL,
        ListView::Failing => keys::VIEW_FAILING,
        ListView::Warning => keys::VIEW_WARNING,
        ListView::Pending => keys::VIEW_PENDING,
        ListView::Restarting => keys::VIEW_RESTARTING,
        ListView::Unavailable => keys::VIEW_UNAVAILABLE,
        ListView::Progressing => keys::VIEW_PROGRESSING,
        ListView::Late => keys::VIEW_LATE,
        ListView::Degraded => keys::VIEW_DEGRADED,
        ListView::OutOfSync => keys::VIEW_OUT_OF_SYNC,
        ListView::NotReady => keys::VIEW_NOT_READY,
        ListView::Expiring => keys::VIEW_EXPIRING,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Catalog, Locale};

    #[test]
    fn every_list_key_has_a_text_in_every_locale() {
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            for key in ALL_KEYS {
                let text = if crate::strings::is_counted(key) {
                    catalog.text_count(key, 2, &[])
                } else {
                    catalog.text(key)
                };
                assert!(!text.is_empty() && text != *key, "{locale} {key}");
            }
            for view in kd_api::view::ListView::MARKED {
                assert!(ALL_KEYS.contains(&view_key(view)));
            }
        }
    }
}
