//! Filter and sort of the generic rows: the [`TableRow`] of [`GenericRow`].
//!
//! - Filter: the search of every list ([`kd_api::search`]): the name, the namespace,
//!   every cell of the server (those the user hides too, times excepted) and the
//!   labels.
//! - Sort by a column of the server ([`SortColumn::Cell`]) by the type of its cells:
//!   numbers by value, times as ages (the youngest first in ascending order), booleans,
//!   then text; an empty cell comes first in ascending order.

use std::cmp::Ordering;

use kd_api::resources::{CellValue, GenericRow};
use kd_api::rows::Severity;
use kd_api::search::SearchQuery;
use kd_api::view::{SortColumn, ViewMarks};

use crate::table::TableRow;

impl TableRow for GenericRow {
    fn severity(&self) -> Severity {
        self.severity
    }

    fn matches_filter(&self, query: &SearchQuery) -> bool {
        query.matches(self)
    }

    fn compare_by(&self, other: &Self, column: SortColumn) -> Ordering {
        match column {
            SortColumn::Severity => self.severity.cmp(&other.severity),
            SortColumn::Name => self.key.name.cmp(&other.key.name),
            SortColumn::Namespace => self.key.namespace.cmp(&other.key.namespace),
            // The column shows an age: the most recent creation has the smallest age.
            SortColumn::Age => other.created_at.cmp(&self.created_at),
            SortColumn::Cpu => self.meters.cpu.used.cmp(&other.meters.cpu.used),
            SortColumn::Memory => self.meters.memory.used.cmp(&other.meters.memory.used),
            // A volume that was not measured comes after every other one, the fullest first.
            SortColumn::Filled => {
                let filled = |row: &GenericRow| row.volume.and_then(|volume| volume.sort_key());
                filled(self).cmp(&filled(other))
            }
            // Without a date, after every other one, the soonest first.
            SortColumn::FullIn => {
                let soonest = |row: &GenericRow| {
                    let volume = row.volume.as_ref();
                    volume.map_or(u32::MAX, kd_api::volume_usage::VolumeUse::soonest)
                };
                soonest(self).cmp(&soonest(other))
            }
            SortColumn::Cell(index) => {
                let index = usize::from(index);
                compare_cells(self.cells.get(index), other.cells.get(index))
            }
            _ => Ordering::Equal,
        }
    }

    fn mark_deleted(&mut self) {
        self.deleted = true;
    }

    fn view_marks(&self) -> ViewMarks {
        self.marks
    }
}

/// Compares two cells of one column, in ascending order.
pub fn compare_cells(first: Option<&CellValue>, second: Option<&CellValue>) -> Ordering {
    let first = first.unwrap_or(&CellValue::Empty);
    let second = second.unwrap_or(&CellValue::Empty);
    match (first, second) {
        (CellValue::Integer(a), CellValue::Integer(b)) => a.cmp(b),
        (
            CellValue::Integer(_) | CellValue::Number(_),
            CellValue::Integer(_) | CellValue::Number(_),
        ) => number(first).total_cmp(&number(second)),
        // An age: the most recent time is the smallest age.
        (CellValue::Date(a), CellValue::Date(b)) => b.cmp(a),
        (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
        (CellValue::Text(a), CellValue::Text(b)) => compare_text(a, b),
        _ => rank(first).cmp(&rank(second)),
    }
}

/// Text order: two texts that are numbers (`"12"`, `"0.5"`) compare by value, other
/// texts ignoring case.
fn compare_text(first: &str, second: &str) -> Ordering {
    match (first.trim().parse::<f64>(), second.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) => a.total_cmp(&b),
        _ => first
            .to_lowercase()
            .cmp(&second.to_lowercase())
            .then_with(|| first.cmp(second)),
    }
}

fn number(cell: &CellValue) -> f64 {
    match cell {
        CellValue::Integer(value) => *value as f64,
        CellValue::Number(value) => *value,
        _ => 0.0,
    }
}

/// Order of cells of different types (a column of mixed cells).
fn rank(cell: &CellValue) -> u8 {
    match cell {
        CellValue::Empty => 0,
        CellValue::Bool(_) => 1,
        CellValue::Integer(_) | CellValue::Number(_) => 2,
        CellValue::Date(_) => 3,
        CellValue::Text(_) => 4,
    }
}
