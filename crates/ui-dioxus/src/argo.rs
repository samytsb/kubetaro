//! The Argo CD view, without drawing: whether the cluster serves Applications, what the
//! KPIs and the state bars count from the rows of their table, and the tone of a sync
//! or health status. Its "Pourquoi ?" panel is [`crate::why`].
//!
//! The view is the generic table of `applications.argoproj.io` (the host lists and
//! watches it like any kind, `Command::OpenKind`): its rows carry the `Sync Status`
//! and `Health Status` columns the Argo CD CRD prints. The panel reads the detail of
//! the Application picked (`Command::OpenDetail`): the summary lines of the Argo CD
//! hooks of kd-core ([`kd_api::resources::argo::fields`]).

use kd_api::resources::argo::{self, columns};
use kd_api::resources::{CellValue, KindList, KindView};

use crate::table::StatusTone;

/// The sync statuses, in the order of the state bar.
pub const SYNC_STATES: [&str; 3] = ["Synced", "OutOfSync", "Unknown"];

/// The health statuses, in the order of the state bar.
pub const HEALTH_STATES: [&str; 6] = [
    "Healthy",
    "Progressing",
    "Suspended",
    "Degraded",
    "Missing",
    "Unknown",
];

/// Whether the cluster serves Applications (the sidebar shows the Argo CD view).
pub fn served(kinds: &KindList) -> bool {
    kinds
        .get(argo::applications())
        .is_some_and(|kind| kind.can_list)
}

/// What the KPIs and the state bars count, from the rows shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArgoStats {
    /// Applications counted.
    pub total: u32,
    /// Per [`SYNC_STATES`].
    pub sync: [u32; 3],
    /// Per [`HEALTH_STATES`].
    pub health: [u32; 6],
    /// `OutOfSync`.
    pub out_of_sync: u32,
    /// `Degraded` or `Missing`.
    pub degraded: u32,
    /// `Progressing`.
    pub progressing: u32,
    /// `Synced` and `Healthy`.
    pub fine: u32,
    /// The Applications to watch (not synced, or not healthy) per project, most first.
    pub projects: Vec<(String, u64)>,
}

/// Counts the rows of the Applications table (deleted rows kept greyed are left out).
pub fn stats(kind_view: &KindView) -> ArgoStats {
    let column = |name: &str| {
        kind_view
            .columns
            .iter()
            .position(|column| column.name.eq_ignore_ascii_case(name))
    };
    let (sync_at, health_at, project_at) = (
        column(columns::SYNC),
        column(columns::HEALTH),
        column(columns::PROJECT),
    );
    let text = |cells: &[CellValue], at: Option<usize>| match at.and_then(|at| cells.get(at)) {
        Some(CellValue::Text(text)) => text.clone(),
        _ => String::new(),
    };
    let mut stats = ArgoStats::default();
    let mut projects: std::collections::BTreeMap<String, u64> = Default::default();
    for row in kind_view.table.rows.iter().filter(|row| !row.deleted) {
        let sync = text(&row.cells, sync_at);
        let health = text(&row.cells, health_at);
        stats.total += 1;
        let sync_index = SYNC_STATES
            .iter()
            .position(|state| *state == sync)
            .unwrap_or(SYNC_STATES.len() - 1);
        let health_index = HEALTH_STATES
            .iter()
            .position(|state| *state == health)
            .unwrap_or(HEALTH_STATES.len() - 1);
        stats.sync[sync_index] += 1;
        stats.health[health_index] += 1;
        stats.out_of_sync += u32::from(sync == "OutOfSync");
        stats.degraded += u32::from(matches!(health.as_str(), "Degraded" | "Missing"));
        stats.progressing += u32::from(health == "Progressing");
        let fine = sync == "Synced" && health == "Healthy";
        stats.fine += u32::from(fine);
        if !fine {
            let project = text(&row.cells, project_at);
            *projects.entry(project).or_default() += 1;
        }
    }
    let mut projects: Vec<(String, u64)> = projects
        .into_iter()
        .filter(|(project, _)| !project.is_empty())
        .collect();
    projects.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    stats.projects = projects;
    stats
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
    use kd_api::resources::{ColumnDef, ColumnType, GenericRow};
    use kd_api::{Command, Kind, ObjectKey};

    use super::*;
    use crate::keys::Effect;
    use crate::state::UiState;
    use crate::why::{ask_why, close_why};

    fn column(name: &str) -> ColumnDef {
        ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        }
    }

    fn row(name: &str, sync: &str, health: &str, project: &str) -> GenericRow {
        GenericRow {
            key: ObjectKey::namespaced(Kind::Resource(argo::applications()), "argocd", name),
            cells: vec![
                CellValue::Text(name.to_string()),
                CellValue::Text(sync.to_string()),
                CellValue::Text(health.to_string()),
                CellValue::Text(project.to_string()),
            ],
            uid: None,
            resource_version: None,
            primary_cells: 4,
            created_at: None,
            severity: kd_api::rows::Severity::Unknown,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            deleted: false,
        }
    }

    #[test]
    fn the_rows_give_the_kpis_and_the_projects_to_watch() {
        let mut view = KindView::closed();
        view.columns = ["Name", "Sync Status", "Health Status", "Project"]
            .into_iter()
            .map(column)
            .collect();
        for row in [
            row("a", "Synced", "Healthy", "web"),
            row("b", "OutOfSync", "Healthy", "payments"),
            row("c", "Synced", "Degraded", "payments"),
            row("d", "OutOfSync", "Missing", "search"),
            row("e", "Synced", "Progressing", "web"),
            row("f", "Weird", "", "web"),
        ] {
            view.table.rows.push_back_mut(row);
        }
        let stats = stats(&view);
        assert_eq!(stats.total, 6);
        assert_eq!(stats.sync, [3, 2, 1]);
        assert_eq!(stats.health, [2, 1, 0, 1, 1, 1]);
        assert_eq!(
            (
                stats.out_of_sync,
                stats.degraded,
                stats.progressing,
                stats.fine
            ),
            (2, 2, 1, 1)
        );
        assert_eq!(
            stats.projects,
            vec![
                ("payments".to_string(), 2),
                ("web".to_string(), 2),
                ("search".to_string(), 1)
            ]
        );
    }

    #[test]
    fn statuses_have_tones_and_the_panel_asks_once() {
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

        let mut ui = UiState::default();
        let key = ObjectKey::namespaced(Kind::Resource(argo::applications()), "argocd", "a");
        assert_eq!(ask_why(&mut ui, key.clone()).len(), 1);
        assert!(ask_why(&mut ui, key).is_empty(), "already shown");
        assert_eq!(close_why(&mut ui).len(), 1);
        assert!(close_why(&mut ui).is_empty());
    }

    #[test]
    fn the_view_opens_the_applications_and_leaving_closes_them() {
        use crate::keys::show_screen;
        use crate::state::Screen;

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
        let opened = sent(show_screen(&mut ui, Screen::Argo));
        assert_eq!(
            opened,
            vec![Command::OpenKind {
                kind: argo::applications()
            }]
        );
        let key = ObjectKey::namespaced(Kind::Resource(argo::applications()), "argocd", "a");
        ask_why(&mut ui, key);
        let left = sent(show_screen(&mut ui, Screen::Pods));
        assert_eq!(left, vec![Command::CloseDetail, Command::CloseKind]);
        assert_eq!(ui.why.key, None);
        // From a generic table, the Applications open in place of its kind.
        show_screen(&mut ui, Screen::Kind(argo::applications()));
        let moved = sent(show_screen(&mut ui, Screen::Argo));
        assert_eq!(
            moved,
            vec![Command::OpenKind {
                kind: argo::applications()
            }]
        );
    }
}
