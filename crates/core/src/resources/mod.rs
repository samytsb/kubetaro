//! The generic browser: any kind as a
//! table of the columns the API server computes (`as=Table`), and its detail.
//!
//! - `table`: the `Table` document, its watch events, the 406 fallback and the
//!   conversion of rows into [`kd_api::GenericRow`]s ([`TableConverter`]);
//! - `row`: filter and sort of generic rows (the [`crate::table::TableRow`] of
//!   [`kd_api::GenericRow`]);
//! - `browser`: the generic table of a host ([`KindBrowser`], fed by [`KindFeed`]s);
//! - `fetch`: the live list, watch and snapshot loop ([`run_table`]), the GET of one
//!   object and its Events;
//! - `sanitize`: the sanitizer of a full object (no annotation outside the allowlist,
//!   no `managedFields`, no Secret data);
//! - `detail`: the detail view of one object ([`resource_detail_view`]).
//!
//! Rows live in memory only: nothing here writes the store or a log. Depends on
//! `model`, `table`, `kinds`, `watch` and `live`.

mod browser;
mod detail;
mod fetch;
mod row;
mod sanitize;
mod table;

/// What [`KindBrowser::set_volumes`] fills the rows of the claims with.
pub use crate::usage_history::VolumesSeen;

pub use self::browser::{KindBrowser, KindFeed, Published};
pub(crate) use self::detail::tabs_of;
pub use self::detail::{ObjectState, resource_detail_view};
pub use self::fetch::{
    ObjectEvents, ObjectOutcome, TABLE_MEDIA_TYPE, fetch_events, fetch_object, read_events,
    read_events_of, resource_spec, run_table,
};
pub use self::row::compare_cells;
pub use self::sanitize::sanitize_object;
pub use self::table::{
    MAX_CELL_CHARS, RawRow, RowMeta, TableConverter, TableError, TablePage, TableWatchEvent,
    cell_of, fallback_columns, namespaces_of, parse_metadata_list, parse_table, parse_table_with,
    parse_watch_line, parse_watch_line_with,
};

#[cfg(test)]
mod tests;
