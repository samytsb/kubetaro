//! The cert-manager view, without drawing: whether the cluster serves Certificates,
//! what the KPIs and the state bars count from the rows of their table (the `Ready`
//! column the CRD prints and the `Expires` cell kd-core reads from `status`), and the
//! tone of a `Ready` state or of the time left. Its "Pourquoi ?" panel is
//! [`crate::why`].

use std::collections::BTreeMap;

use kd_api::UnixMillis;
use kd_api::resources::cert_manager::{self, SOON_MILLIS, URGENT_MILLIS, columns};
use kd_api::resources::{CellValue, GenericRow, KindList, KindView};

use crate::table::StatusTone;

/// One day, in milliseconds.
pub const DAY: i64 = 86_400_000;

/// The `Ready` states, in the order of the state bar.
pub const READY_STATES: [&str; 3] = ["True", "False", "Unknown"];

/// How long a certificate has left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expiry {
    /// Expired.
    Past,
    /// Less than 7 days.
    Week,
    /// Less than 30 days.
    Month,
    /// 30 days or more.
    Later,
    /// No `notAfter`: never issued yet.
    Unknown,
}

impl Expiry {
    /// Every window, in the order of the state bar.
    pub const ALL: [Expiry; 5] = [
        Expiry::Past,
        Expiry::Week,
        Expiry::Month,
        Expiry::Later,
        Expiry::Unknown,
    ];

    /// The window of `expires` at `now`.
    pub fn of(expires: Option<UnixMillis>, now: UnixMillis) -> Expiry {
        match expires {
            None => Expiry::Unknown,
            Some(at) if at <= now => Expiry::Past,
            Some(at) if at - now < URGENT_MILLIS => Expiry::Week,
            Some(at) if at - now < SOON_MILLIS => Expiry::Month,
            Some(_) => Expiry::Later,
        }
    }

    /// Its place in [`Expiry::ALL`].
    pub fn index(self) -> usize {
        Expiry::ALL
            .iter()
            .position(|window| *window == self)
            .unwrap_or(0)
    }

    /// The tone of the window: red when expired or urgent, amber under 30 days.
    pub fn tone(self) -> Option<StatusTone> {
        match self {
            Expiry::Past | Expiry::Week => Some(StatusTone::Critical),
            Expiry::Month => Some(StatusTone::Warning),
            Expiry::Later => Some(StatusTone::Good),
            Expiry::Unknown => None,
        }
    }
}

/// Whether the cluster serves Certificates (the sidebar shows the cert-manager view).
pub fn served(kinds: &KindList) -> bool {
    kinds
        .get(cert_manager::certificates())
        .is_some_and(|kind| kind.can_list)
}

/// What the KPIs and the state bars count, from the rows shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CertStats {
    /// Certificates counted.
    pub total: u32,
    /// Per [`READY_STATES`].
    pub ready: [u32; 3],
    /// Per [`Expiry::ALL`].
    pub expiry: [u32; 5],
    /// `Ready` is not `True`.
    pub not_ready: u32,
    /// Expired, or less than 7 days left.
    pub urgent: u32,
    /// Expired, or less than 30 days left.
    pub soon: u32,
    /// The certificates to watch (not ready, or less than 30 days left) per issuer,
    /// most first.
    pub issuers: Vec<(String, u64)>,
}

/// Where the columns the view reads are in the table.
#[derive(Debug, Clone, Copy, Default)]
pub struct Columns {
    ready: Option<usize>,
    issuer: Option<usize>,
    expires: Option<usize>,
    renews: Option<usize>,
}

impl Columns {
    /// The columns of the Certificates table.
    pub fn of(kind_view: &KindView) -> Columns {
        let at = |name: &str| {
            kind_view
                .columns
                .iter()
                .position(|column| column.name.eq_ignore_ascii_case(name))
        };
        Columns {
            ready: at(columns::READY),
            issuer: at(columns::ISSUER),
            expires: at(columns::EXPIRES),
            renews: at(columns::RENEWS),
        }
    }

    /// The `Ready` text of a row (`""` when absent).
    pub fn ready<'a>(&self, row: &'a GenericRow) -> &'a str {
        text(row, self.ready)
    }

    /// The issuer of a row (`""` when absent).
    pub fn issuer<'a>(&self, row: &'a GenericRow) -> &'a str {
        text(row, self.issuer)
    }

    /// When a row expires.
    pub fn expires(&self, row: &GenericRow) -> Option<UnixMillis> {
        date(row, self.expires)
    }

    /// When cert-manager renews a row.
    pub fn renews(&self, row: &GenericRow) -> Option<UnixMillis> {
        date(row, self.renews)
    }
}

fn text(row: &GenericRow, at: Option<usize>) -> &str {
    match at.and_then(|at| row.cells.get(at)) {
        Some(CellValue::Text(text)) => text.as_str(),
        _ => "",
    }
}

fn date(row: &GenericRow, at: Option<usize>) -> Option<UnixMillis> {
    match at.and_then(|at| row.cells.get(at)) {
        Some(CellValue::Date(at)) => Some(*at),
        _ => None,
    }
}

/// Counts the rows of the Certificates table at `now` (deleted rows kept greyed are
/// left out).
pub fn stats(kind_view: &KindView, now: UnixMillis) -> CertStats {
    let columns = Columns::of(kind_view);
    let mut stats = CertStats::default();
    let mut issuers: BTreeMap<String, u64> = BTreeMap::new();
    for row in kind_view.table.rows.iter().filter(|row| !row.deleted) {
        stats.total += 1;
        let ready = columns.ready(row);
        let ready_index = READY_STATES
            .iter()
            .position(|state| *state == ready)
            .unwrap_or(READY_STATES.len() - 1);
        stats.ready[ready_index] += 1;
        let expiry = Expiry::of(columns.expires(row), now);
        stats.expiry[expiry.index()] += 1;
        let not_ready = ready != "True";
        let urgent = matches!(expiry, Expiry::Past | Expiry::Week);
        let soon = urgent || expiry == Expiry::Month;
        stats.not_ready += u32::from(not_ready);
        stats.urgent += u32::from(urgent);
        stats.soon += u32::from(soon);
        let issuer = columns.issuer(row);
        if (not_ready || soon) && !issuer.is_empty() {
            *issuers.entry(issuer.to_string()).or_default() += 1;
        }
    }
    let mut issuers: Vec<(String, u64)> = issuers.into_iter().collect();
    issuers.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    stats.issuers = issuers;
    stats
}

/// The tone of a `Ready` cell printing `True` or `False` (cert-manager, and the other
/// CRDs that print their `Ready` condition so); `None` for any other column or text.
pub fn ready_tone(column: &str, text: &str) -> Option<StatusTone> {
    if !column.eq_ignore_ascii_case(columns::READY) {
        return None;
    }
    match text {
        "True" => Some(StatusTone::Good),
        "False" => Some(StatusTone::Critical),
        "Unknown" => Some(StatusTone::Done),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use kd_api::resources::{ColumnDef, ColumnType};
    use kd_api::{Kind, ObjectKey};

    use super::*;

    fn column(name: &str, column_type: ColumnType) -> ColumnDef {
        ColumnDef {
            name: name.to_string(),
            column_type,
            format: String::new(),
            priority: 0,
        }
    }

    fn row(name: &str, ready: &str, issuer: &str, expires: Option<UnixMillis>) -> GenericRow {
        GenericRow {
            key: ObjectKey::namespaced(Kind::Resource(cert_manager::certificates()), "web", name),
            cells: vec![
                CellValue::Text(name.to_string()),
                CellValue::Text(ready.to_string()),
                CellValue::Text(issuer.to_string()),
                expires.map_or(CellValue::Empty, CellValue::Date),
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
    fn the_rows_give_the_kpis_and_the_issuers_to_watch() {
        let now = 1_800_000_000_000;
        let mut view = KindView::closed();
        view.columns = vec![
            column("Name", ColumnType::String),
            column("Ready", ColumnType::String),
            column("Issuer", ColumnType::String),
            column("Expires", ColumnType::Date),
        ];
        for row in [
            row("a", "True", "letsencrypt", Some(now + 60 * DAY)),
            row("b", "False", "letsencrypt", Some(now - DAY)),
            row("c", "True", "letsencrypt", Some(now + 5 * DAY)),
            row("d", "True", "internal-ca", Some(now + 20 * DAY)),
            row("e", "False", "vault", None),
            row("f", "", "internal-ca", Some(now + 90 * DAY)),
        ] {
            view.table.rows.push_back_mut(row);
        }
        let stats = stats(&view, now);
        assert_eq!(stats.total, 6);
        assert_eq!(stats.ready, [3, 2, 1]);
        assert_eq!(stats.expiry, [1, 1, 1, 2, 1]);
        assert_eq!((stats.not_ready, stats.urgent, stats.soon), (3, 2, 3));
        assert_eq!(
            stats.issuers,
            vec![
                ("internal-ca".to_string(), 2),
                ("letsencrypt".to_string(), 2),
                ("vault".to_string(), 1),
            ]
        );
    }

    #[test]
    fn windows_and_tones() {
        let now = 1_000 * DAY;
        assert_eq!(Expiry::of(None, now), Expiry::Unknown);
        assert_eq!(Expiry::of(Some(now), now), Expiry::Past);
        assert_eq!(Expiry::of(Some(now + 6 * DAY), now), Expiry::Week);
        assert_eq!(Expiry::of(Some(now + 7 * DAY), now), Expiry::Month);
        assert_eq!(Expiry::of(Some(now + 30 * DAY), now), Expiry::Later);
        assert_eq!(Expiry::Week.tone(), Some(StatusTone::Critical));
        assert_eq!(ready_tone("Ready", "True"), Some(StatusTone::Good));
        assert_eq!(ready_tone("Ready", "False"), Some(StatusTone::Critical));
        // A Deployment prints `Ready` as a count: no tone.
        assert_eq!(ready_tone("Ready", "2/3"), None);
        assert_eq!(ready_tone("Secret", "True"), None);
    }

    #[test]
    fn the_view_opens_the_certificates_and_leaving_closes_them() {
        use crate::keys::{Effect, show_screen};
        use crate::state::{Screen, UiState};
        use crate::why::ask_why;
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
        let certificates = cert_manager::certificates();
        assert_eq!(
            sent(show_screen(&mut ui, Screen::CertManager)),
            vec![Command::OpenKind { kind: certificates }]
        );
        let key = ObjectKey::namespaced(Kind::Resource(certificates), "web", "a");
        ask_why(&mut ui, key);
        // From cert-manager to Argo CD: the panel closes, the Applications open.
        assert_eq!(
            sent(show_screen(&mut ui, Screen::Argo)),
            vec![
                Command::CloseDetail,
                Command::OpenKind {
                    kind: kd_api::resources::argo::applications()
                }
            ]
        );
        assert_eq!(ui.why.key, None);
        assert!(!ui.chain_visible());
    }
}
