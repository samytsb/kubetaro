//! cert-manager Certificates, without drawing: what the sidebar counts from the rows of
//! their table (the `Ready` column the CRD prints and the `Expires` cell kd-core reads
//! from `status`), and the tone of a `Ready` state or of the time left. Certificates
//! list in the generic table of their kind, the entry in "Custom resources"; their
//! "Why?" is the Why tab of their detail.

use kd_api::UnixMillis;
use kd_api::resources::cert_manager::{SOON_MILLIS, URGENT_MILLIS, columns};
use kd_api::resources::{CellValue, GenericRow, KindView};
use kd_api::rows::Severity;

use crate::table::StatusTone;

/// One day, in milliseconds.
pub const DAY: i64 = 86_400_000;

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

/// What the sidebar counts, from the rows shown (before a periodic reading).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CertStats {
    /// `Ready` is not `True`.
    pub not_ready: u32,
    /// Expired, or less than 30 days left.
    pub soon: u32,
}

/// Where the columns read are in the table.
#[derive(Debug, Clone, Copy, Default)]
pub struct Columns {
    ready: Option<usize>,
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
            expires: at(columns::EXPIRES),
            renews: at(columns::RENEWS),
        }
    }

    /// The `Ready` text of a row (`""` when absent).
    pub fn ready<'a>(&self, row: &'a GenericRow) -> &'a str {
        text(row, self.ready)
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
    for row in kind_view.table.rows.iter().filter(|row| !row.deleted) {
        let expiry = Expiry::of(columns.expires(row), now);
        stats.not_ready += u32::from(columns.ready(row) != "True");
        stats.soon += u32::from(matches!(
            expiry,
            Expiry::Past | Expiry::Week | Expiry::Month
        ));
    }
    stats
}

/// The tone of a `Ready` cell printing `True` or `False` (cert-manager, and the other
/// CRDs that print their `Ready` condition so) in a row of `severity`: a request that waits
/// is not ready and did not fail, and a Certificate that nobody knows ready fails. `None` for
/// any other column or text.
pub fn ready_tone(column: &str, text: &str, severity: Severity) -> Option<StatusTone> {
    if !column.eq_ignore_ascii_case(columns::READY) {
        return None;
    }
    match text {
        "True" => Some(StatusTone::Good),
        "False" if severity == Severity::Warning => Some(StatusTone::Warning),
        "False" => Some(StatusTone::Critical),
        "Unknown" if severity == Severity::Failing => Some(StatusTone::Critical),
        "Unknown" => Some(StatusTone::Done),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use kd_api::resources::{ColumnDef, ColumnType, cert_manager};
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
    fn the_rows_count_the_certificates_to_watch() {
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
        assert_eq!(
            stats(&view, now),
            CertStats {
                not_ready: 3,
                soon: 3
            }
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
        let tone = |column, text| ready_tone(column, text, Severity::Unknown);
        assert_eq!(tone("Ready", "True"), Some(StatusTone::Good));
        // A Deployment prints `Ready` as a count: no tone.
        assert_eq!(tone("Ready", "2/3"), None);
        assert_eq!(tone("Secret", "True"), None);
        // A request that waits is not one that failed.
        for (severity, expected) in [
            (Severity::Warning, StatusTone::Warning),
            (Severity::Failing, StatusTone::Critical),
            (Severity::Unknown, StatusTone::Critical),
        ] {
            assert_eq!(ready_tone("Ready", "False", severity), Some(expected));
        }
        // Nobody knows whether a Certificate is ready: its row is red.
        for (severity, expected) in [
            (Severity::Failing, StatusTone::Critical),
            (Severity::Unknown, StatusTone::Done),
        ] {
            assert_eq!(ready_tone("Ready", "Unknown", severity), Some(expected));
        }
    }

    /// The entry of Certificates opens their generic table; another kind entry opens
    /// its own in place.
    #[test]
    fn the_entry_opens_the_certificates_and_another_kind_takes_their_place() {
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
        let certificates = cert_manager::certificates();
        assert_eq!(
            sent(show_screen(&mut ui, Screen::Kind(certificates))),
            vec![Command::OpenKind { kind: certificates }]
        );
        let applications = kd_api::resources::argo::applications();
        assert_eq!(
            sent(show_screen(&mut ui, Screen::Kind(applications))),
            vec![Command::OpenKind { kind: applications }]
        );
        assert!(!ui.pane_visible() && ui.detail.is_none());
    }
}
