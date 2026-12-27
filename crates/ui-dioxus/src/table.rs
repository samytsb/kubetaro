//! Table helpers that do not need a webview: the window of rows to render (the UI
//! virtualizes the published view itself), the column widths (sized by what the columns
//! hold, [`fit_columns`]), scroll targets, sort toggling, status colors and stale scopes.

use kd_api::rows::Severity;
use kd_api::view::{SectionFreshness, SortColumn, SortDirection, SortSpec, TableId};
use kd_api::{Freshness, Kind};
use kd_shell::HostStatus;
use kd_tokens::layout;

use crate::text::{Face, LONG_STATUS, face_width};

/// Height of one row, in pixels (34 px).
pub const ROW_HEIGHT: f64 = layout::TABLE_ROW_HEIGHT as f64;

/// Rows rendered above and below the visible ones, so that a fast scroll never shows an
/// empty band before the next render.
pub const OVERSCAN_ROWS: usize = 8;

/// The rows to render for one scroll position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowWindow {
    /// First rendered row.
    pub start: usize,
    /// Number of rendered rows.
    pub len: usize,
    /// First row actually visible.
    pub visible_start: usize,
    /// Number of rows actually visible.
    pub visible_len: usize,
    /// Number of rows of the view.
    pub row_count: usize,
}

impl RowWindow {
    /// Height of the spacer above the rendered rows, in pixels.
    pub fn top_spacer(&self) -> f64 {
        rows_height(self.start)
    }

    /// Height of the spacer below the rendered rows, in pixels.
    pub fn bottom_spacer(&self) -> f64 {
        rows_height(self.row_count.saturating_sub(self.start + self.len))
    }
}

/// The height of `count` rows, in pixels.
pub fn rows_height(count: usize) -> f64 {
    // Row counts stay far below 2^52: the conversion is exact.
    count as f64 * ROW_HEIGHT
}

/// The rows to render when the table is scrolled to `scroll_top` and shows
/// `viewport_height` pixels of rows.
pub fn row_window(row_count: usize, scroll_top: f64, viewport_height: f64) -> RowWindow {
    let first = whole_rows(scroll_top).min(row_count);
    let visible = whole_rows(viewport_height.max(0.0) + ROW_HEIGHT - 1.0).max(1);
    let visible_len = visible.min(row_count - first);
    let start = first.saturating_sub(OVERSCAN_ROWS);
    let end = (first + visible + OVERSCAN_ROWS).min(row_count);
    RowWindow {
        start,
        len: end - start,
        visible_start: first,
        visible_len,
        row_count,
    }
}

/// How many whole rows fit in `pixels` (0 for a negative or invalid value).
fn whole_rows(pixels: f64) -> usize {
    let rows = (pixels / ROW_HEIGHT).floor();
    if rows.is_finite() && rows > 0.0 {
        // Finite, positive and floored: the cast keeps the value.
        rows as usize
    } else {
        0
    }
}

/// The scroll offset that brings row `index` into view, `None` when it is visible.
pub fn reveal_scroll_top(index: usize, scroll_top: f64, viewport_height: f64) -> Option<f64> {
    let top = rows_height(index);
    let bottom = top + ROW_HEIGHT;
    if top < scroll_top {
        Some(top)
    } else if bottom > scroll_top + viewport_height {
        Some((bottom - viewport_height).max(0.0))
    } else {
        None
    }
}

/// The number of whole rows a page key moves.
pub fn page_rows(viewport_height: f64) -> usize {
    whole_rows(viewport_height).max(1)
}

/// The sort after a click on the header of `clicked`: the same column flips its
/// direction, another column starts in its natural direction. The default sort
/// (severity) is shown on the Status column, so a click there sorts by status.
pub fn next_sort(current: SortSpec, clicked: SortColumn) -> SortSpec {
    if current.column == clicked {
        return SortSpec {
            column: clicked,
            direction: flip(current.direction),
        };
    }
    SortSpec {
        column: clicked,
        direction: natural_direction(clicked),
    }
}

/// The first direction of a column: largest first for severity, restarts, CPU, memory and
/// how full a volume is, smallest first otherwise.
pub fn natural_direction(column: SortColumn) -> SortDirection {
    match column {
        SortColumn::Severity
        | SortColumn::Restarts
        | SortColumn::Cpu
        | SortColumn::Memory
        | SortColumn::Filled => SortDirection::Descending,
        _ => SortDirection::Ascending,
    }
}

fn flip(direction: SortDirection) -> SortDirection {
    match direction {
        SortDirection::Ascending => SortDirection::Descending,
        SortDirection::Descending => SortDirection::Ascending,
    }
}

/// The arrow shown in the header of `column` for the sort `sort`, if it is the sorted
/// column. The severity sort shows on the Status (or State) column.
pub fn sort_arrow(sort: SortSpec, column: SortColumn) -> Option<&'static str> {
    let shown_on = match sort.column {
        SortColumn::Severity => matches!(column, SortColumn::Status | SortColumn::State),
        other => other == column,
    };
    if !shown_on {
        return None;
    }
    Some(match sort.direction {
        SortDirection::Ascending => "↑",
        SortDirection::Descending => "↓",
    })
}

/// The color family of a status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    /// Green dot: Running and ready.
    Good,
    /// Amber: Pending, ContainerCreating, not ready.
    Warning,
    /// Red: CrashLoopBackOff, CreateContainerConfigError, OOMKilled, errors.
    Critical,
    /// Neutral ring: Init:x/y, Terminating.
    Progress,
    /// Grey: Completed, unknown.
    Done,
}

impl StatusTone {
    /// The tone alone, for a dot that has a class of its own (`.d0`, app.css).
    pub fn code(self) -> &'static str {
        match self {
            StatusTone::Good => "ok",
            StatusTone::Warning => "warn",
            StatusTone::Critical => "crit",
            StatusTone::Progress => "prog",
            StatusTone::Done => "done",
        }
    }

    /// The CSS class of the tone.
    pub fn css_class(self) -> &'static str {
        match self {
            StatusTone::Good => "st ok",
            StatusTone::Warning => "st warn",
            StatusTone::Critical => "st crit",
            StatusTone::Progress => "st prog",
            StatusTone::Done => "st done",
        }
    }
}

/// The tone of a Pod status (the kubectl string) with its severity.
pub fn pod_status_tone(status: &str, severity: Severity) -> StatusTone {
    if severity == Severity::Failing {
        return StatusTone::Critical;
    }
    if status == "Completed" || status == "Succeeded" {
        return StatusTone::Done;
    }
    if status.starts_with("Init:") || status == "Terminating" || status == "PodInitializing" {
        return StatusTone::Progress;
    }
    match severity {
        Severity::Failing => StatusTone::Critical,
        Severity::Warning => StatusTone::Warning,
        Severity::Progressing => StatusTone::Warning,
        Severity::Unknown => StatusTone::Done,
        Severity::Healthy => StatusTone::Good,
    }
}

/// The scopes of a table whose data is possibly stale: only their rows are desaturated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaleScopes {
    whole_kind: bool,
    namespaces: Vec<String>,
}

impl StaleScopes {
    /// The possibly stale scopes among `sections`.
    pub fn from_sections(sections: &[SectionFreshness]) -> StaleScopes {
        let mut scopes = StaleScopes::default();
        for section in sections {
            if !matches!(section.freshness, Freshness::PossiblyStale { .. }) {
                continue;
            }
            match &section.namespace {
                Some(namespace) => scopes.namespaces.push(namespace.clone()),
                None => scopes.whole_kind = true,
            }
        }
        scopes
    }

    /// Whether a row of `namespace` is possibly stale.
    pub fn contains(&self, namespace: Option<&str>) -> bool {
        self.whole_kind
            || namespace.is_some_and(|namespace| self.namespaces.iter().any(|n| n == namespace))
    }
}

/// The progress of the initial lists of one kind, summed over its watches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListTotals {
    /// Objects received so far.
    pub received: usize,
    /// Objects expected.
    pub expected: usize,
    /// Every list of the kind is done.
    pub done: bool,
}

impl ListTotals {
    /// The share received, from 0 to 1, for the 2 px progress bar.
    pub fn fraction(&self) -> f64 {
        if self.expected == 0 {
            return if self.done { 1.0 } else { 0.0 };
        }
        // Object counts stay far below 2^52: the conversions are exact.
        (self.received as f64 / self.expected as f64).clamp(0.0, 1.0)
    }
}

/// The progress of the lists of `kind`, `None` when the host lists none.
pub fn list_totals(status: &HostStatus, kind: Kind) -> Option<ListTotals> {
    let mut totals: Option<ListTotals> = None;
    for list in status.lists.iter().filter(|list| list.kind == kind) {
        let sum = totals.get_or_insert(ListTotals {
            received: 0,
            expected: 0,
            done: true,
        });
        sum.received += list.received;
        sum.expected += list.expected;
        sum.done &= list.done;
    }
    totals
}

/// The room of a name in a name column `column_width` px wide (its padding included), for
/// [`crate::text::middle_fit`]. A few pixels stay in reserve, so that a rounding never lets
/// the browser add its own ellipsis at the end after the one of the middle.
pub fn name_room(column_width: f64) -> f64 {
    column_width - padding(0) - NAME_RESERVE
}

/// The pixels [`name_room`] keeps back.
const NAME_RESERVE: f64 = 3.0;

/// The left padding of the name: the dot of the row stands in it (2 px, the 9 px of the
/// dot, then 9 px; `.cell.id` and `.d0`, app.css), whether the row has one or not, so that
/// the names of a list start on one line.
pub const NAME_PADDING_LEFT: f64 = 20.0;

/// What the rows and the header leave at each side of the list (`.row` and `.thead`,
/// app.css).
pub const ROW_INSET: f64 = 6.0;

/// The first track of every list: the box that checks a row (V10, `.rcheck`, lists.css).
pub const CHECK_WIDTH: f64 = kd_tokens::room::size::LIST_CHECK as f64;

/// The room the bar of the checked rows takes at the bottom of a list: its height and its
/// two margins. The last row ends above it, and the current row is never under it.
pub const SELECTION_ROOM: f64 =
    (kd_tokens::room::size::SELECTION_BAR + 2.0 * kd_tokens::room::size::MD) as f64;

/// The side padding of the other cells of a list (`.center.list .cell`, lists.css).
pub const CELL_PADDING: f64 = 10.0;

/// The last track of every list: the "⋮" of the menu of the row
/// ([`crate::row_menu`]), an icon button (`--icon-button`) and the inset of the row once
/// more on its right (`.rmenu`, lists.css). The last column keeps the padding of the other
/// cells on its right; the columns share the width of the table less this track and the
/// one of the box ([`columns_width`]).
pub const ROW_MENU_WIDTH: f64 = layout::ICON_BUTTON_SIZE as f64 + ROW_INSET;

/// The width the columns of a list `table_width` px wide share: the insets of the rows
/// ([`ROW_INSET`]), the track of the box ([`CHECK_WIDTH`]) and the "⋮" track
/// ([`ROW_MENU_WIDTH`]) take the rest.
pub fn columns_width(table_width: f64) -> f64 {
    (table_width - 2.0 * ROW_INSET - CHECK_WIDTH - ROW_MENU_WIDTH).max(0.0)
}

/// Adds the track of the box ([`CHECK_WIDTH`]) before the columns of `fit`, laid out in
/// [`columns_width`], and the "⋮" track of the rows ([`ROW_MENU_WIDTH`]) after them.
pub fn with_side_tracks(mut fit: Fit) -> Fit {
    fit.template = format!("{CHECK_WIDTH}px {} {ROW_MENU_WIDTH}px", fit.template);
    fit
}

/// The height of the rows one can see: less the room of the bar of the checked rows while
/// it is there. The page keys and [`reveal_scroll_top`] count with it, never with the
/// whole viewport, so that no key leaves the current row under the bar.
pub fn free_height(viewport_height: f64, checking: bool) -> f64 {
    if checking {
        (viewport_height - SELECTION_ROOM).max(ROW_HEIGHT)
    } else {
        viewport_height
    }
}

/// Font size of the cells, in pixels (the roles `cell` and `cell-long` of `DESIGN.md`).
pub const CELL_FONT_SIZE: f64 = 12.5;

/// Font size of the headers, in pixels (the role `caption`, as wide as a cell).
pub const HEADER_FONT_SIZE: f64 = 12.0;

/// The widest a column other than the name asks for its values ([`Want::grow`]): one
/// long value does not eat the table (240 px with its padding).
pub const VALUE_CAP: f64 = 220.0;

/// One column of a list, for [`fit_columns`]: how narrow it may get when its values are
/// longer (its padding included) and its share of the room left (0: none).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    /// The narrowest width its values may be cut to, in pixels (never past its header).
    pub min: f64,
    /// Its share of the room left over the wanted widths, as a CSS `fr` (0: none).
    pub fr: f64,
}

/// The narrowest width of a column whose values are never cut (statuses, times,
/// numbers): it keeps its wanted width, or goes away.
pub const NEVER_CUT: f64 = f64::INFINITY;

impl Track {
    /// A column that keeps its wanted width when there is room to spare.
    pub const fn fixed(min: f64) -> Track {
        Track { min, fr: 0.0 }
    }

    /// A column that also takes `fr` of the room to spare.
    pub const fn flexible(min: f64, fr: f64) -> Track {
        Track { min, fr }
    }
}

/// How a narrower table gives room, one step at a time: a column goes away, or its
/// header gives up its text for its short form (a symbol, the label in its tooltip).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Give {
    /// The column at this index goes away.
    Drop(usize),
    /// The header of the column at this index takes its short form.
    Short(usize),
}

/// What one column of a list wants, padding excluded, for [`fit_columns`]: the widest
/// of its header and of its values drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Want {
    /// Its header: the text and the sort arrow ([`header_width`]).
    pub header: f64,
    /// Its header in its short form ([`Give::Short`]); the header when it has none.
    pub short_header: f64,
    /// Its widest value drawn: capped at [`VALUE_CAP`], the name at [`NAME_CAP`]
    /// ([`name_want`]).
    pub value: f64,
}

impl Want {
    /// A column with this header and no value measured yet.
    pub fn new(header: f64) -> Want {
        Want {
            header,
            short_header: header,
            value: 0.0,
        }
    }

    /// Widens the column for a value `width` px wide, up to [`VALUE_CAP`].
    pub fn grow(&mut self, width: f64) {
        self.value = self.value.max(width.min(VALUE_CAP));
    }

    /// The widest of two measures of the same column.
    fn max(self, other: Want) -> Want {
        Want {
            header: self.header.max(other.header),
            short_header: self.short_header.max(other.short_header),
            value: self.value.max(other.value),
        }
    }
}

/// The width a header takes, padding excluded: its text and, on the sorted column, the
/// arrow after a 4 px gap. The sorted header is bolder: every header has the room of it, so
/// that no column moves with the sort.
pub fn header_width(label: &str, sorted: bool) -> f64 {
    let width = |text: &str| face_width(text, HEADER_FONT_SIZE, Face::Strong) * SORTED_WIDER;
    if sorted {
        width(label) + f64::from(layout::SPACE_1) + width("↓")
    } else {
        width(label)
    }
}

/// How much wider the letters of the sorted header (`wght` 590) are than those of a name
/// (540).
const SORTED_WIDER: f64 = 1.02;

/// The width of the value of a plain cell.
pub fn cell_width(text: &str) -> f64 {
    face_width(text, CELL_FONT_SIZE, Face::Cell)
}

/// The widest an age gets in its first two years ([`kd_catalog::format::age`]).
const LONGEST_AGE: &str = "7h59m";

/// The width of an age, never less than the one of [`LONGEST_AGE`]: an age that gets a letter
/// longer would move the other columns.
pub fn age_width(text: &str) -> f64 {
    cell_width(text).max(cell_width(LONGEST_AGE))
}

/// Whether a status is condensed so that it is never cut: more than [`LONG_STATUS`] letters
/// (`.st.lg`, app.css).
pub fn is_long_status(text: &str) -> bool {
    text.chars().count() > LONG_STATUS
}

/// The width of a status, as wide as when it fails (a calm one is lighter).
pub fn status_width(text: &str) -> f64 {
    let face = if is_long_status(text) {
        Face::Condensed
    } else {
        Face::Strong
    };
    face_width(text, CELL_FONT_SIZE, face)
}

/// The columns of a list laid out for a width: which are shown, which have a short
/// header, the width of each, the CSS grid template of the shown ones, and the width of
/// the first (the name).
#[derive(Debug, Clone, PartialEq)]
pub struct Fit {
    /// Whether each column is shown.
    pub shown: Vec<bool>,
    /// Whether each column has its short header (a symbol, the label in its tooltip).
    pub short: Vec<bool>,
    /// The width of each column, its padding included (0 when it is not shown).
    pub widths: Vec<f64>,
    /// `grid-template-columns` of the shown columns: the name takes what the others
    /// leave (its computed width when the table is as wide as asked).
    pub template: String,
    /// The width of the first column, in pixels.
    pub first_width: f64,
}

/// The widest a name that the name column of a list aims to show whole ([`name_want`]),
/// about 35 letters: a longer one is cut in its middle.
pub const NAME_CAP: f64 = 220.0;

/// The width of a name.
pub fn name_width(name: &str) -> f64 {
    face_width(name, CELL_FONT_SIZE, Face::Strong)
}

/// The width the name column wants, padding excluded, for the widest of the `names` drawn,
/// at most [`NAME_CAP`]: with the reserve of [`name_room`], so that a column of that width
/// shows them whole.
pub fn name_want<'a>(names: impl Iterator<Item = &'a str>) -> f64 {
    names.map(name_width).fold(0.0, f64::max).min(NAME_CAP) + NAME_RESERVE
}

/// The padding of the column at `index` (the first follows the track of the box and holds
/// the dot of the row, the "⋮" track after the last one holds the panel edge,
/// [`ROW_MENU_WIDTH`]).
fn padding(index: usize) -> f64 {
    let left = if index == 0 {
        NAME_PADDING_LEFT
    } else {
        CELL_PADDING
    };
    left + CELL_PADDING
}

/// The wanted and the narrowest width of each column shown, padding included (0 for
/// the others). A column wants the widest of its header and of its values; it may be
/// cut down to its track's narrowest width but never past its header (its short form
/// once given); the name, down to its track's narrowest width.
fn bounds(
    tracks: &[Track],
    wants: &[Want],
    shown: &[bool],
    short: &[bool],
) -> (Vec<f64>, Vec<f64>) {
    let mut wanted = vec![0.0; tracks.len()];
    let mut floors = vec![0.0; tracks.len()];
    for (index, track) in tracks.iter().enumerate() {
        if !shown[index] {
            continue;
        }
        let pad = padding(index);
        let want = wants.get(index).copied().unwrap_or_default();
        let header = pad
            + if short[index] {
                want.short_header
            } else {
                want.header
            };
        wanted[index] = (want.value + pad).max(header);
        floors[index] = if index == 0 {
            track.min.min(wanted[index])
        } else {
            header.max(track.min.min(wanted[index]))
        };
    }
    (wanted, floors)
}

/// Lays out the columns of a list in `width` px from what they want ([`Want`]): every
/// column gets its wanted width when they all fit, and the room to spare goes to the
/// flexible ones by their `fr`. Otherwise the steps of `gives` apply in order while the
/// wanted widths do not fit: the first `early` ones always, a later one only when the
/// room missing is more than a third of what it frees, or when the narrowest widths do
/// not fit (a column a few pixels short does not go: the widest values are cut). Then
/// the columns with the most room over their narrowest width give it first, the name
/// last (it is cut in its middle). The first column is never given up.
pub fn fit_columns(
    tracks: &[Track],
    wants: &[Want],
    gives: &[Give],
    early: usize,
    width: f64,
) -> Fit {
    fit_columns_hiding(tracks, wants, gives, early, width, &[])
}

/// [`fit_columns`] without the columns `hidden` marks (the column chooser of the list,
/// [`crate::columns`]; the first column is never hidden): they take no room, and a step
/// of `gives` that drops one of them frees nothing.
pub fn fit_columns_hiding(
    tracks: &[Track],
    wants: &[Want],
    gives: &[Give],
    early: usize,
    width: f64,
    hidden: &[bool],
) -> Fit {
    let mut shown: Vec<bool> = (0..tracks.len())
        .map(|index| index == 0 || !hidden.get(index).copied().unwrap_or(false))
        .collect();
    let mut short = vec![false; tracks.len()];
    for (step, give) in gives.iter().enumerate() {
        let (wanted, floors) = bounds(tracks, wants, &shown, &short);
        let missing = wanted.iter().sum::<f64>() - width;
        if missing <= 0.0 {
            break;
        }
        let (mut next_shown, mut next_short) = (shown.clone(), short.clone());
        match *give {
            Give::Drop(index) if index > 0 && index < tracks.len() => next_shown[index] = false,
            Give::Short(index) if index < tracks.len() => next_short[index] = true,
            _ => {}
        }
        if step >= early && floors.iter().sum::<f64>() <= width {
            let (after, _) = bounds(tracks, wants, &next_shown, &next_short);
            let freed = wanted.iter().sum::<f64>() - after.iter().sum::<f64>();
            if missing * 3.0 <= freed {
                break;
            }
        }
        shown = next_shown;
        short = next_short;
    }
    let (wanted, floors) = bounds(tracks, wants, &shown, &short);
    let mut widths = wanted.clone();
    let spare = width - wanted.iter().sum::<f64>();
    if spare >= 0.0 {
        share_spare(&mut widths, tracks, &shown, spare);
    } else {
        let missing = -spare;
        let given = take_room(&mut widths[1..], &floors[1..], missing);
        if let Some(first) = widths.first_mut() {
            *first = (*first - (missing - given)).max(0.0);
        }
    }
    let template = widths
        .iter()
        .enumerate()
        .filter(|(index, _)| shown[*index])
        .map(|(index, width)| {
            if index == 0 {
                // The name takes what the others leave: the room a table really has
                // (a classic scroll bar, a header row wider than the rows) is absorbed
                // there.
                "minmax(0, 1fr)".to_string()
            } else {
                format!("{width:.2}px")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let first_width = widths.first().copied().unwrap_or(0.0);
    Fit {
        shown,
        short,
        widths,
        template,
        first_width,
    }
}

/// Shares `spare` px among the flexible columns shown, by their `fr` (to the name when
/// none is flexible).
fn share_spare(widths: &mut [f64], tracks: &[Track], shown: &[bool], spare: f64) {
    let total_fr: f64 = tracks
        .iter()
        .zip(shown)
        .filter(|(_, shown)| **shown)
        .map(|(track, _)| track.fr)
        .sum();
    if total_fr <= 0.0 {
        if let Some(first) = widths.first_mut() {
            *first += spare;
        }
        return;
    }
    for ((width, track), shown) in widths.iter_mut().zip(tracks).zip(shown) {
        if *shown {
            *width += spare * track.fr / total_fr;
        }
    }
}

/// Takes up to `missing` px from `widths`, never under `floors`: all it can from the
/// column with the most room over its floor first (usually the one with a long value
/// alone: one column cut in a few rows rather than several in many), then from the
/// next. Returns what it took.
fn take_room(widths: &mut [f64], floors: &[f64], missing: f64) -> f64 {
    let mut order: Vec<usize> = (0..widths.len()).collect();
    let room = |index: usize| (widths[index] - floors[index]).max(0.0);
    order.sort_by(|a, b| room(*b).total_cmp(&room(*a)));
    let mut taken = 0.0;
    for index in order {
        let take = (widths[index] - floors[index])
            .max(0.0)
            .min(missing - taken);
        widths[index] -= take;
        taken += take;
    }
    taken
}

/// The wanted widths of the columns of each list, kept across renders so that they only
/// grow while the same list scrolls or its selection moves ([`ColumnMemory::remember`]).
#[derive(Debug, Default)]
pub struct ColumnMemory {
    lists: Vec<(TableId, u64, Vec<Want>)>,
}

impl ColumnMemory {
    /// `wants`, measured on the rows drawn now, never narrower than those remembered for
    /// the same `list` of `table` ([`list_key`]: the rows, sort, view, filter, namespace,
    /// width and language); another list starts again from `wants`.
    pub fn remember(&mut self, table: TableId, list: u64, mut wants: Vec<Want>) -> Vec<Want> {
        match self.lists.iter_mut().find(|(known, ..)| *known == table) {
            Some(entry) => {
                if entry.1 == list && entry.2.len() == wants.len() {
                    for (want, before) in wants.iter_mut().zip(&entry.2) {
                        *want = want.max(*before);
                    }
                }
                entry.1 = list;
                entry.2.clone_from(&wants);
            }
            None => self.lists.push((table, list, wants.clone())),
        }
        wants
    }
}

/// A hash of what makes a list another one for [`ColumnMemory`].
pub fn list_key(parts: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// The columns of the Pods list ([`kd_catalog::PODS_COLUMNS`]: Name, Namespace, Ready,
/// Status, Restarts, CPU, Memory, Node, Age). The numbers and the status are never cut.
pub const PODS_TRACKS: [Track; 9] = [
    Track::flexible(180.0, 1.3),
    Track::flexible(80.0, 0.45),
    Track::fixed(NEVER_CUT),
    Track::flexible(NEVER_CUT, 1.0),
    Track::fixed(NEVER_CUT),
    Track::fixed(NEVER_CUT),
    Track::fixed(NEVER_CUT),
    Track::flexible(120.0, 0.8),
    Track::fixed(NEVER_CUT),
];

/// How the Pods list gives room: Node goes first, then the Restarts header gives up
/// its text, then Memory and CPU go (all as soon as the wanted widths do not fit:
/// [`PODS_EARLY_GIVES`]).
pub const PODS_GIVES: [Give; 4] = [Give::Drop(7), Give::Short(4), Give::Drop(6), Give::Drop(5)];

/// The steps of [`PODS_GIVES`] that apply before a value is cut.
pub const PODS_EARLY_GIVES: usize = PODS_GIVES.len();

/// The columns of the ExternalSecrets list (Name, Namespace, Store, State, Last
/// success, then the "24 h" column).
pub const ESO_TRACKS: [Track; 6] = [
    Track::flexible(180.0, 1.3),
    Track::flexible(92.0, 0.45),
    Track::flexible(100.0, 0.6),
    Track::flexible(NEVER_CUT, 0.5),
    Track::fixed(NEVER_CUT),
    Track::flexible(NEVER_CUT, 0.9),
];

/// The width the "24 h" strip of the ExternalSecrets list asks for: an hour 3 px wide
/// and its 1 px gap (it takes its share of the room to spare).
pub const ESO_HISTORY_WIDTH: f64 = 96.0;

/// How the ExternalSecrets list gives room: the "24 h" column goes first, then Store.
pub const ESO_GIVES: [Give; 2] = [Give::Drop(5), Give::Drop(2)];

/// The steps of [`ESO_GIVES`] that apply as soon as the wanted widths do not fit: the
/// "24 h" strip. Store goes only when much more room is missing (a namespace a few
/// pixels short is cut, not the stores of every row).
pub const ESO_EARLY_GIVES: usize = 1;

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;

    #[test]
    fn the_window_covers_the_viewport_and_the_overscan() {
        // 34 px rows: 640 px show 19 rows (the last one cut), plus 8 of overscan.
        assert_eq!(ROW_HEIGHT, 34.0);
        let window = row_window(50_000, 0.0, 640.0);
        assert_eq!(window.start, 0);
        assert_eq!(window.visible_start, 0);
        assert_eq!(window.visible_len, 19);
        assert_eq!(window.len, 27);
        assert_eq!(window.top_spacer(), 0.0);
        assert_eq!(window.bottom_spacer(), rows_height(50_000 - 27));
    }

    #[test]
    fn no_age_of_the_first_two_years_is_wider_than_its_column() {
        for age in ["119s", "9m59s", "179m", "7h59m", "47h", "7d23h", "729d"] {
            assert_eq!(age_width(age), age_width("1s"), "{age}");
        }
    }

    #[test]
    fn the_window_follows_the_scroll_and_stops_at_the_end() {
        let window = row_window(100, ROW_HEIGHT * 50.0 + 5.0, 340.0);
        assert_eq!(window.visible_start, 50);
        assert_eq!(window.start, 42);
        let end = row_window(100, ROW_HEIGHT * 95.0, 340.0);
        assert_eq!(end.start + end.len, 100);
        assert_eq!(end.visible_len, 5);
        assert_eq!(end.bottom_spacer(), 0.0);
    }

    #[test]
    fn an_empty_view_renders_nothing() {
        let window = row_window(0, 0.0, 640.0);
        assert_eq!((window.start, window.len, window.visible_len), (0, 0, 0));
    }

    #[test]
    fn reveal_scrolls_only_when_needed() {
        assert_eq!(reveal_scroll_top(3, 0.0, 340.0), None);
        assert_eq!(reveal_scroll_top(10, 0.0, 340.0), Some(34.0));
        assert_eq!(reveal_scroll_top(2, 340.0, 340.0), Some(68.0));
    }

    /// The bar of the checked rows (44 px, 14 px over the edge) covers 72 px of the list: a
    /// row under it is revealed above it, and a page is shorter. The track of the box and
    /// the one of the "⋮" are out of the width the columns share.
    #[test]
    fn the_bar_and_the_boxes_take_their_room() {
        assert_eq!((CHECK_WIDTH, SELECTION_ROOM), (32.0, 72.0));
        let free = free_height(340.0, true);
        assert_eq!((free, free_height(340.0, false)), (268.0, 340.0));
        assert_eq!(reveal_scroll_top(9, 0.0, 340.0), None);
        assert_eq!(reveal_scroll_top(9, 0.0, free), Some(72.0));
        assert_eq!((page_rows(340.0), page_rows(free)), (10, 7));
        assert_eq!(free_height(60.0, true), ROW_HEIGHT, "one row at least");
        assert_eq!(columns_width(1224.0), 1224.0 - 12.0 - 32.0 - 30.0);
        let fit = with_side_tracks(fit_columns(
            &PODS_TRACKS,
            &pod_wants("Restarts", 27, "CrashLoopBackOff"),
            &PODS_GIVES,
            PODS_EARLY_GIVES,
            columns_width(1224.0),
        ));
        assert!(fit.template.starts_with("32px minmax(0, 1fr) "));
        assert!(fit.template.ends_with(" 30px"), "{}", fit.template);
    }

    /// A Pod name of `letters` letters ("exporter-w2jwc67lwt-229lh"...).
    fn pod_name(letters: usize) -> String {
        "exporter-gateway-w2jwc67lwt-229lh-7f9c4d"[..letters].to_string()
    }

    /// Whether a name of `letters` letters shows whole in `fit`.
    fn name_shows(fit: &Fit, letters: usize) -> bool {
        name_width(&pod_name(letters)) <= name_room(fit.first_width) + 0.01
    }

    /// The columns of the Pods list of frame A2, measured as the list measures them:
    /// `restarts` is the label of the Restarts header ("Neustarts" in German), the
    /// longest name drawn has `name` characters, the longest status is `status`.
    fn pod_wants(restarts: &str, name: usize, status: &str) -> Vec<Want> {
        let labels = [
            "Name",
            "Namespace",
            "Ready",
            "Status",
            restarts,
            "CPU",
            "Memory",
            "Node",
            "Age",
        ];
        let mut wants: Vec<Want> = labels
            .iter()
            .enumerate()
            // The default sort shows its arrow on Status.
            .map(|(index, label)| Want::new(header_width(label, index == 3)))
            .collect();
        wants[4].short_header = header_width("↻", false);
        wants[0].value = name_want([pod_name(name).as_str()].into_iter());
        wants[1].grow(cell_width("analytics"));
        wants[2].grow(cell_width("0/1"));
        wants[3].grow(status_width(status));
        wants[4].grow(cell_width("36"));
        // The number and its bar (`ui::usage::cell_width`).
        wants[5].grow(cell_width("460m") + 48.0);
        wants[6].grow(cell_width("812 Mi") + 48.0);
        wants[7].grow(cell_width("kwok-node-3870"));
        wants[8].grow(cell_width("160m"));
        wants
    }

    /// The columns of a cluster without metrics-server: CPU and Memory are not there.
    const UNMEASURED: [bool; 9] = [false, false, false, false, false, true, true, false, false];

    /// The Pods list of [`UNMEASURED`] in `width`.
    fn pods_fit(wants: &[Want], width: f64) -> Fit {
        fit_columns_hiding(
            &PODS_TRACKS,
            wants,
            &PODS_GIVES,
            PODS_EARLY_GIVES,
            width,
            &UNMEASURED,
        )
    }

    /// Whether `fit` shows every column the list has.
    fn all_shown(fit: &Fit) -> bool {
        fit.shown
            .iter()
            .zip(UNMEASURED)
            .all(|(shown, absent)| *shown != absent)
    }

    /// The columns of the ExternalSecrets list of the dataset ("payment-gateway",
    /// "recommendations", "vault-backend"), its names of `name` characters.
    fn eso_wants(name: usize) -> Vec<Want> {
        let labels = [
            "Name",
            "Namespace",
            "Store",
            "State",
            "Last success",
            "24 h",
        ];
        let mut wants: Vec<Want> = labels
            .iter()
            .enumerate()
            .map(|(index, label)| Want::new(header_width(label, index == 3)))
            .collect();
        wants[0].value = name_want([pod_name(name).as_str()].into_iter());
        wants[1].grow(cell_width("recommendations"));
        wants[2].grow(cell_width("vault-backend"));
        wants[3].grow(status_width("Failing"));
        wants[4].grow(cell_width("3h47m"));
        wants[5].grow(ESO_HISTORY_WIDTH);
        wants
    }

    /// Whether no shown column of `fit` is narrower than it wants.
    fn nothing_cut(tracks: &[Track], wants: &[Want], fit: &Fit) -> bool {
        let (wanted, _) = bounds(tracks, wants, &fit.shown, &fit.short);
        fit.widths
            .iter()
            .zip(&wanted)
            .all(|(width, wanted)| *width >= wanted - 0.01)
    }

    /// What the columns share with the sidebar open, in a window of 1 440 px and in the
    /// narrowest one (1 100 px), then in two lists short of room.
    const WIDE: f64 = 1224.0 - 74.0;
    const NARROW: f64 = 1100.0 - 216.0 - 74.0;
    const SHORT: f64 = 600.0;
    const SHORTER: f64 = 530.0;

    /// When the wanted widths fit, every column gets its own, the names show whole, and
    /// the whole width is used.
    #[test]
    fn wanted_widths_that_fit_cut_nothing() {
        for restarts in ["Restarts", "Neustarts"] {
            let wants = pod_wants(restarts, 27, "CrashLoopBackOff");
            for width in [WIDE, NARROW] {
                let fit = pods_fit(&wants, width);
                assert!(all_shown(&fit), "{restarts} {width}");
                assert!(fit.short.iter().all(|short| !short));
                assert!(
                    nothing_cut(&PODS_TRACKS, &wants, &fit),
                    "{restarts} {width}"
                );
                assert!(name_shows(&fit, 27));
                let total: f64 = fit.widths.iter().sum();
                assert!((total - width).abs() < 0.01, "{total} for {width}");
            }
        }
        // The template: the name takes what the others leave, the others in pixels.
        let wants = pod_wants("Restarts", 27, "CrashLoopBackOff");
        let fit = pods_fit(&wants, WIDE);
        assert!(
            fit.template.starts_with("minmax(0, 1fr) "),
            "{}",
            fit.template
        );
        assert_eq!(fit.template.matches("px").count(), 6);
        // Short values leave room: the fixed columns keep their own width, the room to
        // spare goes to the flexible ones.
        let ready = fit.widths[2];
        let (wanted, _) = bounds(&PODS_TRACKS, &wants, &fit.shown, &fit.short);
        assert_eq!(ready, wanted[2]);
        assert!(fit.widths[1] > wanted[1] && fit.first_width > wanted[0]);
    }

    /// A long header stays whole when the table has the room ("Neustarts" was cut at
    /// "Neustar…" in a 76 px column, "Health Status" in a generic one).
    #[test]
    fn a_long_header_stays_whole_when_there_is_room() {
        let neustarts = header_width("Neustarts", false) + 2.0 * CELL_PADDING;
        for width in [WIDE, SHORT, NARROW] {
            let wants = pod_wants("Neustarts", 27, "CrashLoopBackOff");
            let fit = pods_fit(&wants, width);
            assert!(!fit.short[4], "{width}");
            assert!(fit.widths[4] >= neustarts, "{width}: {}", fit.widths[4]);
        }
        // A generic list: Name, Namespace, Sync Status, Health Status, Revision; the
        // short values of a column never make its header narrower.
        let tracks = [
            Track::flexible(180.0, 2.2),
            Track::flexible(96.0, 0.8),
            Track::flexible(80.0, 1.0),
            Track::flexible(80.0, 1.0),
            Track::flexible(80.0, 1.0),
        ];
        let mut wants: Vec<Want> = [
            "Name",
            "Namespace",
            "Sync Status",
            "Health Status",
            "Revision",
        ]
        .iter()
        .map(|label| Want::new(header_width(label, false)))
        .collect();
        wants[0].value = name_want([pod_name(30).as_str()].into_iter());
        wants[1].grow(cell_width("argocd"));
        wants[2].grow(status_width("Synced"));
        wants[3].grow(status_width("Healthy"));
        wants[4].grow(cell_width("7f3c2a1"));
        let fit = fit_columns(&tracks, &wants, &[Give::Drop(4), Give::Drop(3)], 0, SHORT);
        assert!(fit.shown.iter().all(|shown| *shown));
        assert!(nothing_cut(&tracks, &wants, &fit));
        let health = header_width("Health Status", false) + 2.0 * CELL_PADDING;
        assert!(fit.widths[3] >= health, "{}", fit.widths[3]);
        assert!(name_shows(&fit, 30), "the names show whole");
    }

    /// Short of room, the Pods list gives up Node first, then the text of the Restarts header, before a value is cut; then the columns with the most room over
    /// their narrowest width give it, and the name is cut last.
    #[test]
    fn short_of_room_the_gives_apply_first_and_the_name_is_cut_last() {
        let long = "ingest-worker-eu-west-1-shard-07-5d8f7c9b6-q2w9x";
        assert_eq!(
            name_room(name_want(["redis-0", long].into_iter()) + padding(0)),
            NAME_CAP,
            "capped"
        );
        // The names of frame A2 ("exporter-w2jwc67lwt-229lh"...): 27 characters at most.
        let wants = pod_wants("Restarts", 27, "CrashLoopBackOff");
        let short = pods_fit(&wants, SHORT);
        assert!(!short.shown[7], "Node goes first");
        assert!(short.shown[4] && !short.short[4], "one step is enough");
        assert!(nothing_cut(&PODS_TRACKS, &wants, &short));
        // Longer names and statuses in less room: both steps, then cuts.
        let wants = pod_wants("Neustarts", 30, "CreateContainerConfigError");
        let shorter = pods_fit(&wants, SHORTER);
        assert!(
            !shorter.shown[7] && shorter.short[4],
            "then the Restarts header"
        );
        assert_eq!(shorter.template.matches("px").count(), 5);
        assert!(name_room(shorter.first_width) >= 100.0);
        // At every width: a cut value means both steps were taken, and a cut name means
        // every other column is at its narrowest width.
        let mut width = 900.0;
        while width >= 560.0 {
            let fit = pods_fit(&wants, width);
            let (wanted, floors) = bounds(&PODS_TRACKS, &wants, &fit.shown, &fit.short);
            if !nothing_cut(&PODS_TRACKS, &wants, &fit) {
                assert!(!fit.shown[7] && fit.short[4], "{width}");
            }
            if fit.first_width < wanted[0] - 0.01 {
                for index in (1..wanted.len()).filter(|index| fit.shown[*index]) {
                    assert!(
                        (fit.widths[index] - floors[index]).abs() < 0.01,
                        "{width} {index}"
                    );
                }
            }
            for index in (1..wanted.len()).filter(|index| fit.shown[*index]) {
                assert!(fit.widths[index] >= floors[index] - 0.01, "{width} {index}");
            }
            let total: f64 = fit.widths.iter().sum();
            assert!((total - width).abs() < 0.01, "{width}: {total}");
            width -= 7.0;
        }
        // The column with the most room over its narrowest width gives first.
        let floors = [100.0, 100.0, 100.0];
        let mut widths = [200.0, 120.0, 100.0];
        assert_eq!(take_room(&mut widths, &floors, 50.0), 50.0);
        assert_eq!(widths, [150.0, 120.0, 100.0]);
        assert_eq!(take_room(&mut widths, &floors, 40.0), 40.0);
        assert_eq!(widths, [110.0, 120.0, 100.0], "still the first, alone");
        assert_eq!(
            take_room(&mut widths, &floors, 100.0),
            30.0,
            "never under the floors"
        );
        assert_eq!(widths, floors);
        // The ExternalSecrets list in the least room: the 24 h column goes first; Store stays while the narrowest widths fit (a value is cut instead).
        let eso_names = eso_wants(15);
        let eso = fit_columns(
            &ESO_TRACKS,
            &eso_names,
            &ESO_GIVES,
            ESO_EARLY_GIVES,
            SHORTER,
        );
        assert!(!eso.shown[5], "the 24 h column goes first");
        assert!(eso.shown[2] && nothing_cut(&ESO_TRACKS, &eso_names, &eso));
        // In German ("Letzter Erfolg", "Synchronisiert") a few pixels are missing: a
        // namespace is cut, Store stays.
        let mut german = eso_wants(15);
        german[3].grow(status_width("Synchronisiert"));
        german[4] = Want::new(header_width("Letzter Erfolg", false));
        german[4].grow(cell_width("vor 3h47m"));
        let without_24h = [true, true, true, true, true, false];
        let (wanted, _) = bounds(&ESO_TRACKS, &german, &without_24h, &[false; 6]);
        let eso = fit_columns(
            &ESO_TRACKS,
            &german,
            &ESO_GIVES,
            ESO_EARLY_GIVES,
            wanted.iter().sum::<f64>() - 8.0,
        );
        assert!(!eso.shown[5] && eso.shown[2], "Store stays");
        assert!(!nothing_cut(&ESO_TRACKS, &german, &eso));
        assert!(name_shows(&eso, 15), "the names show whole");
    }

    /// At the narrowest window (1 100 px, the list 874 px wide), the columns of frame A2
    /// fit whole. Narrower, Node gives way before a long name is cut; short names keep
    /// every column at the same width.
    #[test]
    fn columns_give_way_before_a_long_name_is_cut() {
        let long = pod_wants("Restarts", 30, "CrashLoopBackOff");
        let fit = pods_fit(&long, NARROW);
        assert!(all_shown(&fit) && nothing_cut(&PODS_TRACKS, &long, &fit));
        // 40 px short of the wanted widths.
        let (wanted, _) = bounds(&PODS_TRACKS, &long, &fit.shown, &fit.short);
        let tight = wanted.iter().sum::<f64>() - 40.0;
        let pods = pods_fit(&long, tight);
        assert!(!pods.shown[7], "Node gives way for the names");
        assert!(!pods.short[4], "one step is enough");
        assert!(name_shows(&pods, 30));
        let short = pod_wants("Restarts", 14, "CrashLoopBackOff");
        let short_names = pods_fit(&short, tight);
        assert!(all_shown(&short_names));
        assert!(nothing_cut(&PODS_TRACKS, &short, &short_names));
        // Steps past `early` only make the narrowest widths fit: the ExternalSecrets list
        // keeps every column for its names of 15 characters; for names of 30 the 24 h strip
        // goes, Store stays.
        let eso = fit_columns(
            &ESO_TRACKS,
            &eso_wants(15),
            &ESO_GIVES,
            ESO_EARLY_GIVES,
            SHORT,
        );
        assert!(
            eso.shown.iter().all(|shown| *shown),
            "the 24 h column stays"
        );
        assert!(nothing_cut(&ESO_TRACKS, &eso_wants(15), &eso));
        let eso_long = eso_wants(30);
        let eso = fit_columns(&ESO_TRACKS, &eso_long, &ESO_GIVES, ESO_EARLY_GIVES, SHORT);
        assert!(!eso.shown[5] && eso.shown[2]);
    }

    /// Once metrics-server was read, CPU and Memory fit whole in a window of 1 440 px, and
    /// Node makes room for them in the narrowest one. In a list short of room they go before
    /// a name is cut: the detail has the numbers of its object.
    #[test]
    fn cpu_and_memory_never_cut_a_name() {
        let fit = |name: usize, width: f64| {
            let wants = pod_wants("Restarts", name, "CrashLoopBackOff");
            let fit = fit_columns(&PODS_TRACKS, &wants, &PODS_GIVES, PODS_EARLY_GIVES, width);
            assert!(nothing_cut(&PODS_TRACKS, &wants, &fit), "{name} {width}");
            assert!(name_shows(&fit, name), "{name} {width}");
            fit.shown
        };
        assert_eq!(fit(30, WIDE), [true; 9]);
        let narrow = fit(27, NARROW);
        assert!(narrow[5] && narrow[6] && !narrow[7], "Node goes first");
        let short = fit(27, SHORT);
        assert!(!short[6] && !short[7] && short[4]);
    }

    /// The widths come from the rows drawn, but never shrink while the same list
    /// scrolls: a long value scrolled away keeps its room; another list (here, the
    /// table narrower: the drawer opened) starts again from what it draws.
    #[test]
    fn widths_do_not_shrink_while_the_same_list_scrolls() {
        let mut memory = ColumnMemory::default();
        let list = list_key((TableId::Pods, 1_u64, WIDE.to_bits()));
        let top = pod_wants("Restarts", 30, "CreateContainerConfigError");
        let below = pod_wants("Restarts", 18, "Running");
        let first = memory.remember(TableId::Pods, list, top.clone());
        assert_eq!(first, top);
        let scrolled = memory.remember(TableId::Pods, list, below.clone());
        assert_eq!(scrolled, top, "nothing shrinks");
        let fit = |wants: &[Want]| pods_fit(wants, WIDE);
        assert_eq!(fit(&scrolled), fit(&top));
        // A longer value further down widens its column.
        let mut longer = below.clone();
        longer[7].grow(cell_width("kwok-node-worker-pool-b-12345"));
        let grown = memory.remember(TableId::Pods, list, longer);
        assert!(grown[7].value > top[7].value);
        assert_eq!(grown[0], top[0]);
        // Another table keeps its own; the same table on another list starts again.
        let eso = memory.remember(TableId::ExternalSecrets, 7, eso_wants(12));
        assert_eq!(eso, eso_wants(12));
        let narrower = list_key((TableId::Pods, 1_u64, SHORT.to_bits()));
        assert_ne!(narrower, list);
        assert_eq!(
            memory.remember(TableId::Pods, narrower, below.clone()),
            below
        );
    }

    #[test]
    fn clicking_a_header_sorts_then_flips() {
        let default = SortSpec::default();
        let by_name = next_sort(default, SortColumn::Name);
        assert_eq!(by_name.direction, SortDirection::Ascending);
        let flipped = next_sort(by_name, SortColumn::Name);
        assert_eq!(flipped.direction, SortDirection::Descending);
        assert_eq!(
            next_sort(default, SortColumn::Restarts).direction,
            SortDirection::Descending
        );
    }

    #[test]
    fn the_severity_sort_shows_on_the_status_column() {
        let default = SortSpec::default();
        assert_eq!(sort_arrow(default, SortColumn::Status), Some("↓"));
        assert_eq!(sort_arrow(default, SortColumn::Name), None);
    }

    #[test]
    fn statuses_get_the_colors_of_the_reference() {
        assert_eq!(
            pod_status_tone("CrashLoopBackOff", Severity::Failing),
            StatusTone::Critical
        );
        assert_eq!(
            pod_status_tone("Pending", Severity::Progressing),
            StatusTone::Warning
        );
        assert_eq!(
            pod_status_tone("Init:1/3", Severity::Progressing),
            StatusTone::Progress
        );
        assert_eq!(
            pod_status_tone("Terminating", Severity::Progressing),
            StatusTone::Progress
        );
        assert_eq!(
            pod_status_tone("Completed", Severity::Healthy),
            StatusTone::Done
        );
        assert_eq!(
            pod_status_tone("Running", Severity::Healthy),
            StatusTone::Good
        );
    }

    #[test]
    fn only_possibly_stale_scopes_are_desaturated() {
        let sections = vec![
            SectionFreshness {
                kind: Kind::Pod,
                namespace: Some("batch".to_string()),
                freshness: Freshness::PossiblyStale { last_proof: 1 },
                undecoded: 0,
            },
            SectionFreshness {
                kind: Kind::Pod,
                namespace: Some("web".to_string()),
                freshness: Freshness::Cache { at: 1 },
                undecoded: 0,
            },
        ];
        let stale = StaleScopes::from_sections(&sections);
        assert!(stale.contains(Some("batch")));
        assert!(!stale.contains(Some("web")));
        assert!(!stale.contains(None));
    }

    #[test]
    fn list_progress_is_summed_per_kind() {
        use kd_shell::ListProgress;
        let list = |namespace: &str, received, done| ListProgress {
            kind: Kind::Pod,
            namespace: Some(namespace.to_string()),
            received,
            expected: 100,
            done,
        };
        let status = HostStatus {
            lists: vec![list("a", 100, true), list("b", 20, false)],
            ..HostStatus::default()
        };
        let totals = list_totals(&status, Kind::Pod).unwrap();
        assert_eq!(
            (totals.received, totals.expected, totals.done),
            (120, 200, false)
        );
        assert_eq!(totals.fraction(), 0.6);
        assert_eq!(list_totals(&status, Kind::Secret), None);
    }

    /// A column as wide as its name asks for shows it whole; one narrower cuts it once, in
    /// its middle, and what is left still fits.
    #[test]
    fn a_name_gets_the_room_its_column_asked_for() {
        use crate::text::middle_fit;
        let name = "checkout-api-7b9c5d6f4-x2k9p";
        let column = name_want([name].into_iter()) + padding(0);
        let shown = |width: f64| {
            middle_fit(name, name_room(width), CELL_FONT_SIZE, Face::Strong).into_owned()
        };
        assert_eq!(shown(column), name);
        let cut = shown(column - 40.0);
        assert_eq!(cut.matches('…').count(), 1, "{cut}");
        assert!(cut.starts_with("check") && cut.ends_with("-x2k9p"), "{cut}");
        assert!(name_width(&cut) <= name_room(column - 40.0));
    }
}
