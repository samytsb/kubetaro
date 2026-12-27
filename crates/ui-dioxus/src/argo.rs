//! Argo CD Applications, without drawing: what the sidebar counts from the rows of
//! their table, and the tone of a sync or health status.
//!
//! Applications list in the generic table of `applications.argoproj.io` (the host lists
//! and watches it like any kind, `Command::OpenKind`), the entry of their kind in
//! "Custom resources": its rows carry the `Sync Status` and `Health Status` columns the
//! Argo CD CRD prints. Their "Why?" is the Why tab of their detail.

use kd_api::resources::argo::columns;
use kd_api::resources::{CellValue, KindView};
use kd_catalog::Catalog;
use kd_catalog::kinds::argo::keys;

use crate::table::StatusTone;

/// What the sidebar counts, from the rows shown (before a periodic reading).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArgoStats {
    /// `OutOfSync`.
    pub out_of_sync: u32,
    /// `Degraded` or `Missing`.
    pub degraded: u32,
}

/// Counts the rows of the Applications table (deleted rows kept greyed are left out).
pub fn stats(kind_view: &KindView) -> ArgoStats {
    let column = |name: &str| {
        kind_view
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    };
    let (sync_at, health_at) = (column(columns::SYNC), column(columns::HEALTH));
    let text = |cells: &[CellValue], at: Option<usize>| match at.and_then(|at| cells.get(at)) {
        Some(CellValue::Text(text)) => text.clone(),
        _ => String::new(),
    };
    let mut stats = ArgoStats::default();
    for row in kind_view.table.rows.iter().filter(|row| !row.deleted) {
        let health = text(&row.cells, health_at);
        stats.out_of_sync += u32::from(text(&row.cells, sync_at) == "OutOfSync");
        stats.degraded += u32::from(matches!(health.as_str(), "Degraded" | "Missing"));
    }
    stats
}

/// How an Application syncs, from the code of the core (`manual`, `automated (prune)`): its
/// options stay as Argo CD names them.
pub fn auto_sync(catalog: &Catalog, code: &str) -> String {
    match code.strip_prefix("automated") {
        Some(options) => format!("{}{options}", catalog.text(keys::AUTO_SYNC_ON)),
        None if code == "manual" => catalog.text(keys::AUTO_SYNC_MANUAL),
        None => code.to_string(),
    }
}

/// The tone of a cell of the `Sync Status` or `Health Status` column; `None` for any
/// other column.
pub fn status_tone(column: &str, text: &str) -> Option<StatusTone> {
    if column.eq_ignore_ascii_case(columns::SYNC) {
        return Some(match text {
            "Synced" => StatusTone::Good,
            "OutOfSync" => StatusTone::Warning,
            _ => StatusTone::Done,
        });
    }
    if column.eq_ignore_ascii_case(columns::HEALTH) {
        return Some(match text {
            "Healthy" => StatusTone::Good,
            "Progressing" => StatusTone::Progress,
            "Suspended" => StatusTone::Warning,
            "Degraded" | "Missing" => StatusTone::Critical,
            _ => StatusTone::Done,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use kd_api::resources::argo;
    use kd_api::resources::{ColumnDef, ColumnType, GenericRow};
    use kd_api::{Kind, ObjectKey};

    use super::*;

    fn column(name: &str) -> ColumnDef {
        ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        }
    }

    fn row(name: &str, sync: &str, health: &str) -> GenericRow {
        GenericRow {
            key: ObjectKey::namespaced(Kind::Resource(argo::applications()), "argocd", name),
            cells: vec![
                CellValue::Text(name.to_string()),
                CellValue::Text(sync.to_string()),
                CellValue::Text(health.to_string()),
            ],
            uid: None,
            resource_version: None,
            primary_cells: 3,
            created_at: None,
            deleting_at: None,
            severity: kd_api::rows::Severity::Unknown,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        }
    }

    #[test]
    fn the_rows_count_the_applications_to_watch() {
        let mut view = KindView::closed();
        view.columns = ["Name", "Sync Status", "Health Status"]
            .into_iter()
            .map(column)
            .collect();
        for row in [
            row("a", "Synced", "Healthy"),
            row("b", "OutOfSync", "Healthy"),
            row("c", "Synced", "Degraded"),
            row("d", "OutOfSync", "Missing"),
            row("e", "Synced", "Progressing"),
            row("f", "Weird", ""),
        ] {
            view.table.rows.push_back_mut(row);
        }
        assert_eq!(
            stats(&view),
            ArgoStats {
                out_of_sync: 2,
                degraded: 2
            }
        );
    }

    #[test]
    fn statuses_have_tones() {
        assert_eq!(
            status_tone("Sync Status", "OutOfSync"),
            Some(StatusTone::Warning)
        );
        assert_eq!(
            status_tone("Health Status", "Degraded"),
            Some(StatusTone::Critical)
        );
        assert_eq!(
            status_tone("Health Status", "Healthy"),
            Some(StatusTone::Good)
        );
        assert_eq!(status_tone("Revision", "abc1234"), None);
    }

    /// The entry of Applications opens their generic table (the core lists them);
    /// leaving it closes them.
    #[test]
    fn the_entry_opens_the_applications_and_leaving_closes_them() {
        use crate::keys::{Effect, show_screen};
        use crate::state::{Screen, UiState};
        use kd_api::Command;

        let sent = |effects: Vec<Effect>| -> Vec<Command> {
            effects
                .into_iter()
                .filter_map(|effect| match effect {
                    Effect::Send { command, .. } => Some(command),
                    _ => None,
                })
                .collect()
        };
        let mut ui = UiState::default();
        let opened = sent(show_screen(&mut ui, Screen::Kind(argo::applications())));
        assert_eq!(
            opened,
            vec![Command::OpenKind {
                kind: argo::applications()
            }]
        );
        let left = sent(show_screen(&mut ui, Screen::Pods));
        assert_eq!(left, vec![Command::CloseKind]);
    }
}
