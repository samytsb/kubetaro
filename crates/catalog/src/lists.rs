//! The strings of the list screens (Triage): the saved-view tabs of the main bar, the
//! filter tokens of the filter row, and the keys of the detail drawer that a row opens
//! on the right of its list.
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
    /// "{count} namespaces" (counted): the value of the namespace token when several
    /// namespaces are picked.
    pub const TOKEN_NAMESPACES: &str = "list.token.namespaces";
    /// "Search namespaces": the search field of the popover of the namespace token.
    pub const TOKEN_SEARCH_NAMESPACES: &str = "list.token.search_namespaces";
    /// "No namespace matches": the popover of the namespace token when its search
    /// leaves no namespace.
    pub const TOKEN_NO_NAMESPACE: &str = "list.token.no_namespace";
    /// "Status": the name of the token of a saved view.
    pub const TOKEN_STATUS: &str = "list.token.status";
    /// "Remove the filter {filter}": the title of the × of a token.
    pub const TOKEN_REMOVE: &str = "list.token.remove";
    /// "Choose namespaces (⌘⇧N)": the title of the namespace token.
    pub const TOKEN_CHOOSE_NAMESPACE: &str = "list.token.choose_namespace";

    /// "{shown} / {total}": the count of the main bar when a filter hides rows.
    pub const COUNT_FILTERED: &str = "list.count.filtered";
    /// "Shown: {shown} of {total}": the tooltip of that count.
    pub const COUNT_FILTERED_TITLE: &str = "list.count.filtered_title";

    /// "Columns": the button of the column chooser, and the name of its list.
    pub const COLUMNS: &str = "list.columns";
    /// "Choose the columns (c)": the tooltip of that button.
    pub const COLUMNS_TITLE: &str = "list.columns.title";
    /// "Default columns": the first row of the chooser (back to the columns of the
    /// list).
    pub const COLUMNS_DEFAULT: &str = "list.columns.default";
    /// "Always shown": the tooltip of the name row of the chooser (it cannot be
    /// hidden).
    pub const COLUMNS_ALWAYS: &str = "list.columns.always";

    /// "Actions on {name}": the "⋮" button at the right end of a row of a list, and the
    /// name of the menu it opens (the actions of the object of the row).
    pub const ROW_MENU: &str = "list.row_menu";

    /// "Saved views": a line of the shortcuts sheet (`1` to `4`).
    pub const SHORTCUTS_VIEWS: &str = "shortcuts.saved_views";
    /// "Close details": a line of the shortcuts sheet (Esc, the detail drawer open).
    pub const SHORTCUTS_CLOSE_DRAWER: &str = "shortcuts.close_drawer";
    /// "Full width and back": a line of the shortcuts sheet (`z`, the detail drawer
    /// open).
    pub const SHORTCUTS_WIDE_DRAWER: &str = "shortcuts.wide_drawer";
    /// "Choose the columns": a line of the shortcuts sheet (`c`).
    pub const SHORTCUTS_COLUMNS: &str = "shortcuts.columns";
    /// "Open the row menu": a line of the shortcuts sheet (⇧F10, the context-menu key).
    pub const SHORTCUTS_ROW_MENU: &str = "shortcuts.row_menu";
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
    keys::TOKEN_NAMESPACES,
    keys::TOKEN_SEARCH_NAMESPACES,
    keys::TOKEN_NO_NAMESPACE,
    keys::TOKEN_STATUS,
    keys::TOKEN_REMOVE,
    keys::TOKEN_CHOOSE_NAMESPACE,
    keys::COUNT_FILTERED,
    keys::COUNT_FILTERED_TITLE,
    keys::COLUMNS,
    keys::COLUMNS_TITLE,
    keys::COLUMNS_DEFAULT,
    keys::COLUMNS_ALWAYS,
    keys::ROW_MENU,
    keys::SHORTCUTS_VIEWS,
    keys::SHORTCUTS_CLOSE_DRAWER,
    keys::SHORTCUTS_WIDE_DRAWER,
    keys::SHORTCUTS_COLUMNS,
    keys::SHORTCUTS_ROW_MENU,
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
