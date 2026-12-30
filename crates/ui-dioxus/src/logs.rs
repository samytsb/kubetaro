//! The logs tab without a webview (Triage, frame A6): the buffer of the lines received
//! with the level of each line, the window of lines to render, the follow rule, the
//! level filter and the search, the `StartLogs` command of a pending session, and the
//! file a download writes.
//!
//! - **Buffer.** [`LogBuffer`] keeps the lines of the current session in a
//!   [`LogRing`] (10 000 lines, 16 MB), counts the lines dropped by the host and by the
//!   ring, and forgets everything when a new session starts.
//! - **Several Pods.** The session of a workload gives the lines of each Pod in its
//!   order, not in time order across Pods: the buffer places them by time
//!   ([`LogBuffer::apply_lines`]). Only the lines newer than the ones that come move,
//!   and the lines of one Pod never change their order. The level of a line follows the
//!   line before it of the same Pod. Each line names its Pod ([`pod_label`]).
//! - **Levels.** The level of a line is read once, when it arrives ([`line_level`]):
//!   a level word near the start (`ERROR`, `WARN`, `INFO`, `DEBUG`… and their
//!   spellings), logfmt `level=error`, JSON `"level":"error"` (or `"severity"`), a klog
//!   prefix (`E1118`), a bracketed `[error]`; a continuation line (a stack trace:
//!   leading white space, `at `, `Caused by:`, `...`) takes the level of the line
//!   before. The counts per level follow the buffer: a line in adds one, a line the
//!   ring drops takes one away ([`LevelCounts`]).
//! - **Shown lines.** The level filter ("All", "Error", "Warn", "Info") and the search
//!   are kept by the buffer as lists of line positions, appended to as lines arrive
//!   and trimmed as the ring drops the oldest: nothing walks the 10 000 lines but a
//!   change of the filter or of the search ([`LogBuffer::set_view`]). "3 / 9" counts
//!   the matches among the lines shown.
//! - **Window.** Only the lines on screen are rendered, plus [`OVERSCAN_LINES`] above
//!   and below ([`RowLayout::window`]), each [`LINE_HEIGHT`] pixels high, between two
//!   spacers: 10 000 lines scroll like 50. With "Wrap" on, a long line wraps like a
//!   terminal, at the last column that fits (any character, spaces included): each
//!   line takes a number of rows the app computes from its own width in columns, read
//!   once when it arrives ([`text_columns`]), and from the width of the text column
//!   and of a character, measured once by the webview ([`WrapGeometry`]). The top of
//!   every line is known ([`LogBuffer::row_layout`]), so that a search match, `⇧E` and
//!   the scroll bar land where the lines are, and scrolling never jumps.
//! - **Follow.** While the view follows the end, it is drawn at the bottom whatever its
//!   scroll offset ([`effective_scroll_top`]); scrolling up stops following and
//!   remembers the last line received, so that "N new lines · resume" counts the lines
//!   shown that arrived since ([`LogBuffer::shown_after`]). The line read stays where it
//!   is when a full ring drops its oldest lines, and when those of another Pod come above
//!   it ([`Reading`]).
//! - **Search.** Case-insensitive, on the text of each line ([`match_ranges`]); the
//!   matches of a line are cut into plain and highlighted parts ([`highlight`]), all
//!   rendered as text nodes.
//! - **Download.** [`download_text`] writes the lines held for the container and run of
//!   the session (unfiltered, each with its kubelet time when the stream has one), and
//!   [`save_log_file`] stores it in a folder given by the caller (the Downloads folder
//!   of the user; a temporary folder in the tests) under a name that never overwrites
//!   a file, readable by its owner only.

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use kd_api::detail::{
    DetailPresence, DetailSummary, DetailView, LogLine, LogPods, LogRing, LogState, LogTarget,
    WorkloadPods,
};
use kd_api::resources::ResourceId;
use kd_api::{Command, Kind, ObjectKey, UnixMillis};

use crate::state::{DetailUi, LogsUi, UiState};
use crate::text::display_safe;

/// Height of one log line, in pixels: the `--log-line-h` token (mono 12 px on a 22 px
/// line, as frame A6), the height of a `.ll` row of the stylesheet.
pub const LINE_HEIGHT: f64 = kd_tokens::layout::LOG_LINE_HEIGHT as f64;

/// Lines rendered above and below the visible ones.
pub const OVERSCAN_LINES: usize = 20;

/// How close to the end the view must be to follow it again, in pixels.
pub const BOTTOM_TOLERANCE: f64 = 4.0;

/// The scroll offset a wrapped view that follows the end is scrolled to: past any end,
/// the webview stops at the real one (wrapped rows are taller than the estimate of the
/// spacers).
pub const FOLLOW_END_SCROLL: f64 = 1.0e9;

/// The level of a log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    /// `ERROR`, `ERR`, `FATAL`, `PANIC`.
    Error,
    /// `WARN`, `WARNING`.
    Warn,
    /// `INFO`.
    Info,
    /// `DEBUG`, `TRACE`.
    Debug,
}

impl Level {
    /// The word of the level column for a line whose text does not start with its own
    /// level word (a continuation line, logfmt, JSON, klog): the log vocabulary, not a
    /// UI word, as the app wrote it.
    pub fn word(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
        }
    }

    /// The class of a line of this level (its colour).
    pub fn css_class(self) -> &'static str {
        match self {
            Level::Error => "err",
            Level::Warn => "wrn",
            Level::Info => "inf",
            Level::Debug => "dbg",
        }
    }
}

/// The lines the level control shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LevelFilter {
    /// Every line.
    #[default]
    All,
    /// The lines of level error only (`⇧E` toggles it).
    Error,
    /// The lines of level warning only.
    Warn,
    /// The lines of level info only.
    Info,
}

impl LevelFilter {
    /// Every filter, in the order of the control.
    pub const ALL: [LevelFilter; 4] = [
        LevelFilter::All,
        LevelFilter::Error,
        LevelFilter::Warn,
        LevelFilter::Info,
    ];

    /// Whether a line of `level` is shown.
    pub fn admits(self, level: Option<Level>) -> bool {
        match self {
            LevelFilter::All => true,
            LevelFilter::Error => level == Some(Level::Error),
            LevelFilter::Warn => level == Some(Level::Warn),
            LevelFilter::Info => level == Some(Level::Info),
        }
    }
}

/// How many lines of each level the buffer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LevelCounts {
    /// Lines of level error.
    pub error: u64,
    /// Lines of level warning.
    pub warn: u64,
    /// Lines of level info.
    pub info: u64,
    /// Lines of level debug or trace.
    pub debug: u64,
}

impl LevelCounts {
    fn slot(&mut self, level: Level) -> &mut u64 {
        match level {
            Level::Error => &mut self.error,
            Level::Warn => &mut self.warn,
            Level::Info => &mut self.info,
            Level::Debug => &mut self.debug,
        }
    }

    fn add(&mut self, level: Option<Level>) {
        if let Some(level) = level {
            *self.slot(level) += 1;
        }
    }

    fn remove(&mut self, level: Option<Level>) {
        if let Some(level) = level {
            let slot = self.slot(level);
            *slot = slot.saturating_sub(1);
        }
    }

    /// The count of the lines a filter shows (`None` for "All": the main count is the
    /// number of lines).
    pub fn of(&self, filter: LevelFilter) -> Option<u64> {
        match filter {
            LevelFilter::All => None,
            LevelFilter::Error => Some(self.error),
            LevelFilter::Warn => Some(self.warn),
            LevelFilter::Info => Some(self.info),
        }
    }
}

/// The level filter and the search the buffer keeps its lists for, and those lists:
/// positions of lines (see [`LogBuffer`]), oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct LogView {
    /// The level filter.
    level: LevelFilter,
    /// The search text.
    query: String,
    /// The search text prepared for the comparisons ([`Needle`]).
    needle: Needle,
    /// The positions of the lines the filter shows; empty and unused for "All" (every
    /// line is shown).
    shown: VecDeque<u64>,
    /// The positions of the shown lines that match the search.
    matches: VecDeque<u64>,
}

/// What the next line of a Pod needs of the one before, in a session on a workload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PodTail {
    /// Its level.
    level: Option<Level>,
    /// It is a panic header whose message comes on the next line
    /// ([`announces_message`]).
    announces: bool,
    /// Its place in time.
    time: UnixMillis,
}

/// A line with what was read of it when it arrived.
#[derive(Debug, Clone)]
struct Row {
    line: LogLine,
    level: Option<Level>,
    columns: LineColumns,
    time: UnixMillis,
}

/// The lines received for the log session shown, and its state.
///
/// Each line received gets a position (0, 1, 2… in the order shown); the line at
/// index `i` of the ring has the position `first_pos + i`. The lists of the level filter
/// and of the search hold positions, so that dropping the oldest lines only trims
/// their front.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogBuffer {
    /// The session these lines belong to.
    pub session: u64,
    /// Sessions below this number are dropped (the UI asked for a new one).
    pub min_session: u64,
    /// The container of the session, once an event named it.
    pub target: Option<LogTarget>,
    /// The last state received.
    pub state: Option<LogState>,
    /// The lines, oldest first.
    pub lines: LogRing,
    /// Lines dropped since the session started: by the host buffer, then by this one.
    pub dropped: u64,
    /// Number of the last line received (0 before the first).
    pub last_seq: u64,
    /// How the Pods of the workload are read, in a session on a workload.
    pub pods: Option<LogPods>,
    /// The level of each line held, in the order of `lines`.
    levels: VecDeque<Option<Level>>,
    /// The width of each line held, in columns, in the order of `lines`.
    columns: VecDeque<LineColumns>,
    /// Where each line held goes in time, in the order of `lines` (never decreasing); a
    /// session on one Pod keeps the order of arrival and leaves them at 0.
    times: VecDeque<UnixMillis>,
    /// The last line of each Pod, in a session on a workload.
    tails: BTreeMap<String, PodTail>,
    /// The position of the first line held.
    first_pos: u64,
    /// The lines of each level held.
    counts: LevelCounts,
    /// The level filter, the search, and their lists.
    view: LogView,
}

impl LogBuffer {
    /// An empty buffer with other caps for its ring (tests, timings).
    pub fn with_ring(lines: LogRing) -> LogBuffer {
        LogBuffer {
            lines,
            ..LogBuffer::default()
        }
    }

    /// An empty buffer for `session` that keeps the caps of the ring, the dropped
    /// sessions and the level filter and search of this one.
    fn emptied(&self, session: u64, min_session: u64, target: Option<LogTarget>) -> LogBuffer {
        let lines = self.lines.emptied();
        LogBuffer {
            session,
            min_session,
            target,
            lines,
            view: LogView {
                level: self.view.level,
                query: self.view.query.clone(),
                needle: self.view.needle.clone(),
                ..LogView::default()
            },
            ..LogBuffer::default()
        }
    }

    /// Whether an event of `session` belongs to the buffer; a newer session empties it
    /// first.
    fn accept(&mut self, session: u64, target: &LogTarget) -> bool {
        if session < self.min_session || (self.target.is_some() && session < self.session) {
            return false;
        }
        if self.target.is_none() || session != self.session {
            *self = self.emptied(session, self.min_session, Some(target.clone()));
        }
        true
    }

    /// Applies a state change of `session`.
    pub fn apply_state(&mut self, session: u64, target: &LogTarget, state: LogState) {
        if self.accept(session, target) {
            self.state = Some(state);
        }
    }

    /// Applies how the Pods of `session` are read.
    pub fn apply_pods(&mut self, session: u64, target: &LogTarget, pods: LogPods) {
        if self.accept(session, target) {
            self.pods = Some(pods);
        }
    }

    /// Adds lines of `session`: at the end, or in time order for those of a workload
    /// (they come Pod by Pod); `dropped` lines were lost by the host just before.
    /// Each line gets its level here, once ([`line_level`]); the counts and the lists
    /// of the filter and of the search follow, without a walk of the buffer.
    pub fn apply_lines(
        &mut self,
        session: u64,
        target: &LogTarget,
        lines: Vec<LogLine>,
        dropped: u64,
    ) {
        if !self.accept(session, target) {
            return;
        }
        self.dropped += dropped;
        if target.object.kind == Kind::Pod {
            for line in lines {
                self.push_line(line);
            }
        } else {
            self.merge_lines(lines);
        }
    }

    /// Adds lines of several Pods in time order: the lines held that are newer than the
    /// first of them are taken out and put back at their place. The lines of a Pod keep
    /// their order, even when its clock goes back.
    fn merge_lines(&mut self, lines: Vec<LogLine>) {
        let newest = self.times.back().copied().unwrap_or_default();
        let mut rows: Vec<Row> = lines
            .into_iter()
            .map(|line| {
                self.last_seq = self.last_seq.max(line.seq);
                let before = line.pod.as_deref().and_then(|pod| self.tails.get(pod));
                let level = level_after(
                    &line.text,
                    before.is_some_and(|before| before.announces),
                    before.and_then(|before| before.level),
                );
                let after = before.map_or(UnixMillis::MIN, |before| before.time);
                let time = line.at.unwrap_or(newest).max(after);
                let tail = PodTail {
                    level,
                    announces: announces_message(&line.text),
                    time,
                };
                match line.pod.as_deref().and_then(|pod| self.tails.get_mut(pod)) {
                    Some(held) => *held = tail,
                    None => {
                        let pod = line.pod.clone().unwrap_or_default();
                        self.tails.insert(pod, tail);
                    }
                }
                let columns = LineColumns::of(&display_safe(&line.text), level, line.truncated);
                Row {
                    line,
                    level,
                    columns,
                    time,
                }
            })
            .collect();
        // Stable: two lines of one Pod at the same time keep their order.
        rows.sort_by_key(|row| row.time);
        let Some(first) = rows.first().map(|row| row.time) else {
            return;
        };
        let from = self.times.partition_point(|time| *time <= first);
        let mut held = self.take_rows(from).into_iter().peekable();
        for row in rows {
            while let Some(earlier) = held.next_if(|held| held.time <= row.time) {
                self.push_row(earlier);
            }
            self.push_row(row);
        }
        for row in held {
            self.push_row(row);
        }
    }

    /// Takes the lines from `index` on out of the buffer, oldest first, with their
    /// counts and positions.
    fn take_rows(&mut self, index: usize) -> Vec<Row> {
        let lines = self.lines.take_back(index);
        let levels = self.levels.split_off(index);
        let columns = self.columns.split_off(index);
        let times = self.times.split_off(index);
        let first = self.first_pos + index as u64;
        for list in [&mut self.view.shown, &mut self.view.matches] {
            while list.back().is_some_and(|position| *position >= first) {
                list.pop_back();
            }
        }
        lines
            .into_iter()
            .zip(levels)
            .zip(columns.into_iter().zip(times))
            .map(|((line, level), (columns, time))| {
                self.counts.remove(level);
                Row {
                    line,
                    level,
                    columns,
                    time,
                }
            })
            .collect()
    }

    /// Appends one line.
    fn push_line(&mut self, line: LogLine) {
        self.last_seq = self.last_seq.max(line.seq);
        let previous = self.levels.back().copied().flatten();
        let previous_text = self
            .lines
            .len()
            .checked_sub(1)
            .and_then(|last| self.lines.get(last))
            .map(|before| before.text.as_str());
        let level = next_line_level(&line.text, previous_text, previous);
        let columns = LineColumns::of(&display_safe(&line.text), level, line.truncated);
        self.push_row(Row {
            line,
            level,
            columns,
            time: 0,
        });
    }

    /// Adds a line at the end of the buffer.
    fn push_row(&mut self, row: Row) {
        let Row {
            line,
            level,
            columns,
            time,
        } = row;
        let position = self.first_pos + self.lines.len() as u64;
        self.counts.add(level);
        if self.view.level.admits(level) {
            if self.view.level != LevelFilter::All {
                self.view.shown.push_back(position);
            }
            if self.view.needle.found_in(&display_safe(&line.text)) {
                self.view.matches.push_back(position);
            }
        }
        self.columns.push_back(columns);
        self.levels.push_back(level);
        self.times.push_back(time);
        let lost = self.lines.push(line);
        if lost > 0 {
            self.drop_front(lost);
        }
    }

    /// The ring dropped its `lost` oldest lines: their levels, counts and positions go.
    fn drop_front(&mut self, lost: usize) {
        for _ in 0..lost {
            let level = self.levels.pop_front().flatten();
            self.counts.remove(level);
            self.columns.pop_front();
            self.times.pop_front();
        }
        self.first_pos += lost as u64;
        self.dropped += u64::try_from(lost).unwrap_or(u64::MAX);
        let first = self.first_pos;
        while self
            .view
            .shown
            .front()
            .is_some_and(|position| *position < first)
        {
            self.view.shown.pop_front();
        }
        while self
            .view
            .matches
            .front()
            .is_some_and(|position| *position < first)
        {
            self.view.matches.pop_front();
        }
    }

    /// Forgets everything and drops the events of the sessions started before (the UI
    /// just asked for a new one). The level filter and the search stay.
    pub fn expect_new_session(&mut self) {
        let next = self.session.max(self.min_session) + 1;
        let min_session = if self.target.is_some() {
            next
        } else {
            self.min_session
        };
        *self = self.emptied(0, min_session, None);
    }

    /// Number of lines held.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whether no line is held.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The lines of each level held.
    pub fn counts(&self) -> LevelCounts {
        self.counts
    }

    /// The level filter the lists follow.
    pub fn level_filter(&self) -> LevelFilter {
        self.view.level
    }

    /// The search the lists follow.
    pub fn query(&self) -> &str {
        &self.view.query
    }

    /// Follows another level filter or search: the lists are built again from the
    /// lines held (the only walk of the buffer, on a change of the user). Nothing
    /// happens when both are the ones followed.
    pub fn set_view(&mut self, level: LevelFilter, query: &str) {
        if self.view.level == level && self.view.query == query {
            return;
        }
        let mut view = LogView {
            level,
            query: query.to_string(),
            needle: Needle::new(query),
            ..LogView::default()
        };
        for (index, (line, line_level)) in self.lines.iter().zip(&self.levels).enumerate() {
            if !level.admits(*line_level) {
                continue;
            }
            let position = self.first_pos + index as u64;
            if level != LevelFilter::All {
                view.shown.push_back(position);
            }
            if view.needle.found_in(&display_safe(&line.text)) {
                view.matches.push_back(position);
            }
        }
        self.view = view;
    }

    /// The number of lines the filter shows.
    pub fn shown_count(&self) -> usize {
        match self.view.level {
            LevelFilter::All => self.lines.len(),
            _ => self.view.shown.len(),
        }
    }

    /// The index in the ring of the shown line `index`.
    fn ring_index(&self, index: usize) -> Option<usize> {
        match self.view.level {
            LevelFilter::All => (index < self.lines.len()).then_some(index),
            _ => self
                .view
                .shown
                .get(index)
                .and_then(|position| usize::try_from(position - self.first_pos).ok()),
        }
    }

    /// The shown lines from `start`, at most `len` of them, with their index among the
    /// shown lines and their level.
    pub fn shown_lines(
        &self,
        start: usize,
        len: usize,
    ) -> impl Iterator<Item = (usize, &LogLine, Option<Level>)> {
        (start..start.saturating_add(len)).filter_map(move |index| {
            let ring = self.ring_index(index)?;
            let line = self.lines.get(ring)?;
            Some((index, line, self.levels.get(ring).copied().flatten()))
        })
    }

    /// The index among the shown lines of the line at `position`.
    fn shown_index_of(&self, position: u64) -> Option<usize> {
        match self.view.level {
            LevelFilter::All => usize::try_from(position.checked_sub(self.first_pos)?).ok(),
            _ => self.view.shown.binary_search(&position).ok(),
        }
    }

    /// The number of shown lines received after line `seq` (the lines the filter
    /// hides are not counted): what "N new lines · resume" promises. The lines of one Pod
    /// are in the order of their numbers, so this is one binary search; those of a
    /// workload are in time order: they are counted.
    pub fn shown_after(&self, seq: u64) -> u64 {
        let shown = self.shown_count();
        if !self.tails.is_empty() {
            let newer = self
                .shown_lines(0, shown)
                .filter(|(_, line, _)| line.seq > seq)
                .count();
            return u64::try_from(newer).unwrap_or(u64::MAX);
        }
        let (mut low, mut high) = (0, shown);
        while low < high {
            let middle = low + (high - low) / 2;
            let older = self
                .ring_index(middle)
                .and_then(|ring| self.lines.get(ring))
                .is_some_and(|line| line.seq <= seq);
            if older {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        u64::try_from(shown - low).unwrap_or(u64::MAX)
    }

    /// The Pods whose lines were received, in a session on a workload.
    pub fn pods_read(&self) -> impl Iterator<Item = &str> {
        self.tails.keys().map(String::as_str)
    }

    /// The number of matches of the search among the shown lines.
    pub fn match_count(&self) -> usize {
        self.view.matches.len()
    }

    /// The index among the shown lines of the match `number` (from 0, oldest first).
    pub fn match_line(&self, number: usize) -> Option<usize> {
        self.view
            .matches
            .get(number)
            .and_then(|position| self.shown_index_of(*position))
    }

    /// The indexes among the shown lines of every match, oldest first (what the keys
    /// and buttons of the search move through).
    pub fn match_lines(&self) -> Vec<usize> {
        self.view
            .matches
            .iter()
            .filter_map(|position| self.shown_index_of(*position))
            .collect()
    }

    /// What the keyboard and the buttons of the tab read from the lines shown, one
    /// row per line ("Wrap" off).
    pub fn nav_lines(&self) -> NavLines {
        self.nav_lines_in(None)
    }

    /// What the keyboard and the buttons of the tab read from the lines shown, laid
    /// out in `geometry` ("Wrap" on, the text measured) or one row per line.
    pub fn nav_lines_in(&self, geometry: Option<WrapGeometry>) -> NavLines {
        NavLines {
            line_count: self.shown_count(),
            last_seq: self.last_seq,
            matches: self.match_lines(),
            layout: self.row_layout(geometry),
        }
    }

    /// Where each shown line lies: one row per line without `geometry`; with it, the
    /// rows each line wraps on ([`WrapGeometry::rows`]), from the widths read when the
    /// lines arrived (one addition per line shown: no text is read again).
    pub fn row_layout(&self, geometry: Option<WrapGeometry>) -> RowLayout {
        let count = self.shown_count();
        let Some(geometry) = geometry else {
            return RowLayout::uniform(count, LINE_HEIGHT);
        };
        let mut tops = Vec::with_capacity(count + 1);
        let mut top = 0.0;
        tops.push(top);
        for index in 0..count {
            let rows = self
                .ring_index(index)
                .and_then(|ring| self.columns.get(ring))
                .map_or(1, |columns| geometry.rows(*columns));
            top += lines_height(rows, LINE_HEIGHT);
            tops.push(top);
        }
        RowLayout {
            count,
            row: LINE_HEIGHT,
            tops: Some(tops),
        }
    }
}

/// The lines shown, owned ([`LogBuffer::nav_lines`]): the [`LogsNav`] of a handler.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NavLines {
    /// Number of lines shown.
    pub line_count: usize,
    /// Number of the last line received.
    pub last_seq: u64,
    /// The shown lines that match the search, by index among the shown lines.
    pub matches: Vec<usize>,
    /// Where the shown lines lie.
    pub layout: RowLayout,
}

impl NavLines {
    /// The navigation view of these lines.
    pub fn nav(&self) -> LogsNav<'_> {
        LogsNav {
            line_count: self.line_count,
            last_seq: self.last_seq,
            matches: &self.matches,
            layout: Some(&self.layout),
        }
    }
}

// ------------------------------------------------------------------ wrap

/// The narrowest width of the level column of a line, in pixels: the
/// `minmax(54px, max-content)` column of `.ll` in the stylesheet (a longer level word,
/// `WARNING:`, widens it).
pub const LEVEL_COLUMN_MIN: f64 = 54.0;

/// The columns of a tab: the `tab-size` of `.log-scroll`.
pub const TAB_COLUMNS: usize = 2;

/// The columns the "line truncated" note after a cut line takes, at most (its words in
/// the UI font, after a margin).
pub const TRUNCATED_NOTE_COLUMNS: usize = 16;

/// How many columns of the mono font `text` takes ([`TextColumns::of`]): one per
/// character, none for a combining mark or a joiner, a tab up to the next tab stop, two
/// for a wide character (CJK, emoji).
pub fn text_columns(text: &str) -> usize {
    let columns = TextColumns::of(text);
    columns.narrow + 2 * (columns.wide + columns.emoji)
}

/// The characters of a text by the advance they are drawn with: the columns of the mono
/// font (a tab up to the next tab stop, a combining mark or a joiner none), and the
/// wide characters the webview draws in another font: CJK, Hangul and full-width forms
/// (about 1 em), emoji (wider). One pass over the text, done once per line when it
/// arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextColumns {
    /// Columns of the mono font.
    pub narrow: usize,
    /// CJK, Hangul and full-width characters.
    pub wide: usize,
    /// Emoji.
    pub emoji: usize,
}

impl TextColumns {
    /// The columns of `text`.
    pub fn of(text: &str) -> TextColumns {
        if text.is_ascii() && !text.contains('\t') {
            return TextColumns {
                narrow: text.len(),
                ..TextColumns::default()
            };
        }
        let mut columns = TextColumns::default();
        for character in text.chars() {
            if character == '\t' {
                // A wide character counts two columns for the tab stops.
                let at = columns.narrow + 2 * (columns.wide + columns.emoji);
                columns.narrow += TAB_COLUMNS - at % TAB_COLUMNS;
            } else if is_zero_width(character) {
            } else if is_emoji(character) {
                columns.emoji += 1;
            } else if is_wide(character) {
                columns.wide += 1;
            } else {
                columns.narrow += 1;
            }
        }
        columns
    }
}

/// A character drawn without an advance of its own: a combining mark, a joiner, a
/// variation selector.
fn is_zero_width(character: char) -> bool {
    matches!(
        u32::from(character),
        0x0300..=0x036F | 0x200B..=0x200D | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F
    )
}

/// A character drawn as an emoji by default (`Emoji_Presentation`): the pictographs of
/// the planes above U+1F000 and the symbols below them that are emoji by default
/// (`⌛`, `✅`, `❌`, `⭐`…).
fn is_emoji(character: char) -> bool {
    matches!(
        u32::from(character),
        0x231A..=0x231B
            | 0x23E9..=0x23EC
            | 0x23F0
            | 0x23F3
            | 0x25FD..=0x25FE
            | 0x2614..=0x2615
            | 0x2648..=0x2653
            | 0x267F
            | 0x2693
            | 0x26A1
            | 0x26AA..=0x26AB
            | 0x26BD..=0x26BE
            | 0x26C4..=0x26C5
            | 0x26CE
            | 0x26D4
            | 0x26EA
            | 0x26F2..=0x26F3
            | 0x26F5
            | 0x26FA
            | 0x26FD
            | 0x2705
            | 0x270A..=0x270B
            | 0x2728
            | 0x274C
            | 0x274E
            | 0x2753..=0x2755
            | 0x2757
            | 0x2795..=0x2797
            | 0x27B0
            | 0x27BF
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x1F000..=0x1FAFF
    )
}

/// A character drawn about 1 em wide in a CJK font: CJK, Hangul, full-width forms.
fn is_wide(character: char) -> bool {
    matches!(
        u32::from(character),
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x3FFFD
    )
}

/// The width of a line, read once when it arrives: the columns of its level column
/// (the level word it starts with, or the word of its level), its text (the rest), and
/// whether the "line truncated" note follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineColumns {
    /// Columns of the level column.
    pub level: u16,
    /// Columns of the text in the mono font.
    pub text: u32,
    /// Wide characters of the text (CJK, Hangul, full-width).
    pub wide: u32,
    /// Emoji of the text.
    pub emoji: u32,
    /// The line was cut: the note follows the text.
    pub truncated: bool,
}

impl LineColumns {
    /// The columns of the line `text` (cleaned for display) of `level`, cut by the
    /// host or not, as the row of the line draws them.
    pub fn of(text: &str, level: Option<Level>, truncated: bool) -> LineColumns {
        let (level_columns, text_from) = match leading_level_word(text) {
            Some((word, rest)) if level.is_some() => (text_columns(word), rest),
            _ => (level.map_or(0, |level| level.word().len()), 0),
        };
        let columns = TextColumns::of(&text[text_from..]);
        let count = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        LineColumns {
            level: u16::try_from(level_columns).unwrap_or(u16::MAX),
            text: count(columns.narrow),
            wide: count(columns.wide),
            emoji: count(columns.emoji),
            truncated,
        }
    }
}

/// One measure of a wrapped row by the webview ([`WrapGeometry`]), in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WrapMeasure {
    /// The width of the text column when the level column is at its narrowest.
    TextWidth(f64),
    /// The advance of one character of the mono font.
    Advance(f64),
    /// The advance of a CJK character (`日`).
    WideAdvance(f64),
    /// The advance of an emoji (`🚀`).
    EmojiAdvance(f64),
}

/// What the webview measured of a row with "Wrap" on: the width of its text column
/// when the level column is at its narrowest ([`LEVEL_COLUMN_MIN`]), and the advances
/// of a character of the mono font, of a CJK character and of an emoji. With the
/// lines wrapped like a terminal (at the last character that fits, `word-break:
/// break-all` and `white-space: break-spaces`), the number of rows of a line in the
/// mono font follows from its columns exactly; a line with wide characters is
/// estimated from its width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WrapGeometry {
    /// Width of the text column, in pixels.
    pub text_width: f64,
    /// Advance of one mono character, in pixels.
    pub advance: f64,
    /// Advance of a CJK character, in pixels.
    pub wide_advance: f64,
    /// Advance of an emoji, in pixels.
    pub emoji_advance: f64,
}

impl WrapGeometry {
    /// The geometry measured, if the text width and the mono advance are sizes; the
    /// advances of the wide characters not measured yet count two columns.
    pub fn new(text_width: f64, advance: f64) -> Option<WrapGeometry> {
        (text_width.is_finite() && advance.is_finite() && text_width > 0.0 && advance > 0.0)
            .then_some(WrapGeometry {
                text_width,
                advance,
                wide_advance: 2.0 * advance,
                emoji_advance: 2.0 * advance,
            })
    }

    /// With the advances of a CJK character and of an emoji, when they are sizes.
    pub fn with_wide(self, wide_advance: f64, emoji_advance: f64) -> WrapGeometry {
        let size = |value: f64, default: f64| {
            if value.is_finite() && value > 0.0 {
                value
            } else {
                default
            }
        };
        WrapGeometry {
            wide_advance: size(wide_advance, self.wide_advance),
            emoji_advance: size(emoji_advance, self.emoji_advance),
            ..self
        }
    }

    /// The width of the text column of a line whose level column takes
    /// `level_columns` (a level word wider than the narrowest column takes its width
    /// from the text).
    fn row_width(&self, level_columns: usize) -> f64 {
        let level = f64::from(u32::try_from(level_columns).unwrap_or(u32::MAX)) * self.advance;
        self.text_width - (level - LEVEL_COLUMN_MIN).max(0.0)
    }

    /// How many characters of the mono font a row of the text column of a line holds,
    /// when its level column takes `level_columns`.
    pub fn row_columns(&self, level_columns: usize) -> usize {
        let columns = (self.row_width(level_columns) / self.advance).floor();
        if columns.is_finite() && columns >= 1.0 {
            // Finite, at least 1 and floored: the cast keeps the value.
            columns as usize
        } else {
            1
        }
    }

    /// How many rows of text a line takes, at least one: its columns over the columns
    /// of a row; with wide characters, its width over the width of a row less half the
    /// widest character (the room a row leaves at its end, on average).
    pub fn rows(&self, columns: LineColumns) -> usize {
        let note = if columns.truncated {
            TRUNCATED_NOTE_COLUMNS
        } else {
            0
        };
        let text = usize::try_from(columns.text)
            .unwrap_or(usize::MAX)
            .saturating_add(note);
        if columns.wide == 0 && columns.emoji == 0 {
            let per_row = self.row_columns(usize::from(columns.level));
            return text.div_ceil(per_row).max(1);
        }
        let px = |count: usize, advance: f64| {
            f64::from(u32::try_from(count).unwrap_or(u32::MAX)) * advance
        };
        let wide = usize::try_from(columns.wide).unwrap_or(usize::MAX);
        let emoji = usize::try_from(columns.emoji).unwrap_or(usize::MAX);
        let width =
            px(text, self.advance) + px(wide, self.wide_advance) + px(emoji, self.emoji_advance);
        let widest = if emoji > 0 {
            self.emoji_advance.max(self.wide_advance)
        } else {
            self.wide_advance
        };
        let room = (self.row_width(usize::from(columns.level)) - widest / 2.0).max(self.advance);
        let rows = (width / room).ceil();
        if rows.is_finite() && rows >= 1.0 {
            // Finite, at least 1 and rounded up: the cast keeps the value.
            rows as usize
        } else {
            1
        }
    }
}

/// Where the shown lines lie, from the top of the first, in pixels: one row of `row`
/// pixels per line, or (with "Wrap" on) the top of each line computed from its rows
/// ([`LogBuffer::row_layout`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RowLayout {
    /// Number of lines.
    count: usize,
    /// The height of a line without `tops`.
    row: f64,
    /// The top of each line, then the end of the last (`count + 1` values).
    tops: Option<Vec<f64>>,
}

impl RowLayout {
    /// `count` lines of one row of `row` pixels (one log line below a line or for an
    /// invalid height).
    pub fn uniform(count: usize, row: f64) -> RowLayout {
        RowLayout {
            count,
            row: row_or_line(row),
            tops: None,
        }
    }

    /// The lines of the heights `heights`, in pixels (tests).
    pub fn of_heights(heights: &[f64]) -> RowLayout {
        let mut tops = Vec::with_capacity(heights.len() + 1);
        let mut top = 0.0;
        tops.push(top);
        for height in heights {
            top += height;
            tops.push(top);
        }
        RowLayout {
            count: heights.len(),
            row: LINE_HEIGHT,
            tops: Some(tops),
        }
    }

    /// Number of lines.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The top of line `index` (the end of the lines past the last).
    pub fn top_of(&self, index: usize) -> f64 {
        let index = index.min(self.count);
        match &self.tops {
            Some(tops) => tops.get(index).copied().unwrap_or_default(),
            None => lines_height(index, self.row),
        }
    }

    /// The height of line `index`.
    pub fn height_of(&self, index: usize) -> f64 {
        self.top_of(index + 1) - self.top_of(index)
    }

    /// The height of every line.
    pub fn height(&self) -> f64 {
        self.top_of(self.count)
    }

    /// The line at `offset` pixels from the top (the last line past the end, 0 above
    /// the top; 0 without lines).
    pub fn index_at(&self, offset: f64) -> usize {
        if self.count == 0 || offset.is_nan() || offset <= 0.0 {
            return 0;
        }
        let index = match &self.tops {
            // The last top at or above the offset.
            Some(tops) => tops.partition_point(|top| *top <= offset).saturating_sub(1),
            None => whole_lines(offset, self.row),
        };
        index.min(self.count - 1)
    }

    /// The scroll offset of the end of the lines.
    pub fn bottom(&self, viewport_height: f64) -> f64 {
        (self.height() - viewport_height).max(0.0)
    }

    /// The scroll offset that shows line `index` a third of the way down the view (a
    /// search match), clamped to the lines.
    pub fn showing(&self, index: usize, viewport_height: f64) -> f64 {
        let top = self.top_of(index) - viewport_height / 3.0;
        top.clamp(0.0, self.bottom(viewport_height))
    }

    /// The scroll offset that keeps the line a third down a view scrolled to
    /// `scroll_top` in `before` at the same place in this layout (a change of the
    /// geometry or of "Wrap": the line read stays where it is).
    pub fn keeping(&self, before: &RowLayout, scroll_top: f64, viewport_height: f64) -> f64 {
        let third = viewport_height / 3.0;
        let line = before.index_at(scroll_top + third);
        let offset = before.top_of(line) - scroll_top;
        (self.top_of(line) - offset).clamp(0.0, self.bottom(viewport_height))
    }

    /// The lines to render when the view is scrolled to `scroll_top` and shows
    /// `viewport_height` pixels: the lines in view and [`OVERSCAN_LINES`] above and
    /// below.
    pub fn window(&self, scroll_top: f64, viewport_height: f64) -> LineWindow {
        let count = self.count;
        let (start, end) = if count == 0 {
            (0, 0)
        } else {
            let first = self.index_at(scroll_top);
            // The last line with a pixel in view.
            let last = self.index_at((scroll_top + viewport_height - 1.0).max(scroll_top));
            (
                first.saturating_sub(OVERSCAN_LINES),
                (last + 1 + OVERSCAN_LINES).min(count),
            )
        };
        LineWindow {
            start,
            len: end - start,
            line_count: count,
            top: self.top_of(start),
            bottom: self.height() - self.top_of(end),
        }
    }
}

/// What the user looks at in the lines, noted before new ones come: some leave a full
/// ring, and those of another Pod can come above it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    session: u64,
    /// The line a third down a view that does not follow the end, and its top.
    line: Option<(u64, f64)>,
    /// The line of the current match of the search.
    current: Option<u64>,
}

impl Reading {
    /// What `logs` shows of `buffer`.
    pub fn of(logs: &LogsUi, buffer: &LogBuffer) -> Reading {
        let number = |index| {
            let (_, line, _) = buffer.shown_lines(index, 1).next()?;
            Some(line.seq)
        };
        let line = if logs.following() {
            None
        } else {
            let layout = buffer.row_layout(logs.wrap_geometry());
            let index = layout.index_at(logs.scroll_top + logs.viewport_height / 3.0);
            number(index).map(|line| (line, layout.top_of(index)))
        };
        Reading {
            session: buffer.session,
            line,
            current: buffer.match_line(logs.search.current).and_then(number),
        }
    }

    /// Stays on the same line and on the same match in `buffer`, which took new lines; the
    /// offset the view goes to, when it moves. Of what is gone, the oldest one held takes
    /// the place.
    pub fn keep(&self, logs: &mut LogsUi, buffer: &LogBuffer) -> Option<f64> {
        if buffer.session != self.session {
            return None;
        }
        let index_of = |seq| {
            let mut shown = buffer.shown_lines(0, buffer.shown_count());
            shown.find(|(_, line, _)| line.seq == seq)
        };
        if let Some(current) = self.current {
            logs.search.current = index_of(current)
                .and_then(|(index, ..)| buffer.match_lines().binary_search(&index).ok())
                .unwrap_or_default();
        }
        let (line, before) = self.line?;
        let top = index_of(line).map_or(0.0, |(index, ..)| {
            let after = buffer.row_layout(logs.wrap_geometry()).top_of(index);
            (logs.scroll_top + after - before).max(0.0)
        });
        if top == logs.scroll_top {
            return None;
        }
        logs.scroll_top = top;
        Some(top)
    }
}

/// The log buffer, shared between the renders and the wake loop: a render reads it in
/// place instead of copying 10 000 lines.
#[derive(Debug, Clone, Default)]
pub struct SharedLogs(Arc<RwLock<LogBuffer>>);

impl PartialEq for SharedLogs {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl SharedLogs {
    /// A shared buffer holding `buffer` (tests and headless renders).
    pub fn new(buffer: LogBuffer) -> SharedLogs {
        SharedLogs(Arc::new(RwLock::new(buffer)))
    }

    /// The buffer, to read it (a poisoned lock still holds usable lines).
    pub fn read(&self) -> RwLockReadGuard<'_, LogBuffer> {
        self.0
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The buffer, to change it.
    pub fn write(&self) -> RwLockWriteGuard<'_, LogBuffer> {
        self.0
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The lines to render for one scroll position ([`RowLayout::window`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineWindow {
    /// First rendered line (an index into the buffer).
    pub start: usize,
    /// Number of rendered lines.
    pub len: usize,
    /// Number of lines of the buffer.
    pub line_count: usize,
    /// Height of the lines above the rendered ones, in pixels.
    top: f64,
    /// Height of the lines below the rendered ones, in pixels.
    bottom: f64,
}

impl LineWindow {
    /// Height of the spacer above the rendered lines, in pixels.
    pub fn top_spacer(&self) -> f64 {
        self.top
    }

    /// Height of the spacer below the rendered lines, in pixels.
    pub fn bottom_spacer(&self) -> f64 {
        self.bottom
    }
}

/// The height of `count` rows of `row` pixels.
pub fn lines_height(count: usize, row: f64) -> f64 {
    // At most 10 000 lines: the conversion is exact.
    count as f64 * row
}

/// The height of a row to count with: `row` when it is a height (at least one
/// [`LINE_HEIGHT`]), else [`LINE_HEIGHT`].
fn row_or_line(row: f64) -> f64 {
    if row.is_finite() && row >= LINE_HEIGHT {
        row
    } else {
        LINE_HEIGHT
    }
}

/// How many whole rows of `row` pixels fit in `pixels` (0 for a negative or invalid
/// value).
fn whole_lines(pixels: f64, row: f64) -> usize {
    let lines = (pixels / row_or_line(row)).floor();
    if lines.is_finite() && lines > 0.0 {
        // Finite, positive and floored: the cast keeps the value.
        lines as usize
    } else {
        0
    }
}

/// The lines to render when the view is scrolled to `scroll_top` and shows
/// `viewport_height` pixels, each line one row of `row` pixels.
pub fn line_window(
    line_count: usize,
    scroll_top: f64,
    viewport_height: f64,
    row: f64,
) -> LineWindow {
    RowLayout::uniform(line_count, row).window(scroll_top, viewport_height)
}

/// The scroll offset of the end of the lines.
pub fn bottom_scroll_top(line_count: usize, viewport_height: f64, row: f64) -> f64 {
    (lines_height(line_count, row_or_line(row)) - viewport_height).max(0.0)
}

/// The scroll offset the view is drawn at: the end while it follows, else its own.
pub fn effective_scroll_top(
    following: bool,
    scroll_top: f64,
    layout: &RowLayout,
    viewport_height: f64,
) -> f64 {
    let bottom = layout.bottom(viewport_height);
    if following {
        bottom
    } else {
        scroll_top.clamp(0.0, bottom)
    }
}

/// The byte ranges of `needle` in `haystack`, case-insensitive, without overlap. An
/// empty needle matches nothing. ASCII needles are compared without allocation; other
/// needles compare the lowercase forms character by character.
pub fn match_ranges(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    if needle.is_ascii() {
        let hay = haystack.as_bytes();
        let pattern = needle.as_bytes();
        let mut at = 0;
        while at + pattern.len() <= hay.len() {
            let candidate = &hay[at..at + pattern.len()];
            // A match on ASCII bytes always starts and ends on character boundaries.
            if candidate.eq_ignore_ascii_case(pattern) {
                ranges.push((at, at + pattern.len()));
                at += pattern.len();
            } else {
                at += 1;
            }
        }
        return ranges;
    }
    let pattern: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    let chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let mut index = 0;
    while index < chars.len() {
        if let Some(end) = lowercase_match_end(&chars, index, &pattern) {
            let start_byte = chars[index].0;
            let end_byte = chars.get(end).map_or(haystack.len(), |(byte, _)| *byte);
            ranges.push((start_byte, end_byte));
            index = end.max(index + 1);
        } else {
            index += 1;
        }
    }
    ranges
}

/// Where a match of `pattern` (lowercase characters) starting at character `start` of
/// `chars` ends (exclusive character index), if it matches.
fn lowercase_match_end(chars: &[(usize, char)], start: usize, pattern: &[char]) -> Option<usize> {
    let mut wanted = pattern.iter();
    let mut index = start;
    let mut pending: Vec<char> = Vec::new();
    loop {
        if pending.is_empty() {
            if wanted.len() == 0 {
                return Some(index);
            }
            let (_, character) = chars.get(index)?;
            pending = character.to_lowercase().collect();
            pending.reverse();
            index += 1;
        }
        let have = pending.pop()?;
        if wanted.next() != Some(&have) {
            return None;
        }
        if wanted.len() == 0 && pending.is_empty() {
            return Some(index);
        }
    }
}

/// A search text prepared once for the case-insensitive comparisons of every line
/// ([`Needle::found_in`]), as [`match_ranges`] finds its matches.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Needle {
    /// The text, empty for no search.
    text: String,
    /// Its lowercase form, character by character (a non-ASCII text only).
    lower: Vec<char>,
    /// Its lowercase form has a non-ASCII character: a line all in ASCII cannot hold it
    /// (the lowercase form of an ASCII character is ASCII).
    needs_non_ascii: bool,
}

impl Needle {
    /// The needle of `text`.
    pub fn new(text: &str) -> Needle {
        if text.is_ascii() {
            return Needle {
                text: text.to_string(),
                lower: Vec::new(),
                needs_non_ascii: false,
            };
        }
        let lower: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
        let needs_non_ascii = !lower.iter().all(char::is_ascii);
        Needle {
            text: text.to_string(),
            lower,
            needs_non_ascii,
        }
    }

    /// Whether `haystack` holds the needle, case-insensitive (an empty needle matches
    /// nothing), without collecting anything. An ASCII needle compares bytes; any other
    /// first rejects a line all in ASCII when its lowercase form needs a non-ASCII
    /// character, then compares the lowercase forms lazily from each character whose
    /// lowercase form starts the needle.
    pub fn found_in(&self, haystack: &str) -> bool {
        if self.text.is_empty() {
            return false;
        }
        if self.lower.is_empty() {
            let pattern = self.text.as_bytes();
            return haystack
                .as_bytes()
                .windows(pattern.len())
                .any(|candidate| candidate.eq_ignore_ascii_case(pattern));
        }
        if self.needs_non_ascii && haystack.is_ascii() {
            return false;
        }
        let first = self.lower[0];
        haystack.char_indices().any(|(start, character)| {
            character.to_lowercase().next() == Some(first) && {
                let mut lowered = haystack[start..].chars().flat_map(char::to_lowercase);
                self.lower
                    .iter()
                    .all(|wanted| lowered.next() == Some(*wanted))
            }
        })
    }
}

/// Whether `haystack` contains `needle`, case-insensitive, as [`match_ranges`] finds it
/// (an empty needle matches nothing), without collecting the ranges.
pub fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    Needle::new(needle).found_in(haystack)
}

// ------------------------------------------------------------------ levels

/// How far into a line its level word may be: the first bytes only (a word "near the
/// start").
const LEVEL_HEAD_BYTES: usize = 160;

/// How many words of the head of a line may hold its level word: the words before it
/// must all be prefix words ([`is_prefix_word`]).
const LEVEL_HEAD_WORDS: usize = 8;

/// The level a word spells (any case): `ERROR`, `ERR`, `EROR`, `FATAL`, `FTL`, `PANIC`,
/// `PNC`, `DPANIC`, `SEVERE`, `CRITICAL`, `CRIT`, `ALERT`, `EMERG`, `EMERGENCY` are
/// errors, `WARN`, `WARNING` and `WRN` warnings, `INFO` and `INF` info, `DEBUG`, `DBUG`,
/// `DBG`, `TRACE`, `TRCE`, `TRC`, `VRB` debug (`EROR`, `CRIT`, `DBUG` and `TRCE` are the
/// four-letter words of log15 and of Go's logfmt loggers; `ERR`, `WRN`, `INF`, `DBG`,
/// `FTL`, `PNC`, `TRC`, `VRB` the three-letter words of Serilog and zerolog; `DPANIC`
/// is zap's; `SEVERE` is java.util.logging's and Tomcat's).
fn word_level(word: &str) -> Option<Level> {
    let upper = |text: &str| word.eq_ignore_ascii_case(text);
    if [
        "ERROR",
        "ERR",
        "EROR",
        "FATAL",
        "FTL",
        "PANIC",
        "PNC",
        "DPANIC",
        "SEVERE",
        "CRITICAL",
        "CRIT",
        "ALERT",
        "EMERG",
        "EMERGENCY",
    ]
    .into_iter()
    .any(upper)
    {
        Some(Level::Error)
    } else if ["WARN", "WARNING", "WRN"].into_iter().any(upper) {
        Some(Level::Warn)
    } else if ["INFO", "INF"].into_iter().any(upper) {
        Some(Level::Info)
    } else if ["DEBUG", "DBUG", "DBG", "TRACE", "TRCE", "TRC", "VRB"]
        .into_iter()
        .any(upper)
    {
        Some(Level::Debug)
    } else {
        None
    }
}

/// The level of the first word of an ASP.NET Core console line (`fail: Microsoft…[13]`):
/// its six lower-case words before a colon, `fail` and `crit` errors, `warn` warnings,
/// `info` info, `dbug` and `trce` debug.
fn aspnet_level(word: &str) -> Option<Level> {
    match word {
        "fail:" | "crit:" => Some(Level::Error),
        "warn:" => Some(Level::Warn),
        "info:" => Some(Level::Info),
        "dbug:" | "trce:" => Some(Level::Debug),
        _ => None,
    }
}

/// The level of a numeric level (Pino, Bunyan): 50 and above an error, 40 a warning,
/// 30 info, 20 and below debug.
fn number_level(number: u64) -> Level {
    match number {
        50.. => Level::Error,
        40..=49 => Level::Warn,
        30..=39 => Level::Info,
        _ => Level::Debug,
    }
}

/// The first `max` bytes of `text`, cut on a character boundary.
fn head(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// A klog prefix: `I1118`, `W1118`, `E1118`, `F1118` then a space.
fn klog_level(text: &str) -> Option<Level> {
    let bytes = text.as_bytes();
    if bytes.len() < 6 || bytes[5] != b' ' || !bytes[1..5].iter().all(u8::is_ascii_digit) {
        return None;
    }
    match bytes[0] {
        b'E' | b'F' => Some(Level::Error),
        b'W' => Some(Level::Warn),
        b'I' => Some(Level::Info),
        _ => None,
    }
}

/// The value of `"level"`, `"severity"`, `"lvl"` or `"log.level"` (ECS) in a JSON
/// line: a word (`"error"`, `"CRITICAL"`) or a number (Pino and Bunyan: `50` error).
fn json_level(text: &str) -> Option<Level> {
    for key in ["\"level\"", "\"severity\"", "\"lvl\"", "\"log.level\""] {
        let mut rest = text;
        while let Some(at) = rest.find(key) {
            rest = &rest[at + key.len()..];
            let value = rest.trim_start();
            let Some(value) = value.strip_prefix(':') else {
                continue;
            };
            let value = value.trim_start();
            if let Some(value) = value.strip_prefix('"') {
                let word = value.split('"').next().unwrap_or_default();
                if let Some(level) = word_level(word) {
                    return Some(level);
                }
                continue;
            }
            let digits = value
                .find(|character: char| !character.is_ascii_digit())
                .unwrap_or(value.len());
            if let Ok(number) = value[..digits].parse::<u64>() {
                return Some(number_level(number));
            }
        }
    }
    None
}

/// The value of `level=`, `lvl=` or `severity=` in a logfmt line: a key at the start or
/// after a space, outside a quoted value (`msg="set level=debug" level=info` is info);
/// the value may be quoted.
fn logfmt_level(text: &str) -> Option<Level> {
    // The keys in their order of preference, and the level each first gave.
    const KEYS: [&str; 3] = ["level=", "lvl=", "severity="];
    let mut found: [Option<Level>; 3] = [None; 3];
    // A key starts at the start, or after a space or a tab, outside double quotes (a
    // `\"` inside quotes does not close them). One walk, nothing collected.
    let mut quoted = false;
    let mut escaped = false;
    let mut previous_space = true;
    for (at, character) in text.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                quoted = false;
            }
            previous_space = false;
            continue;
        }
        if previous_space && !character.is_whitespace() {
            for (slot, key) in found.iter_mut().zip(KEYS) {
                if slot.is_none()
                    && let Some(value) = text[at..].strip_prefix(key)
                {
                    let value = value.trim_start_matches('"');
                    let end = value
                        .find(|character: char| !character.is_ascii_alphabetic())
                        .unwrap_or(value.len());
                    *slot = word_level(&value[..end]);
                }
            }
            if found[0].is_some() {
                break;
            }
        }
        if character == '"' {
            quoted = true;
        }
        previous_space = character == ' ' || character == '\t';
    }
    found.into_iter().flatten().next()
}

/// A date, a time or a timestamp: digits with `-`, `/`, `:`, `.`, `,`, `T`, `Z`, `+`
/// (`2026-11-18`, `08:41:02.118`, `2026-11-18T08:41:02.118Z`, `2026/11/18`, `+0000`), or
/// a plain number (a pid).
fn is_time_word(word: &str) -> bool {
    word.bytes().any(|byte| byte.is_ascii_digit())
        && word
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"-/:.,TZ+".contains(&byte))
}

/// A word that may come before the level word of a line: a date or a time
/// ([`is_time_word`]), a time zone, a month, a separator (`-`, `|`, `:`, `--`, `---`),
/// a bracketed or parenthesised word (`[1]`, `[main]`, `(worker)`), or a program tag
/// (`app[123]:`).
fn is_prefix_word(word: &str) -> bool {
    const ZONES: [&str; 12] = [
        "UTC", "GMT", "Z", "CET", "CEST", "EST", "EDT", "PST", "PDT", "BST", "IST", "JST",
    ];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // A bracket may hold a timestamp with a space (`[2026-11-18 08:41:02 +0000]`): its
    // halves count as dates, times and zones.
    let unbracketed = word.trim_matches(['[', ']']);
    // A day, a month and a year (Tomcat: `18-Nov-2026`).
    let month_date = {
        let mut parts = unbracketed.split('-');
        let digits = |part: Option<&str>| {
            part.is_some_and(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        };
        digits(parts.next())
            && parts.next().is_some_and(|month| MONTHS.contains(&month))
            && digits(parts.next())
            && parts.next().is_none()
    };
    is_time_word(unbracketed)
        || month_date
        || ZONES.contains(&unbracketed)
        || MONTHS.contains(&unbracketed)
        || (!word.is_empty() && word.bytes().all(|byte| b"-|:".contains(&byte)))
        || (word.starts_with('[') && word.ends_with(']'))
        || (word.starts_with('(') && word.ends_with(')'))
        || word.ends_with("]:")
}

/// A separator word: `-`, `|`, `:`, `--`, `---`.
fn is_separator(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|byte| b"-|:".contains(&byte))
}

/// The level word among the first words of a line. The first word counts in capitals
/// (`ERROR`, `WARN`), followed by a colon in any case (`Error:`, `panic:`), or bracketed
/// in any case (`[error]`); a later word counts only when every word before it is a
/// prefix word ([`is_prefix_word`]: a date, a time, a zone, a pid, a bracketed word, a
/// separator, or a logger name between separators): in capitals, bracketed, or in any
/// case right after a date or a time (`<ts>\terror\t…`). A word is cut at its first `:`
/// or `/` (`ERROR:root:message`, Celery's `ERROR/MainProcess]`). The six lower-case
/// words of ASP.NET Core count first before their colon (`fail:`, `info:`). Prose before
/// a capital word stops the search ("Sending ERROR report").
fn word_level_near_start(text: &str) -> Option<Level> {
    // The first words, without an allocation (this runs for every line received).
    let mut head = [""; LEVEL_HEAD_WORDS];
    let mut count = 0;
    for word in text.split_whitespace().take(LEVEL_HEAD_WORDS) {
        head[count] = word;
        count += 1;
    }
    let words = &head[..count];
    if let Some(level) = words.first().and_then(|first| aspnet_level(first)) {
        return Some(level);
    }
    for (index, word) in words.iter().enumerate() {
        let bracketed = word.starts_with('[') && word.contains(']');
        let core = word
            .trim_matches(|character: char| "[]()<>|,;".contains(character))
            .split([':', '/'])
            .next()
            .unwrap_or_default();
        if !core.is_empty() && word_level(core).is_some() {
            let capitals = core.chars().all(|character| character.is_ascii_uppercase());
            let colon = word
                .trim_start_matches('[')
                .get(core.len()..)
                .is_some_and(|rest| rest.starts_with(':'));
            let after_time = index > 0 && is_time_word(words[index - 1].trim_matches(['[', ']']));
            let counts = if index == 0 {
                // In any case before a colon only for the words of trouble (`Error:`,
                // `panic:`, `Warning:`): `Trace: request id` and `Info: …` are prose.
                capitals
                    || bracketed
                    || (colon && matches!(word_level(core), Some(Level::Error | Level::Warn)))
            } else {
                capitals || bracketed || after_time
            };
            if counts {
                return word_level(core);
            }
        }
        // A channel and its level (Monolog: `production.ERROR:`), in capitals.
        if index > 0
            && let Some((_, last)) = core.rsplit_once('.')
            && !last.is_empty()
            && last.chars().all(|character| character.is_ascii_uppercase())
            && let Some(level) = word_level(last)
        {
            return Some(level);
        }
        // A handler panic net/http recovered, after its time: `http: panic serving`.
        if *word == "http:"
            && words.get(index + 1) == Some(&"panic")
            && words.get(index + 2) == Some(&"serving")
        {
            return Some(Level::Error);
        }
        // Only prefix words may come before the level word; a logger name counts as
        // one between separators (`- checkout.worker - ERROR -`). A bare number is a
        // pid after a time, not at the start of the line ("1 ERROR occurred" is prose).
        let logger = words.get(index + 1).is_some_and(|next| is_separator(next))
            && index > 0
            && is_separator(words[index - 1]);
        let bare_number = word.bytes().all(|byte| byte.is_ascii_digit());
        if !((is_prefix_word(word) && !(index == 0 && bare_number)) || logger) {
            return None;
        }
    }
    None
}

/// Whether a line is the header of an uncaught crash: a Python `Traceback (most recent
/// call last):`, the JVM's `Exception in thread "main" …`, the Go runtime's `fatal
/// error: …` (`concurrent map writes`, a deadlock, out of memory) or a Rust `thread
/// 'main' panicked at …`. (A handler panic net/http recovered, `<time> http: panic
/// serving …`, is read with the level words: [`word_level_near_start`].)
pub fn is_crash_header(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("Traceback (most recent call last)")
        || text.starts_with("Exception in thread ")
        || text.starts_with("fatal error: ")
        || is_rust_panic(text)
}

/// A Rust panic header: `thread 'main' panicked at src/main.rs:12:5:` (the message on
/// the next line, Rust 1.73 and later) or `thread 'main' panicked at 'boom', src/…`.
fn is_rust_panic(text: &str) -> bool {
    text.strip_prefix("thread '")
        .is_some_and(|rest| head(rest, LEVEL_HEAD_BYTES).contains("' panicked at "))
}

/// The level a line writes about itself, `None` when it writes none: a klog prefix, the
/// header of a crash ([`is_crash_header`]), a JSON field, a level word near the start
/// ([`word_level_near_start`]), a logfmt field.
pub fn detect_level(text: &str) -> Option<Level> {
    let text = text.trim_start();
    if let Some(level) = klog_level(text) {
        return Some(level);
    }
    // The header of an uncaught crash is an error whatever came before it (the usual
    // tail of the previous run of a CrashLoopBackOff container).
    if is_crash_header(text) {
        return Some(Level::Error);
    }
    if text.starts_with('{')
        && let Some(level) = json_level(text)
    {
        return Some(level);
    }
    let head = head(text, LEVEL_HEAD_BYTES);
    word_level_near_start(head).or_else(|| logfmt_level(head))
}

/// Whether a line continues the one before (a stack trace, a wrapped message): it
/// starts with white space, `at `, `Caused by:` or `...`.
pub fn is_continuation(text: &str) -> bool {
    text.starts_with([' ', '\t'])
        || text.starts_with("at ")
        || text.starts_with("Caused by:")
        || text.starts_with("...")
}

/// Whether a line is part of a stack trace that follows an error or a warning: a blank
/// line, an exception header (`java.lang.IllegalStateException: boom`, `ValueError:
/// boom`, `Exception in thread "main" …`), `Traceback (most recent call last):`, the
/// lines of a Go panic (`[signal SIGSEGV: …]`, `goroutine 1 [running]:`, a frame
/// `main.main()`, a zap frame without its arguments `main.main`, the `panic({…})` frame
/// of a re-raised panic, `created by …`, `exit status 2`), the lines Rust and Node.js
/// print after a crash (`note: run with \`RUST_BACKTRACE=1\``, `stack backtrace:`,
/// `Node.js v20.10.0`).
pub fn is_trace_line(text: &str) -> bool {
    let trimmed = text.trim_end();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with("Traceback (most recent call last)")
        || trimmed.starts_with("Exception in thread ")
        || trimmed.starts_with("During handling of the above exception")
        || trimmed.starts_with("The above exception was the direct cause")
        || trimmed.starts_with("[signal ")
        || trimmed.starts_with("created by ")
        || trimmed.starts_with("exit status ")
        || trimmed.starts_with("note: run with `RUST_BACKTRACE=")
        || trimmed == "stack backtrace:"
        || trimmed.starts_with("Node.js v")
        || (trimmed.starts_with("panic(") && trimmed.ends_with(')'))
    {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("goroutine ") {
        let number_end = rest
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(rest.len());
        return number_end > 0 && rest[number_end..].starts_with(" [");
    }
    let first = trimmed.split_whitespace().next().unwrap_or_default();
    // An exception class, qualified or not, alone or before its message.
    let class = first.strip_suffix(':').unwrap_or(first);
    let is_class = !class.is_empty()
        && class.starts_with(|character: char| character.is_ascii_alphabetic())
        && class
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._$".contains(character))
        && ["Exception", "Error", "Throwable"]
            .iter()
            .any(|end| class.ends_with(end))
        && (first.ends_with(':') || first.len() == trimmed.len());
    if is_class {
        return true;
    }
    // A Go frame: a qualified function and its arguments, no space before them; or the
    // function alone, one word (zap's console stack traces print no arguments:
    // `main.main`, `sigs.k8s.io/…/controller.(*Controller).reconcileHandler`).
    if is_go_function(trimmed) {
        return true;
    }
    if let Some(open) = trimmed.find('(') {
        let function = &trimmed[..open];
        return !function.is_empty()
            && function.contains('.')
            && !function.contains(char::is_whitespace)
            && trimmed.ends_with(')');
    }
    false
}

/// A qualified Go function as a stack trace names it, one word: it starts with a letter,
/// holds a `.`, no space and no `://` (a URL), and does not end with a `.` or a `:` (a
/// word of a sentence).
fn is_go_function(word: &str) -> bool {
    word.starts_with(|character: char| character.is_ascii_alphabetic())
        && word.contains('.')
        && !word.contains(char::is_whitespace)
        && !word.contains("://")
        && !word.ends_with(['.', ':'])
        && word
            .chars()
            .all(|character| character.is_alphanumeric() || "._/*()[]{}-~$@,".contains(character))
}

/// The level of a line that arrives after a line of level `previous`. A continuation
/// line keeps a level word it starts with (a padded level column: ` WARN` after an
/// `ERROR` keeps its own), else takes the level of the line before: a `level=DEBUG` or a
/// JSON field in an indented line is the source code a traceback quotes, not a level.
/// Any other line reads its own level ([`detect_level`]); without one, a line of a stack
/// trace ([`is_trace_line`]) after an error or a warning keeps their level. Read once
/// per line, when it arrives.
pub fn line_level(text: &str, previous: Option<Level>) -> Option<Level> {
    if is_continuation(text) {
        let own = word_level_near_start(head(text.trim_start(), LEVEL_HEAD_BYTES));
        return own.or(previous);
    }
    let own = detect_level(text);
    if own.is_some() {
        return own;
    }
    if matches!(previous, Some(Level::Error | Level::Warn)) && is_trace_line(text) {
        return previous;
    }
    None
}

/// The level of a line that arrives after the line `previous_text` of level
/// `previous`: [`line_level`], and the message line under a Rust panic header that ends
/// with its location (`thread 'main' panicked at src/main.rs:12:5:`, the message on the
/// next line) takes the level of the header.
pub fn next_line_level(
    text: &str,
    previous_text: Option<&str>,
    previous: Option<Level>,
) -> Option<Level> {
    level_after(text, previous_text.is_some_and(announces_message), previous)
}

/// Whether a line is a Rust panic header that ends with its location: its message is
/// the next line.
fn announces_message(text: &str) -> bool {
    let text = text.trim();
    is_rust_panic(text) && text.ends_with(':')
}

/// The level of a line after one of level `previous`, which `announced` its message or
/// not ([`next_line_level`]).
fn level_after(text: &str, announced: bool, previous: Option<Level>) -> Option<Level> {
    line_level(text, previous).or_else(|| previous.filter(|_| announced))
}

/// The level word a line starts with, as the app wrote it, and the byte where the rest
/// of the line starts (after the spaces that follow): the level column shows the word
/// and the text column the rest. Only a level word in capitals (`ERROR`, `WARNING:`) or
/// bracketed (`[error]`) at the very start counts; anything else stays in the text.
pub fn leading_level_word(text: &str) -> Option<(&str, usize)> {
    let word_end = text
        .find(|character: char| character.is_whitespace())
        .unwrap_or(text.len());
    let word = &text[..word_end];
    if word.is_empty() || word.len() > 12 {
        return None;
    }
    let bracketed = word.starts_with('[') && word.ends_with(']');
    let core = word.trim_start_matches('[').trim_end_matches([']', ':']);
    let capitals = core.chars().all(|character| character.is_ascii_uppercase());
    if !(bracketed || capitals) || word_level(core).is_none() {
        return None;
    }
    let rest = text[word_end..].len() - text[word_end..].trim_start().len();
    Some((word, word_end + rest))
}

/// One part of a line: plain text or a highlighted match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part<'a> {
    /// The text.
    pub text: &'a str,
    /// It is a match of the search.
    pub matched: bool,
}

/// Cuts `text` into plain and matched parts for `query` (one plain part without
/// query or match).
pub fn highlight<'a>(text: &'a str, query: &str) -> Vec<Part<'a>> {
    let mut parts = Vec::new();
    let mut at = 0;
    for (start, end) in match_ranges(text, query) {
        if start > at {
            parts.push(Part {
                text: &text[at..start],
                matched: false,
            });
        }
        parts.push(Part {
            text: &text[start..end],
            matched: true,
        });
        at = end;
    }
    if at < text.len() || parts.is_empty() {
        parts.push(Part {
            text: &text[at..],
            matched: false,
        });
    }
    parts
}

/// What the keyboard reads from the logs shown.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogsNav<'a> {
    /// Number of lines held.
    pub line_count: usize,
    /// Number of the last line received.
    pub last_seq: u64,
    /// The lines matching the search, by index.
    pub matches: &'a [usize],
    /// Where the lines lie; `None`: one row per line.
    pub layout: Option<&'a RowLayout>,
}

impl LogsNav<'_> {
    /// Where the lines lie: the layout given, or one row per line.
    pub fn layout(&self) -> std::borrow::Cow<'_, RowLayout> {
        match self.layout {
            Some(layout) => std::borrow::Cow::Borrowed(layout),
            None => std::borrow::Cow::Owned(RowLayout::uniform(self.line_count, LINE_HEIGHT)),
        }
    }
}

/// The `StartLogs` of a session the UI waits to open: at once in the container and with the
/// toggle it has, else once the detail of its object arrived, in the default container of the
/// Pod and with its "Précédent" rule; for a workload, every Pod or the one chosen
/// ([`log_object`]). Updates the UI state (the session is no longer pending, the view follows
/// the end, the search restarts). `None` while the detail has not arrived or does not find the
/// object, a workload does not say its containers yet, or the object has none.
pub fn start_pending_logs(ui: &mut UiState, detail: Option<&DetailView>) -> Option<Command> {
    let state = ui.detail.as_mut()?;
    if !state.logs.start_pending {
        return None;
    }
    let (container, previous) = match &state.logs.container {
        Some(chosen) => (chosen.clone(), state.logs.previous),
        None => {
            let view = detail.filter(|view| view.key == state.key)?;
            let default = match &view.summary {
                DetailSummary::Pod(pod) => pod.default_container.clone().or_else(|| {
                    pod.containers
                        .first()
                        .map(|container| container.name.clone())
                }),
                summary => match workload_pods(summary) {
                    Some(pods) => pods.default_container.clone(),
                    None => {
                        // Neither a Pod nor a workload: no session to open. An object that is
                        // not found may still be read.
                        state.logs.start_pending = view.presence == DetailPresence::NotFound;
                        return None;
                    }
                },
            };
            let Some(name) = default else {
                // A workload just opened: its Pod template comes with its object.
                state.logs.start_pending = workload_pods(&view.summary).is_some();
                return None;
            };
            let previous = previous_by_default(view, &name);
            (name, previous)
        }
    };
    state.logs.container = Some(container.clone());
    state.logs.previous = previous;
    state.logs.start_pending = false;
    state.logs.scrolled_up_at = None;
    state.logs.search.current = 0;
    Some(Command::StartLogs {
        object: log_object(state),
        container,
        previous,
        follow: true,
    })
}

/// The "Précédent" rule of a container: on when it restarted and waits.
pub fn previous_by_default(view: &DetailView, container: &str) -> bool {
    match &view.summary {
        DetailSummary::Pod(pod) => pod
            .containers
            .iter()
            .find(|candidate| candidate.name == container)
            .is_some_and(|candidate| candidate.previous_by_default),
        _ => false,
    }
}

/// The Pods of the workload of a detail, when its logs are those of its Pods.
pub fn workload_pods(summary: &DetailSummary) -> Option<&WorkloadPods> {
    match summary {
        DetailSummary::Resource(summary) => summary.pods.as_deref(),
        _ => None,
    }
}

/// The object whose logs a detail reads: the Pod chosen among those of a workload, else
/// the object itself.
pub fn log_object(detail: &DetailUi) -> ObjectKey {
    match &detail.logs.pod {
        Some(pod) => ObjectKey {
            kind: Kind::Pod,
            namespace: detail.key.namespace.clone(),
            name: pod.clone(),
        },
        None => detail.key.clone(),
    }
}

/// Whether the buffer belongs to the detail shown.
pub fn belongs_to(buffer: &LogBuffer, detail: &DetailUi) -> bool {
    buffer
        .target
        .as_ref()
        .is_none_or(|target| target.object == log_object(detail))
}

/// The longest label of a Pod on its lines, in characters ([`pod_label`]).
pub const POD_LABEL_MAX: usize = 14;

/// The short name of a Pod on its lines: what tells it from the other Pods of
/// `workload`, the end of its name always whole. The random end of the name for a
/// Deployment (`k2x9p` for `checkout-7d9f8b6c5-k2x9p`), what follows the name of the
/// workload for the others (`0-k2x9p` for an indexed Job), and the name itself for a
/// StatefulSet, whose Pods are known by their number (`db-0`). A label longer than
/// [`POD_LABEL_MAX`] loses its start.
pub fn pod_label(workload: &ObjectKey, pod: &str) -> String {
    let is = |plural: &str| workload.kind == Kind::Resource(ResourceId::of("apps", plural));
    let after = pod
        .strip_prefix(workload.name.as_str())
        .and_then(|rest| rest.strip_prefix('-'))
        .filter(|rest| !rest.is_empty());
    let label = if is("statefulsets") {
        pod
    } else if is("deployments") {
        pod.rsplit('-').next().unwrap_or(pod)
    } else {
        // A name too long was cut by the cluster: its random end is always there.
        after.unwrap_or_else(|| pod.rsplit('-').next().unwrap_or(pod))
    };
    let length = label.chars().count();
    if length <= POD_LABEL_MAX {
        return label.to_string();
    }
    let end: String = label.chars().skip(length + 1 - POD_LABEL_MAX).collect();
    format!("…{end}")
}

/// A log target (tests and fixtures).
pub fn target(object: &ObjectKey, container: &str, previous: bool) -> LogTarget {
    LogTarget {
        object: object.clone(),
        container: container.to_string(),
        previous,
    }
}

// ------------------------------------------------------------------ download

/// A name part of a file: the characters of a Kubernetes name (letters, digits, `.`,
/// `_`, `-`) stay, any other becomes `_`, so that a name never makes a path.
pub(crate) fn file_safe(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = safe.trim_start_matches('.');
    if trimmed.is_empty() {
        "_".to_string()
    } else {
        trimmed.to_string()
    }
}

/// The longest Pod part of a log file name, in bytes (a Pod name may have 253).
const FILE_POD_MAX: usize = 150;

/// The longest container part of a log file name, in bytes (a container name has 63 at
/// most).
const FILE_CONTAINER_MAX: usize = 63;

/// The name of a downloaded log file without its extension:
/// `<pod or workload>-<container>[-previous]-<yyyymmdd-hhmmss>`. Each name part is cut so that
/// `<base>-999.log` always fits the 255 bytes of a file name (the parts are ASCII).
pub fn log_file_base(target: &LogTarget, stamp: &str) -> String {
    let previous = if target.previous { "-previous" } else { "" };
    let mut pod = file_safe(&target.object.name);
    pod.truncate(FILE_POD_MAX);
    let mut container = file_safe(&target.container);
    container.truncate(FILE_CONTAINER_MAX);
    let mut stamp = file_safe(stamp);
    stamp.truncate(15);
    format!("{pod}-{container}{previous}-{stamp}")
}

/// The text of a download: every line the buffer holds for its container and run, in
/// order, whatever the level filter and the search, each with the time the kubelet
/// wrote (RFC 3339, UTC) when the stream has it, as `kubectl logs --timestamps`
/// writes them, then the full name of its Pod in a session on a workload; a cut line
/// keeps what was kept of it.
pub fn download_text(buffer: &LogBuffer) -> String {
    let mut text = String::with_capacity(buffer.lines.bytes() + buffer.len() * 26);
    for line in buffer.lines.iter() {
        if let Some(at) = line.at {
            text.push_str(&kd_catalog::format::rfc3339_utc(at));
            text.push(' ');
        }
        if let Some(pod) = &line.pod {
            text.push_str(pod);
            text.push(' ');
        }
        text.push_str(&line.text);
        text.push('\n');
    }
    text
}

/// How many names [`save_log_file`] tries before it gives up.
const MAX_FILE_SUFFIX: u32 = 999;

/// Writes `text` in `dir` as `<base>.log`, or `<base>-1.log`, `<base>-2.log`… when the
/// name is taken: an existing file is never overwritten (the file is created new, not
/// opened). The file is readable and writable by its owner only (0600). Returns its
/// path.
pub fn save_log_file(dir: &Path, base: &str, text: &str) -> std::io::Result<PathBuf> {
    save_new_file(dir, base, "log", text)
}

/// As [`save_log_file`], with another extension: an incident report is a `.md`.
pub fn save_new_file(
    dir: &Path,
    base: &str,
    extension: &str,
    text: &str,
) -> std::io::Result<PathBuf> {
    for suffix in 0..=MAX_FILE_SUFFIX {
        let name = if suffix == 0 {
            format!("{base}.{extension}")
        } else {
            format!("{base}-{suffix}.{extension}")
        };
        let path = dir.join(name);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                file.flush()?;
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("{base}.{extension} and {MAX_FILE_SUFFIX} other names are taken"),
    ))
}

/// Shows `path` in the Finder (`open -R <path>`, macOS): the path is one argument of
/// the program, never a shell string. Best effort: a failure is only logged.
pub fn reveal_in_finder(path: &Path) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let started = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = started {
        // Reaped on a thread of its own: the UI does not wait for the Finder.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Kind;

    fn line(seq: u64, text: &str) -> LogLine {
        LogLine {
            seq,
            at: None,
            text: text.to_string(),
            truncated: false,
            pod: None,
        }
    }

    fn pod() -> ObjectKey {
        ObjectKey::namespaced(Kind::Pod, "shop", "api-0")
    }

    /// The height of `count` rows of one log line.
    fn rows(count: usize) -> f64 {
        lines_height(count, LINE_HEIGHT)
    }

    #[test]
    fn ten_thousand_lines_render_only_the_visible_window() {
        let viewport = rows(30);
        let window = line_window(10_000, rows(5_000), viewport, LINE_HEIGHT);
        // 30 lines on screen, plus 20 above and 20 below.
        assert_eq!(window.len, 70);
        assert_eq!(window.start, 5_000 - OVERSCAN_LINES);
        let total = window.top_spacer() + rows(window.len) + window.bottom_spacer();
        assert_eq!(total, rows(10_000));
        let end = line_window(
            10_000,
            bottom_scroll_top(10_000, viewport, LINE_HEIGHT),
            viewport,
            LINE_HEIGHT,
        );
        assert_eq!(end.start + end.len, 10_000);
        assert_eq!(line_window(0, 0.0, viewport, LINE_HEIGHT).len, 0);
        // A row height below one line (not measured yet) counts as one line.
        assert_eq!(line_window(10_000, rows(5_000), viewport, 0.0), window);
    }

    #[test]
    fn wrapped_lines_take_the_rows_of_their_columns() {
        // A text column of 1 040 px and SF Mono at 12 px (7.42 px a character): a row
        // holds 140 characters, and 139 after a `WARNING:` level column (59 px).
        let geometry = WrapGeometry::new(1_040.0, 7.42).expect("a geometry");
        assert_eq!(geometry.row_columns(5), 140);
        assert_eq!(geometry.row_columns(8), 139);
        assert_eq!(geometry.row_columns(12), 135);
        let columns = |text: &str, level| LineColumns::of(text, level, false);
        let short = columns("ERROR boom", Some(Level::Error));
        assert_eq!((short.level, short.text), (5, 4));
        assert_eq!(geometry.rows(short), 1);
        // 500 characters after the level word: four rows; 140 exactly: one.
        let long = format!("ERROR {}", "x".repeat(500));
        assert_eq!(geometry.rows(columns(&long, Some(Level::Error))), 4);
        assert_eq!(
            geometry.rows(columns(&"y".repeat(140), None)),
            1,
            "a full row"
        );
        assert_eq!(geometry.rows(columns(&"y".repeat(141), None)), 2);
        // The "line truncated" note takes room after the text; an empty line one row.
        assert_eq!(
            geometry.rows(LineColumns::of(&"z".repeat(130), None, true)),
            2
        );
        assert_eq!(geometry.rows(columns("", None)), 1);
        // Columns: tabs to the next stop, wide characters two, combining marks none.
        assert_eq!(text_columns("a\tb"), 3);
        assert_eq!(text_columns("\t\tx"), 5);
        assert_eq!(text_columns("日本語 ok"), 9);
        assert_eq!(
            TextColumns::of("ok ✅ 🚀 日本"),
            TextColumns {
                narrow: 5,
                wide: 2,
                emoji: 2
            }
        );
        // Wide characters count in their measured advances: 120 CJK characters of
        // 11.92 px take two rows of 1 040 px, as 240 columns would take two.
        let measured = geometry.with_wide(11.92, 17.0);
        let cjk = LineColumns::of(&"日".repeat(120), None, false);
        assert_eq!((cjk.text, cjk.wide), (0, 120));
        assert_eq!(measured.rows(cjk), 2);
        let emoji = LineColumns::of(&"🚀".repeat(70), None, false);
        assert_eq!(measured.rows(emoji), 2);
        assert_eq!(measured.rows(LineColumns::of("ok ✅", None, false)), 1);
        assert_eq!(text_columns("e\u{301}t\u{e9}"), 3);
        assert_eq!(WrapGeometry::new(0.0, 7.0), None);
        assert_eq!(WrapGeometry::new(900.0, f64::NAN), None);
    }

    #[test]
    fn wrapped_lines_of_mixed_heights_land_where_they_are_drawn() {
        // 300 lines, "needle" on every tenth; lines 145 to 159 are about 500
        // characters long (four rows each), the others short: the case where an
        // average row height missed the match.
        let mut buffer = LogBuffer::default();
        let app = target(&pod(), "app", false);
        let lines: Vec<LogLine> = (0..300)
            .map(|index| {
                let text = if (145..160).contains(&index) {
                    format!("INFO burst {index} {}", "x".repeat(480))
                } else if index % 10 == 0 {
                    format!("INFO needle {index}")
                } else {
                    format!("INFO line {index}")
                };
                line(index as u64 + 1, &text)
            })
            .collect();
        buffer.apply_lines(1, &app, lines, 0);
        buffer.set_view(LevelFilter::All, "needle");
        let geometry = WrapGeometry::new(1_040.0, 7.42);
        let layout = buffer.row_layout(geometry);
        assert_eq!(layout.count(), 300);
        assert_eq!(layout.height_of(144), LINE_HEIGHT);
        assert_eq!(layout.height_of(150), 4.0 * LINE_HEIGHT);
        assert_eq!(layout.top_of(160), (145.0 + 15.0 * 4.0) * LINE_HEIGHT);
        assert_eq!(layout.height(), (285.0 + 60.0) * LINE_HEIGHT);
        // The match on line 160 is a third down the view, inside the window drawn.
        let viewport = 669.0;
        let top = layout.showing(160, viewport);
        assert_eq!(top, layout.top_of(160) - viewport / 3.0);
        let window = layout.window(top, viewport);
        assert!(window.start <= 160 && 160 < window.start + window.len);
        let drawn_top = window.top_spacer()
            + (window.start..160)
                .map(|index| layout.height_of(index))
                .sum::<f64>();
        assert_eq!(drawn_top, layout.top_of(160));
        assert!(top <= drawn_top && drawn_top + LINE_HEIGHT <= top + viewport);
        // Spacers and rows add up to the height of every line: the scroll bar moves
        // with the lines, and a step of the scroll moves every line by that step.
        let rows: f64 = (window.start..window.start + window.len)
            .map(|index| layout.height_of(index))
            .sum();
        assert_eq!(
            window.top_spacer() + rows + window.bottom_spacer(),
            layout.height()
        );
        for step in 0..40 {
            let at = 3_000.0 + f64::from(step) * LINE_HEIGHT;
            let window = layout.window(at, viewport);
            for index in window.start..window.start + window.len {
                let drawn = window.top_spacer()
                    + (window.start..index)
                        .map(|before| layout.height_of(before))
                        .sum::<f64>();
                assert_eq!(drawn, layout.top_of(index), "line {index} at {at}");
            }
        }
        // The line read stays where it is when the layout changes (Wrap off).
        let flat = buffer.row_layout(None);
        let kept = flat.keeping(&layout, top, viewport);
        assert_eq!(flat.top_of(160) - kept, layout.top_of(160) - top);
        // The level filter lays out the lines it shows only.
        buffer.set_view(LevelFilter::Error, "needle");
        assert_eq!(buffer.row_layout(geometry).count(), 0);
        assert_eq!(buffer.row_layout(geometry).window(0.0, viewport).len, 0);
    }

    #[test]
    fn a_layout_finds_the_line_at_an_offset() {
        let layout = RowLayout::of_heights(&[22.0, 88.0, 22.0]);
        assert_eq!(layout.index_at(-5.0), 0);
        assert_eq!(layout.index_at(21.9), 0);
        assert_eq!(layout.index_at(22.0), 1);
        assert_eq!(layout.index_at(109.0), 1);
        assert_eq!(layout.index_at(110.0), 2);
        assert_eq!(layout.index_at(10_000.0), 2);
        assert_eq!(layout.index_at(f64::NAN), 0);
        assert_eq!(layout.bottom(100.0), 32.0);
        assert_eq!(RowLayout::uniform(0, LINE_HEIGHT).index_at(50.0), 0);
        assert_eq!(
            RowLayout::uniform(10, LINE_HEIGHT).index_at(rows(3) + 1.0),
            3
        );
    }

    #[test]
    fn a_following_view_is_drawn_at_the_end() {
        let viewport = rows(10);
        let bottom = rows(90);
        assert_eq!(
            effective_scroll_top(true, 0.0, &RowLayout::uniform(100, LINE_HEIGHT), viewport),
            bottom
        );
        assert_eq!(
            effective_scroll_top(
                false,
                rows(2),
                &RowLayout::uniform(100, LINE_HEIGHT),
                viewport
            ),
            rows(2)
        );
        assert_eq!(
            effective_scroll_top(
                false,
                99_999.0,
                &RowLayout::uniform(100, LINE_HEIGHT),
                viewport
            ),
            bottom
        );
        assert_eq!(
            effective_scroll_top(true, 0.0, &RowLayout::uniform(3, LINE_HEIGHT), viewport),
            0.0
        );
    }

    #[test]
    fn the_new_lines_count_only_the_lines_shown() {
        let app = target(&pod(), "app", false);
        let mut buffer = LogBuffer::default();
        let mut lines: Vec<LogLine> = (1..=8).map(|seq| line(seq, "ERROR boom")).collect();
        lines.extend((9..=20).map(|seq| line(seq, "INFO ok")));
        buffer.apply_lines(1, &app, lines, 0);
        // Scrolled up after line 8: 12 lines came in since.
        assert_eq!(buffer.shown_after(8), 12);
        assert_eq!(buffer.shown_after(20), 0);
        assert_eq!(buffer.shown_after(0), 20);
        // Under "Error", none of them is shown: the pill promises none.
        buffer.set_view(LevelFilter::Error, "");
        assert_eq!(buffer.shown_after(8), 0);
        assert_eq!(buffer.shown_after(5), 3);
        // Under "Info", the twelve.
        buffer.set_view(LevelFilter::Info, "");
        assert_eq!(buffer.shown_after(8), 12);
        assert_eq!(buffer.shown_after(15), 5);
    }

    #[test]
    fn a_new_session_empties_the_buffer_and_old_ones_are_dropped() {
        let mut buffer = LogBuffer::default();
        let app = target(&pod(), "app", false);
        buffer.apply_lines(3, &app, vec![line(1, "a"), line(2, "b")], 0);
        assert_eq!(buffer.len(), 2);
        assert_eq!(buffer.last_seq, 2);
        buffer.apply_lines(2, &app, vec![line(9, "old")], 0);
        assert_eq!(buffer.len(), 2, "an older session is ignored");
        buffer.apply_state(4, &app, LogState::Connecting);
        assert!(buffer.is_empty());
        assert_eq!(buffer.session, 4);
        assert_eq!(buffer.state, Some(LogState::Connecting));

        buffer.expect_new_session();
        buffer.apply_lines(4, &app, vec![line(3, "late")], 0);
        assert!(buffer.is_empty(), "a late line of the stopped session");
        buffer.apply_lines(5, &app, vec![line(1, "new")], 2);
        assert_eq!(buffer.len(), 1);
        assert_eq!(buffer.dropped, 2);
    }

    fn deployment() -> ObjectKey {
        let kind = Kind::Resource(ResourceId::of("apps", "deployments"));
        ObjectKey::namespaced(kind, "shop", "api")
    }

    /// A line of `pod` at `at` (ms).
    fn pod_line(seq: u64, pod: &str, at: UnixMillis, text: &str) -> LogLine {
        LogLine {
            at: Some(at),
            pod: Some(pod.to_string()),
            ..line(seq, text)
        }
    }

    /// The texts shown, in order.
    fn texts(buffer: &LogBuffer) -> Vec<String> {
        buffer
            .shown_lines(0, buffer.shown_count())
            .map(|(_, line, _)| line.text.clone())
            .collect()
    }

    #[test]
    fn the_lines_of_several_pods_are_placed_by_time() {
        let app = target(&deployment(), "app", false);
        let mut buffer = LogBuffer::default();
        // The history of a Pod, then the one of another: they mix.
        let first = vec![
            pod_line(1, "api-a", 10, "a1"),
            pod_line(2, "api-a", 30, "ERROR a2"),
            pod_line(3, "api-a", 50, "    at a3 (x.js:1:1)"),
        ];
        buffer.apply_lines(1, &app, first, 0);
        let second = vec![
            pod_line(4, "api-b", 20, "INFO b1"),
            pod_line(5, "api-b", 40, "b2"),
            pod_line(6, "api-b", 60, "b3"),
        ];
        buffer.apply_lines(1, &app, second, 0);
        assert_eq!(
            texts(&buffer),
            [
                "a1",
                "INFO b1",
                "ERROR a2",
                "b2",
                "    at a3 (x.js:1:1)",
                "b3"
            ]
        );
        // The level goes on from the line before of the same Pod, not of the list.
        buffer.set_view(LevelFilter::Error, "");
        assert_eq!(texts(&buffer), ["ERROR a2", "    at a3 (x.js:1:1)"]);
        buffer.set_view(LevelFilter::All, "");
        // Since line 3, the three of the other Pod, wherever they went.
        assert_eq!(buffer.shown_after(3), 3);
        // A clock that goes back does not turn the lines of a Pod around, and a line
        // without a time stays at the end.
        buffer.apply_lines(1, &app, vec![pod_line(7, "api-a", 5, "a4")], 0);
        let mut untimed = pod_line(8, "api-b", 0, "b4");
        untimed.at = None;
        buffer.apply_lines(1, &app, vec![untimed], 0);
        assert_eq!(
            texts(&buffer),
            [
                "a1",
                "INFO b1",
                "ERROR a2",
                "b2",
                "    at a3 (x.js:1:1)",
                "a4",
                "b3",
                "b4"
            ]
        );
        assert_eq!(buffer.pods_read().collect::<Vec<_>>(), ["api-a", "api-b"]);
    }

    #[test]
    fn a_merge_keeps_the_counts_the_search_and_the_bound() {
        let app = target(&deployment(), "app", false);
        let mut buffer = LogBuffer::default();
        buffer.set_view(LevelFilter::Error, "boom");
        let of = |pod: &str, first: u64, offset: i64| -> Vec<LogLine> {
            (0..6_000)
                .map(|index| {
                    let at = 1_000 + index * 10 + offset;
                    let text = if index % 2 == 0 {
                        "ERROR boom"
                    } else {
                        "INFO ok"
                    };
                    pod_line(first + index as u64, pod, at, text)
                })
                .collect()
        };
        buffer.apply_lines(1, &app, of("api-a", 1, 0), 0);
        buffer.apply_lines(1, &app, of("api-b", 6_001, 5), 0);
        // The ring holds what it always holds: the oldest lines of both went.
        assert_eq!(buffer.len(), kd_api::detail::LOG_RING_MAX_LINES);
        assert_eq!(
            buffer.dropped,
            12_000 - kd_api::detail::LOG_RING_MAX_LINES as u64
        );
        let times: Vec<_> = buffer.lines.iter().filter_map(|line| line.at).collect();
        assert!(times.is_sorted());
        assert_eq!(buffer.times.len(), buffer.len());
        assert_eq!(buffer.shown_count(), buffer.len() / 2);
        let errors = buffer
            .levels
            .iter()
            .filter(|level| **level == Some(Level::Error))
            .count();
        assert_eq!(errors, buffer.shown_count());
    }

    #[test]
    fn a_pod_is_named_by_the_end_of_its_name() {
        let of = |group: &str, plural: &str, name: &str| {
            let kind = Kind::Resource(ResourceId::of(group, plural));
            ObjectKey::namespaced(kind, "shop", name)
        };
        let api = of("apps", "deployments", "api");
        assert_eq!(pod_label(&api, "api-7d9f8b6c5-k2x9p"), "k2x9p");
        let set = of("apps", "statefulsets", "db");
        assert_eq!(pod_label(&set, "db-0"), "db-0");
        let long = of("apps", "statefulsets", "postgres-primary-eu");
        assert_eq!(pod_label(&long, "postgres-primary-eu-12"), "…primary-eu-12");
        let agent = of("apps", "daemonsets", "agent");
        assert_eq!(pod_label(&agent, "agent-x7k2p"), "x7k2p");
        let job = of("batch", "jobs", "load");
        assert_eq!(pod_label(&job, "load-0-k2x9p"), "0-k2x9p");
        // A name cut by the cluster keeps its random end.
        assert_eq!(pod_label(&job, "loa-k2x9p"), "k2x9p");
    }

    #[test]
    fn a_download_of_several_pods_names_the_pod_of_each_line() {
        let app = target(&deployment(), "app", false);
        let mut buffer = LogBuffer::default();
        let lines = vec![pod_line(1, "api-a", 1_794_991_266_118, "ERROR boom")];
        buffer.apply_lines(1, &app, lines, 0);
        assert_eq!(
            download_text(&buffer),
            "2026-11-18T08:41:06.118Z api-a ERROR boom\n"
        );
        assert_eq!(log_file_base(&app, "s"), "api-app-s");
    }

    #[test]
    fn the_ring_drops_are_counted() {
        let mut buffer = LogBuffer::default();
        let app = target(&pod(), "app", false);
        let lines: Vec<LogLine> = (1..=10_005).map(|seq| line(seq, "x")).collect();
        buffer.apply_lines(1, &app, lines, 7);
        assert_eq!(buffer.len(), kd_api::detail::LOG_RING_MAX_LINES);
        assert_eq!(buffer.dropped, 12);
        assert_eq!(buffer.last_seq, 10_005);
    }

    /// New lines in one wake of the window, which then keeps the line read: the offset the
    /// view goes to, when it moves.
    fn wake(
        buffer: &mut LogBuffer,
        logs: &mut LogsUi,
        target: &LogTarget,
        lines: Vec<LogLine>,
    ) -> Option<f64> {
        let reading = Reading::of(logs, buffer);
        buffer.apply_lines(1, target, lines, 0);
        reading.keep(logs, buffer)
    }

    /// The line at the top of the view, what is hidden of it, and the current match.
    fn read(buffer: &LogBuffer, logs: &LogsUi) -> (String, f64, Option<String>) {
        let layout = buffer.row_layout(logs.wrap_geometry());
        let top = layout.index_at(logs.scroll_top);
        let text = |index: usize| texts(buffer).swap_remove(index);
        let current = buffer.match_line(logs.search.current);
        (
            text(top),
            logs.scroll_top - layout.top_of(top),
            current.map(text),
        )
    }

    /// A view of three rows that stopped following the end.
    fn scrolled_up() -> LogsUi {
        LogsUi {
            scrolled_up_at: Some(6),
            viewport_height: rows(3),
            ..LogsUi::default()
        }
    }

    /// Eight lines in a ring of six, the view scrolled up when the last two come: line 1 takes
    /// two rows with "Wrap" on, and matches the search as 3, 5 and 8 do.
    #[test]
    fn a_reader_keeps_the_line_read_when_the_full_ring_drops_the_oldest() {
        let app = target(&pod(), "app", false);
        let of = |seq: u64| match seq {
            1 => line(seq, "OOM 1 on two rows"),
            3 | 5 | 8 => line(seq, &format!("OOM {seq}")),
            _ => line(seq, &format!("line {seq}")),
        };
        // Ten characters a row.
        for (wrap, rows_dropped) in [(false, 2), (true, 3)] {
            let mut buffer = LogBuffer::with_ring(LogRing::with_caps(6, 10_000));
            buffer.set_view(LevelFilter::All, "oom");
            let mut logs = LogsUi {
                wrap,
                text_width: 100.0,
                advance: 10.0,
                ..scrolled_up()
            };
            // Nothing leaves while the ring fills.
            let first = (1..=6).map(of).collect();
            assert_eq!(wake(&mut buffer, &mut logs, &app, first), None);

            // 5 px into line 4, on the match of line 5.
            logs.scroll_top = buffer.row_layout(logs.wrap_geometry()).top_of(3) + 5.0;
            logs.search.current = 2;
            let reading = ("line 4".to_string(), 5.0, Some("OOM 5".to_string()));
            assert_eq!(read(&buffer, &logs), reading, "wrap {wrap}");
            // The same moment, for a view that follows the end.
            let (mut same, mut following) = (buffer.clone(), logs.clone());
            following.scrolled_up_at = None;

            let top = logs.scroll_top - rows(rows_dropped);
            let more = vec![of(7), of(8)];
            let moved = wake(&mut buffer, &mut logs, &app, more.clone());
            assert_eq!(moved, Some(top), "wrap {wrap}");
            assert_eq!(read(&buffer, &logs), reading, "wrap {wrap}");

            let end = following.scroll_top;
            assert_eq!(wake(&mut same, &mut following, &app, more), None);
            assert_eq!(following.scroll_top, end, "the end is where it is");
            let current = same.match_line(following.search.current);
            assert_eq!(current, Some(2), "still the match of line 5");

            // The line read goes with the others: the view stays on the oldest held.
            let moved = wake(&mut buffer, &mut logs, &app, (9..=14).map(of).collect());
            assert_eq!((moved, logs.search.current), (Some(0.0), 0));
        }
    }

    /// The lines of another session are not the ones that were read.
    #[test]
    fn a_new_session_does_not_look_for_the_line_read() {
        let app = target(&pod(), "app", false);
        let mut buffer = LogBuffer::default();
        let mut logs = scrolled_up();
        let lines = || (1..=6).map(|seq| line(seq, "x")).collect::<Vec<_>>();
        let _ = wake(&mut buffer, &mut logs, &app, lines());
        logs.scroll_top = rows(2);
        let reading = Reading::of(&logs, &buffer);
        buffer.apply_lines(2, &app, lines().split_off(4), 0);
        assert_eq!(reading.keep(&mut logs, &buffer), None);
        assert_eq!(logs.scroll_top, rows(2));
    }

    /// Only the lines the filter shows move the view.
    #[test]
    fn a_line_the_filter_hides_moves_nothing_when_it_leaves() {
        let app = target(&pod(), "app", false);
        let mut buffer = LogBuffer::with_ring(LogRing::with_caps(4, 10_000));
        buffer.set_view(LevelFilter::Error, "");
        let mut logs = scrolled_up();
        let first = vec![
            line(1, "INFO a"),
            line(2, "ERROR b"),
            line(3, "ERROR c"),
            line(4, "ERROR d"),
        ];
        let _ = wake(&mut buffer, &mut logs, &app, first);
        logs.scroll_top = rows(1);
        let more = |seq| vec![line(seq, "INFO more")];
        assert_eq!(wake(&mut buffer, &mut logs, &app, more(5)), None);
        assert_eq!(wake(&mut buffer, &mut logs, &app, more(6)), Some(0.0));
        assert_eq!(read(&buffer, &logs).0, "ERROR c");
    }

    /// The lines of another Pod take their place by time, above the line read: as many leave a
    /// full ring, and none leaves one that has room.
    #[test]
    fn a_reader_keeps_the_line_read_when_lines_come_before_it() {
        let app = target(&deployment(), "app", false);
        for (cap, others, moved) in [
            (6, [15, 25], None),
            // Older than all that is held: they leave as they come.
            (6, [1, 2], None),
            (9, [15, 25], Some(rows(5))),
        ] {
            let mut buffer = LogBuffer::with_ring(LogRing::with_caps(cap, 10_000));
            buffer.set_view(LevelFilter::All, "a");
            let mut logs = scrolled_up();
            let held = (1..=6).map(|seq| {
                let at = UnixMillis::try_from(seq * 10).expect("a time");
                pod_line(seq, "api-a", at, &format!("a{seq}"))
            });
            let _ = wake(&mut buffer, &mut logs, &app, held.collect());
            logs.scroll_top = rows(3);
            logs.search.current = 4;
            let reading = ("a4".to_string(), 0.0, Some("a5".to_string()));
            assert_eq!(read(&buffer, &logs), reading);
            let late = [(7, others[0]), (8, others[1])]
                .map(|(seq, at)| pod_line(seq, "api-b", at, "a late one"));
            let top = wake(&mut buffer, &mut logs, &app, late.to_vec());
            assert_eq!(read(&buffer, &logs), reading, "{cap} {others:?}");
            assert_eq!(top, moved, "{cap} {others:?}");
        }
    }

    #[test]
    fn search_is_case_insensitive_and_highlights_every_match() {
        assert_eq!(match_ranges("Error: error", "ERROR"), vec![(0, 5), (7, 12)]);
        assert_eq!(match_ranges("aaaa", "aa"), vec![(0, 2), (2, 4)]);
        assert!(match_ranges("abc", "").is_empty());
        assert_eq!(match_ranges("Échec ÉCHEC", "échec"), vec![(0, 6), (7, 13)]);
        let parts = highlight("GET /api 500", "api");
        assert_eq!(
            parts,
            vec![
                Part {
                    text: "GET /",
                    matched: false
                },
                Part {
                    text: "api",
                    matched: true
                },
                Part {
                    text: " 500",
                    matched: false
                },
            ]
        );
        assert_eq!(highlight("", "x").len(), 1);
        assert!(contains_ignore_case("WARN slow", "warn"));
        assert!(!contains_ignore_case("ok", "warn"));
        assert!(!contains_ignore_case("ok", ""));
        assert!(contains_ignore_case("Échec ici", "échec"));
        let mut buffer = LogBuffer::default();
        let app = target(&pod(), "app", false);
        buffer.apply_lines(
            1,
            &app,
            vec![line(1, "ok"), line(2, "WARN slow"), line(3, "warn again")],
            0,
        );
        buffer.set_view(LevelFilter::All, "warn");
        assert_eq!(buffer.match_lines(), vec![1, 2]);
    }

    // ---------------------------------------------------------------- levels

    #[test]
    fn a_level_word_near_the_start_gives_the_level() {
        let cases = [
            ("ERROR price-cache refresh failed", Some(Level::Error)),
            ("ERR connection reset", Some(Level::Error)),
            ("FATAL out of memory", Some(Level::Error)),
            ("PANIC: runtime error", Some(Level::Error)),
            (
                "panic: runtime error: index out of range",
                Some(Level::Error),
            ),
            ("Error: couldn't find key password", Some(Level::Error)),
            ("WARN heap usage 412Mi of 512Mi", Some(Level::Warn)),
            ("WARNING: deprecated flag", Some(Level::Warn)),
            ("INFO  GET /api/v1/orders/1 200 4ms", Some(Level::Info)),
            ("DEBUG cache hit", Some(Level::Debug)),
            ("TRACE enter handler", Some(Level::Debug)),
            // A timestamp, then the level in capitals.
            ("2026-11-18T08:41:02.118Z ERROR boom", Some(Level::Error)),
            ("2026-11-18 08:41:02,118 WARNING slow", Some(Level::Warn)),
            ("ERROR:root:message", Some(Level::Error)),
            // Lower case further in the line is a word of the message, not a level.
            ("GET /healthz info 200", None),
            ("user error count 3", None),
            ("listening on :8080", None),
            ("", None),
        ];
        for (text, level) in cases {
            assert_eq!(detect_level(text), level, "{text}");
        }
    }

    #[test]
    fn logfmt_json_klog_and_brackets_give_the_level() {
        let cases = [
            (
                r#"time=2026-11-18T08:41:02Z level=error msg="boom""#,
                Some(Level::Error),
            ),
            (r#"level="warn" msg=slow"#, Some(Level::Warn)),
            ("ts=1 lvl=info msg=ok", Some(Level::Info)),
            ("loglevel=error is not a key", None),
            (
                r#"{"ts":1,"level":"error","msg":"boom"}"#,
                Some(Level::Error),
            ),
            (
                r#"{"severity": "WARNING", "message": "slow"}"#,
                Some(Level::Warn),
            ),
            (r#"{"lvl":"debug"}"#, Some(Level::Debug)),
            (r#"{"msg":"no level here"}"#, None),
            // Google Cloud, Pino and Bunyan (numbers), Elastic Common Schema.
            (
                r#"{"severity":"CRITICAL","message":"boom"}"#,
                Some(Level::Error),
            ),
            (
                r#"{"level":50,"time":1700000000,"pid":1,"msg":"boom"}"#,
                Some(Level::Error),
            ),
            (
                r#"{"level":40,"time":1700000000,"msg":"slow"}"#,
                Some(Level::Warn),
            ),
            (r#"{"level":30,"msg":"ok"}"#, Some(Level::Info)),
            (r#"{"level":20,"msg":"cache hit"}"#, Some(Level::Debug)),
            (
                r#"{"@timestamp":"2026-11-18T08:41:02.118Z","log.level":"ERROR","message":"boom"}"#,
                Some(Level::Error),
            ),
            // log15 spells its levels in four letters; a key inside a quoted value is
            // a word of the message.
            (
                r#"t=2026-11-18T08:41:02+0000 lvl=eror msg="failed""#,
                Some(Level::Error),
            ),
            (
                r#"ts=1 msg="set level=debug for pkg" level=info"#,
                Some(Level::Info),
            ),
            (
                r#"ts=1 msg="quoted \" level=error" level=warn"#,
                Some(Level::Warn),
            ),
            (
                "E1118 08:41:06.402   1 controller.go:114] sync failed",
                Some(Level::Error),
            ),
            (
                "F1118 08:41:06.402   1 main.go:1] fatal",
                Some(Level::Error),
            ),
            (
                "W1118 08:41:06.402   1 reflector.go:5] slow",
                Some(Level::Warn),
            ),
            (
                "I1118 08:41:06.402   1 server.go:9] started",
                Some(Level::Info),
            ),
            ("[error] upstream timed out", Some(Level::Error)),
            (
                "2026/11/18 08:41:02 [warn] 7#7: client closed",
                Some(Level::Warn),
            ),
            ("[Info] ready", Some(Level::Info)),
        ];
        for (text, level) in cases {
            assert_eq!(detect_level(text), level, "{text}");
        }
    }

    #[test]
    fn continuation_lines_take_the_level_of_the_line_before() {
        let lines = [
            (
                "ERROR java.lang.OutOfMemoryError: Java heap space",
                Some(Level::Error),
            ),
            (
                "  at com.example.checkout.PriceCache.load(PriceCache.java:118)",
                Some(Level::Error),
            ),
            ("\tat com.example.Main.run(Main.java:7)", Some(Level::Error)),
            ("at com.example.Main.main(Main.java:3)", Some(Level::Error)),
            ("Caused by: java.io.IOException: closed", Some(Level::Error)),
            ("... 12 more", Some(Level::Error)),
            ("INFO shutting down: signal received", Some(Level::Info)),
            ("plain line without a level", None),
            // A continuation after a line without level reads its own level.
            ("  WARN indented warning", Some(Level::Warn)),
        ];
        let mut previous = None;
        for (text, level) in lines {
            let got = line_level(text, previous);
            assert_eq!(got, level, "{text}");
            previous = got;
        }
        // A padded level column (Rust tracing without its time, log4j `%5p`) starts
        // with a space: each line keeps the level it writes, after an error too.
        assert_eq!(
            levels_of(&[
                "ERROR checkout: payment failed",
                " INFO checkout: retrying",
                " WARN checkout: slow upstream",
                " INFO checkout: recovered",
            ]),
            vec![
                Some(Level::Error),
                Some(Level::Info),
                Some(Level::Warn),
                Some(Level::Info)
            ]
        );
        assert_eq!(
            levels_of(&[
                "ERROR [main] c.e.App - failed",
                " WARN [main] c.e.App - slow",
                " INFO [main] c.e.App - ok",
                "\tat com.example.App.main(App.java:12)",
            ]),
            vec![
                Some(Level::Error),
                Some(Level::Warn),
                Some(Level::Info),
                Some(Level::Info)
            ]
        );
        // A `level=DEBUG` or a JSON field in an indented line is source code that a
        // traceback quotes: the trace keeps its error to the exception line.
        assert_eq!(
            levels_of(&[
                "2026-11-18 08:41:02,118 - checkout - ERROR - payment failed",
                "Traceback (most recent call last):",
                "  File \"/app/worker.py\", line 31, in charge",
                "    logging.basicConfig(format=FMT, level=DEBUG)",
                "  File \"/app/gateway.py\", line 8, in charge",
                "    log.info('{\"level\": \"info\"}', level=\"info\")",
                "    raise ValueError(\"declined\")",
                "ValueError: declined",
            ]),
            vec![Some(Level::Error); 8]
        );
        // ASP.NET Core writes its message on indented lines under the level line.
        assert_eq!(
            levels_of(&[
                "info: Microsoft.Hosting.Lifetime[14]",
                "      Now listening on: http://[::]:8080",
                "fail: Microsoft.AspNetCore.Server.Kestrel[13]",
                "      Connection id \"0HN\": An unhandled exception was thrown.",
                "      System.InvalidOperationException: boom",
                "         at App.Program.Main()",
            ]),
            vec![
                Some(Level::Info),
                Some(Level::Info),
                Some(Level::Error),
                Some(Level::Error),
                Some(Level::Error),
                Some(Level::Error)
            ]
        );
    }

    #[test]
    fn an_uncaught_crash_is_an_error_without_a_logged_error_before_it() {
        // Python, after an info line: the traceback is an error to its last line.
        assert_eq!(
            levels_of(&[
                "INFO:root:starting worker",
                "Traceback (most recent call last):",
                "  File \"/app/worker.py\", line 31, in <module>",
                "    main()",
                "ValueError: invalid literal for int() with base 10: 'x'",
            ]),
            vec![
                Some(Level::Info),
                Some(Level::Error),
                Some(Level::Error),
                Some(Level::Error),
                Some(Level::Error)
            ]
        );
        // The JVM: "Exception in thread" and its frames.
        assert_eq!(
            levels_of(&[
                "2026-11-18 08:41:02.118  INFO 1 --- [main] c.e.App : starting",
                "Exception in thread \"main\" java.lang.IllegalStateException: no config",
                "\tat com.example.App.main(App.java:12)",
            ]),
            vec![Some(Level::Info), Some(Level::Error), Some(Level::Error)]
        );
        // A chained Python traceback keeps the level across "During handling…" and
        // "The above exception was the direct cause…".
        let chained = levels_of(&[
            "ERROR:root:payment failed",
            "Traceback (most recent call last):",
            "  File \"/app/gateway.py\", line 8, in charge",
            "    raise ConnectionError(\"reset\")",
            "ConnectionError: reset",
            "",
            "During handling of the above exception, another exception occurred:",
            "",
            "Traceback (most recent call last):",
            "  File \"/app/worker.py\", line 31, in charge",
            "    gateway.charge(order)",
            "RuntimeError: payment failed",
            "",
            "The above exception was the direct cause of the following exception:",
            "",
            "KeyError: 'order'",
        ]);
        assert_eq!(chained, vec![Some(Level::Error); 16]);
        // The Go runtime: `fatal error:` and its goroutine dump, after an info line.
        let go = levels_of(&[
            "2026/11/18 08:41:02 listening on :8080",
            "fatal error: concurrent map writes",
            "",
            "goroutine 41 [running]:",
            "main.(*Cache).Set(...)",
            "\t/app/cache.go:22",
            "main.handler(0xc0000a4000)",
            "\t/app/main.go:40 +0x85",
            "created by net/http.(*Server).Serve in goroutine 1",
            "\t/usr/local/go/src/net/http/server.go:3285 +0x4b4",
            "exit status 2",
        ]);
        assert_eq!(go[0], None);
        assert_eq!(go[1..], vec![Some(Level::Error); 10]);
        for header in [
            "fatal error: all goroutines are asleep - deadlock!",
            "fatal error: runtime: out of memory",
            "2026/11/18 08:41:02 http: panic serving 10.0.0.1:41234: runtime error: index out of range",
        ] {
            assert_eq!(detect_level(header), Some(Level::Error), "{header}");
        }
        // Rust: the panic header, its message on the next line, the note.
        assert_eq!(
            levels_of(&[
                "2026-11-18T08:41:02.118Z  INFO checkout: listening on 0.0.0.0:8080",
                "thread 'main' panicked at src/main.rs:12:5:",
                "called `Option::unwrap()` on a `None` value",
                "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
            ]),
            vec![
                Some(Level::Info),
                Some(Level::Error),
                Some(Level::Error),
                Some(Level::Error)
            ]
        );
        assert_eq!(
            levels_of(&[
                "thread '<unnamed>' panicked at 'boom', src/lib.rs:3:9",
                "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
                "listening again",
            ]),
            vec![Some(Level::Error), Some(Level::Error), None]
        );
        // Node.js: the exception and its frames, then the version line it prints.
        assert_eq!(
            levels_of(&[
                "Error: boom",
                "    at Object.<anonymous> (/app/server.js:12:11)",
                "",
                "Node.js v20.10.0",
            ]),
            vec![Some(Level::Error); 4]
        );
        // Prose that names a thread or a fatal error is not a crash header.
        assert_eq!(detect_level("thread pool size 8"), None);
        assert_eq!(detect_level("no fatal error: all good"), None);
    }

    #[test]
    fn a_level_word_counts_after_prefix_words_only() {
        let cases = [
            // Postgres, Python logging, zap console (a lower-case level after the time).
            (
                "2026-11-18 08:41:02.118 UTC [1] ERROR:  relation \"orders\" does not exist",
                Some(Level::Error),
            ),
            (
                "2026-11-18 08:41:02,118 - checkout.worker - ERROR - payment failed",
                Some(Level::Error),
            ),
            (
                "2026-11-18T08:41:02.118Z\terror\tcontroller/sync.go:114\tsync failed",
                Some(Level::Error),
            ),
            (
                "2026-11-18T08:41:02.118Z\twarn\tslow request",
                Some(Level::Warn),
            ),
            // Spring Boot: a pid and the thread after the level.
            (
                "2026-11-18 08:41:02.118 ERROR 1 --- [main] c.e.App : failed",
                Some(Level::Error),
            ),
            // Syslog-like: the month, the day, the time.
            ("Nov 18 08:41:02 WARN disk 91% full", Some(Level::Warn)),
            // A bracketed time with a space, or bracketed with the level: gunicorn,
            // Flask, env_logger, Monolog; MySQL (a pid after the time).
            (
                "[2026-11-18 08:41:02 +0000] [7] [ERROR] Exception in worker process",
                Some(Level::Error),
            ),
            (
                "[2026-11-18 08:41:02,118] ERROR in app: Exception on /pay [POST]",
                Some(Level::Error),
            ),
            (
                "[2026-11-18T08:41:02Z ERROR checkout] connection refused",
                Some(Level::Error),
            ),
            (
                "[2026-11-18 08:41:02] production.ERROR: SQLSTATE[HY000] boom",
                Some(Level::Error),
            ),
            (
                "2026-11-18T08:41:02.118Z 0 [ERROR] [MY-010119] [Server] Aborting",
                Some(Level::Error),
            ),
            // Python logging and syslog spell errors CRITICAL, CRIT, ALERT, EMERG.
            (
                "2026-11-18 08:41:02,118 - checkout - CRITICAL - database unreachable",
                Some(Level::Error),
            ),
            ("CRITICAL:root:database unreachable", Some(Level::Error)),
            ("Nov 18 08:41:02 EMERG kernel panic", Some(Level::Error)),
            // Prose before a capital word, or a title-case word of a sentence.
            ("Sending ERROR report to sentry", None),
            ("Retry policy: ERROR codes 502 503 retried", None),
            ("Error budget burn rate 2x for checkout-api", None),
            ("Trace id 5f2b started", None),
            ("Warning lights are a UI word here", None),
            // java.util.logging and Tomcat (SEVERE, a dd-Mon-yyyy date), zap's DPANIC.
            (
                "SEVERE: Servlet.service() for servlet [jsp] threw exception",
                Some(Level::Error),
            ),
            (
                "18-Nov-2026 08:41:02.118 SEVERE [main] org.apache.catalina.core.StandardContext.startInternal failed",
                Some(Level::Error),
            ),
            (
                "18-Nov-2026 08:41:02.118 WARNING [main] org.apache.catalina.Loader slow",
                Some(Level::Warn),
            ),
            ("2026-11-18T08:41:02.118Z\tDPANIC\tbad", Some(Level::Error)),
            // ASP.NET Core's console: lower-case words before a colon at the start.
            (
                "fail: Microsoft.AspNetCore.Server.Kestrel[13]",
                Some(Level::Error),
            ),
            (
                "crit: Microsoft.AspNetCore.Hosting.Diagnostics[6]",
                Some(Level::Error),
            ),
            (
                "warn: Microsoft.AspNetCore.DataProtection[60]",
                Some(Level::Warn),
            ),
            ("info: Microsoft.Hosting.Lifetime[14]", Some(Level::Info)),
            ("dbug: Microsoft.Extensions.Hosting[1]", Some(Level::Debug)),
            // Serilog and zerolog: three-letter levels.
            ("[08:41:02 ERR] Failed to connect", Some(Level::Error)),
            ("[08:41:02 WRN] Slow request", Some(Level::Warn)),
            (
                "[08:41:02 INF] Now listening on: http://[::]:8080",
                Some(Level::Info),
            ),
            ("[08:41:02 DBG] cache hit", Some(Level::Debug)),
            ("[08:41:02 FTL] Host terminated", Some(Level::Error)),
            ("2026-11-18T08:41:02Z WRN slow upstream", Some(Level::Warn)),
            // Celery: the level and the process name in one bracketed word.
            (
                "[2026-11-18 08:41:02,118: ERROR/MainProcess] Task app.tasks.charge raised unexpected",
                Some(Level::Error),
            ),
            (
                "[2026-11-18 08:41:02,118: WARNING/ForkPoolWorker-1] retrying",
                Some(Level::Warn),
            ),
            // A count is not a pid at the start of a line; a title-case word of
            // little trouble before a colon is prose.
            ("1 ERROR occurred while compiling", None),
            ("Trace: request id=5f2b", None),
            ("Info: the cache is warm", None),
            ("Fail: the word of a sentence", None),
            ("failed: 3 retries", None),
        ];
        for (text, level) in cases {
            assert_eq!(detect_level(text), level, "{text}");
        }
    }

    /// The levels of `lines` read one after the other, as the buffer reads them.
    fn levels_of(lines: &[&str]) -> Vec<Option<Level>> {
        let mut previous: Option<(&str, Option<Level>)> = None;
        lines
            .iter()
            .map(|text| {
                let level = next_line_level(
                    text,
                    previous.map(|(before, _)| before),
                    previous.and_then(|(_, level)| level),
                );
                previous = Some((text, level));
                level
            })
            .collect()
    }

    #[test]
    fn stack_traces_keep_the_level_of_their_error() {
        let java = [
            "2026-11-18 08:41:02.118 ERROR 1 --- [main] c.e.App : price refresh failed",
            "java.lang.IllegalStateException: cache closed",
            "\tat com.example.checkout.PriceCache.load(PriceCache.java:118)",
            "\tat com.example.checkout.PriceCache.refresh(PriceCache.java:74)",
            "Caused by: java.io.IOException: closed",
            "\t... 12 more",
        ];
        assert_eq!(levels_of(&java), vec![Some(Level::Error); 6]);
        let python = [
            "ERROR:root:payment failed",
            "Traceback (most recent call last):",
            "  File \"/app/worker.py\", line 31, in charge",
            "    gateway.charge(order)",
            "  File \"/app/gateway.py\", line 8, in charge",
            "    raise ValueError(\"declined\")",
            "ValueError: declined",
        ];
        assert_eq!(levels_of(&python), vec![Some(Level::Error); 7]);
        let go = [
            "panic: runtime error: invalid memory address or nil pointer dereference",
            "[signal SIGSEGV: segmentation violation code=0x1 addr=0x0 pc=0x4a2b3c]",
            "",
            "goroutine 1 [running]:",
            "main.(*Server).handle(0xc000012345, 0x1)",
            "\t/app/server.go:42 +0x1d",
            "main.main()",
            "\t/app/main.go:12 +0x65",
            "exit status 2",
        ];
        assert_eq!(levels_of(&go), vec![Some(Level::Error); 9]);
        // zap's console stack traces (controller-runtime's "Reconciler error", the
        // kubebuilder default): the functions without their arguments.
        let zap = [
            "2026-11-18T08:41:02Z\tERROR\tReconciler error\t{\"controller\": \"externalsecret\", \"error\": \"could not get secret data from provider\"}",
            "sigs.k8s.io/controller-runtime/pkg/internal/controller.(*Controller).reconcileHandler",
            "\t/go/pkg/mod/sigs.k8s.io/controller-runtime@v0.16.3/pkg/internal/controller/controller.go:329",
            "sigs.k8s.io/controller-runtime/pkg/internal/controller.(*Controller).processNextWorkItem",
            "\t/go/pkg/mod/sigs.k8s.io/controller-runtime@v0.16.3/pkg/internal/controller/controller.go:266",
            "main.main",
            "\t/app/main.go:12",
            "runtime.main",
            "\t/usr/local/go/src/runtime/proc.go:271",
        ];
        let mut zap_levels = vec![Some(Level::Error); 9];
        assert_eq!(levels_of(&zap), zap_levels);
        zap_levels.push(Some(Level::Info));
        assert_eq!(
            levels_of(&[zap.as_slice(), &["2026-11-18T08:41:03Z\tINFO\tsynced"]].concat()),
            zap_levels
        );
        // A panic recovered and raised again: the `panic({…})` frame.
        let recovered = [
            "panic: runtime error: invalid memory address or nil pointer dereference [recovered]",
            "\tpanic: runtime error: invalid memory address or nil pointer dereference",
            "[signal SIGSEGV: segmentation violation code=0x1 addr=0x18 pc=0x1a2b3c4]",
            "",
            "goroutine 412 [running]:",
            "sigs.k8s.io/controller-runtime/pkg/internal/controller.(*Controller).Reconcile.func1()",
            "\t/go/pkg/mod/sigs.k8s.io/controller-runtime@v0.16.3/pkg/internal/controller/controller.go:116 +0x1e5",
            "panic({0x1c3e1a0?, 0x2f0c8f0?})",
            "\t/usr/local/go/src/runtime/panic.go:914 +0x21f",
            "github.com/external-secrets/external-secrets/pkg/controllers/externalsecret.(*Reconciler).Reconcile(0xc000a1c000, {0x2234d48, 0xc001a2b3c0})",
            "\t/home/runner/work/externalsecret_controller.go:201 +0x8f",
        ];
        assert_eq!(levels_of(&recovered), vec![Some(Level::Error); 11]);
        // A one-word line that is a URL or ends a sentence is not a frame.
        assert_eq!(
            levels_of(&["ERROR boom", "https://example.com/docs"]),
            vec![Some(Level::Error), None]
        );
        assert_eq!(
            levels_of(&["ERROR boom", "done."]),
            vec![Some(Level::Error), None]
        );
        // A warning keeps its trace too; a line that writes its own level ends it, and
        // the lines after an info line keep their own (none).
        assert_eq!(
            levels_of(&[
                "WARN retrying",
                "java.net.SocketTimeoutException: Read timed out",
                "INFO recovered",
                "",
                "main.main()",
                "GET /healthz 200",
            ]),
            vec![
                Some(Level::Warn),
                Some(Level::Warn),
                Some(Level::Info),
                None,
                None,
                None
            ]
        );
        // After an error, a plain line that is not part of a trace reads its own level.
        assert_eq!(
            levels_of(&[
                "ERROR boom",
                "GET /api/v1/orders (cached) 200",
                "Error budget burn"
            ]),
            vec![Some(Level::Error), None, None]
        );
    }

    #[test]
    fn a_non_ascii_search_matches_as_the_highlight() {
        let needle = Needle::new("échec");
        assert!(needle.found_in("ÉCHEC du paiement"));
        assert!(needle.found_in("le paiement a échoué: Échec"));
        assert!(!needle.found_in("echec without the accent"));
        assert!(!needle.found_in("plain ascii line"));
        // Every line a match is found in has a range to highlight, and back.
        for line in ["Échec ÉCHEC", "x échec y", "ǅ échec", "İstanbul échec"] {
            assert_eq!(
                needle.found_in(line),
                !match_ranges(line, "échec").is_empty(),
                "{line}"
            );
        }
        // A needle whose lowercase form is ASCII still finds it in a non-ASCII line.
        let kelvin = Needle::new("\u{212A}elvin");
        assert!(kelvin.found_in("273 kelvin"));
        assert!(!Needle::new("").found_in("anything"));
    }

    #[test]
    fn the_leading_level_word_goes_to_the_level_column() {
        assert_eq!(leading_level_word("ERROR boom"), Some(("ERROR", 6)));
        assert_eq!(leading_level_word("INFO  GET /a"), Some(("INFO", 6)));
        assert_eq!(leading_level_word("WARNING: slow"), Some(("WARNING:", 9)));
        assert_eq!(leading_level_word("[error] boom"), Some(("[error]", 8)));
        assert_eq!(leading_level_word("ERROR"), Some(("ERROR", 5)));
        // Not in capitals, not at the start, or not a level: the text keeps it.
        assert_eq!(leading_level_word("Error: boom"), None);
        assert_eq!(leading_level_word("level=error boom"), None);
        assert_eq!(leading_level_word("GET /api"), None);
        assert_eq!(leading_level_word("E1118 08:41:06"), None);
    }

    #[test]
    fn level_counts_follow_the_buffer_when_lines_are_dropped() {
        let mut buffer = LogBuffer::with_ring(LogRing::with_caps(4, 1_000));
        let app = target(&pod(), "app", false);
        buffer.apply_lines(
            1,
            &app,
            vec![
                line(1, "ERROR a"),
                line(2, "  at x"),
                line(3, "WARN b"),
                line(4, "INFO c"),
            ],
            0,
        );
        let counts = buffer.counts();
        assert_eq!((counts.error, counts.warn, counts.info), (2, 1, 1));
        // Two more lines push the two error lines out of the ring.
        buffer.apply_lines(1, &app, vec![line(5, "INFO d"), line(6, "ERROR e")], 0);
        let counts = buffer.counts();
        assert_eq!((counts.error, counts.warn, counts.info), (1, 1, 2));
        assert_eq!(buffer.dropped, 2);
        assert_eq!(buffer.counts().of(LevelFilter::Error), Some(1));
        assert_eq!(buffer.counts().of(LevelFilter::All), None);
        // A new session starts from zero.
        buffer.apply_state(2, &app, LogState::Connecting);
        assert_eq!(buffer.counts(), LevelCounts::default());
    }

    #[test]
    fn the_filter_and_the_search_combine_and_follow_new_and_dropped_lines() {
        let mut buffer = LogBuffer::with_ring(LogRing::with_caps(6, 10_000));
        let app = target(&pod(), "app", false);
        buffer.apply_lines(
            1,
            &app,
            vec![
                line(1, "ERROR OOMKilled once"),
                line(2, "INFO OOM report"),
                line(3, "ERROR timeout"),
                line(4, "WARN heap 95%"),
            ],
            0,
        );
        buffer.set_view(LevelFilter::Error, "oom");
        assert_eq!(buffer.shown_count(), 2);
        assert_eq!(buffer.match_count(), 1, "matches among the shown lines");
        assert_eq!(buffer.match_line(0), Some(0));
        let shown: Vec<u64> = buffer
            .shown_lines(0, 10)
            .map(|(_, line, _)| line.seq)
            .collect();
        assert_eq!(shown, vec![1, 3]);
        // New lines join the lists as they arrive.
        buffer.apply_lines(
            1,
            &app,
            vec![line(5, "ERROR OOMKilled again"), line(6, "INFO ok")],
            0,
        );
        assert_eq!(buffer.shown_count(), 3);
        assert_eq!(buffer.match_lines(), vec![0, 2]);
        // Two more lines push lines 1 and 2 out: the first match goes with them.
        buffer.apply_lines(1, &app, vec![line(7, "ERROR x"), line(8, "INFO y")], 0);
        assert_eq!(buffer.shown_count(), 3, "lines 3, 5 and 7");
        assert_eq!(buffer.match_lines(), vec![1]);
        let shown: Vec<(usize, u64, Option<Level>)> = buffer
            .shown_lines(0, 10)
            .map(|(index, line, level)| (index, line.seq, level))
            .collect();
        assert_eq!(
            shown,
            vec![
                (0, 3, Some(Level::Error)),
                (1, 5, Some(Level::Error)),
                (2, 7, Some(Level::Error))
            ]
        );
        // Back to every line: the search counts over all of them.
        buffer.set_view(LevelFilter::All, "oom");
        assert_eq!(buffer.shown_count(), 6);
        assert_eq!(buffer.match_lines(), vec![2]);
        // The filter and the search stay for the next session.
        buffer.set_view(LevelFilter::Warn, "heap");
        buffer.expect_new_session();
        buffer.apply_lines(9, &app, vec![line(1, "WARN heap 99%"), line(2, "INFO")], 0);
        assert_eq!(buffer.level_filter(), LevelFilter::Warn);
        assert_eq!(buffer.query(), "heap");
        assert_eq!(buffer.shown_count(), 1);
        assert_eq!(buffer.match_count(), 1);
    }

    // ---------------------------------------------------------------- download

    #[test]
    fn a_download_holds_every_line_with_its_time() {
        let mut buffer = LogBuffer::default();
        let app = target(&pod(), "app", true);
        let mut first = line(1, "ERROR boom");
        first.at = Some(1_794_991_266_118);
        buffer.apply_lines(1, &app, vec![first, line(2, "  at x")], 0);
        // The filter and the search do not cut the download.
        buffer.set_view(LevelFilter::Warn, "nothing");
        assert_eq!(
            download_text(&buffer),
            "2026-11-18T08:41:06.118Z ERROR boom\n  at x\n"
        );
        assert_eq!(
            log_file_base(&app, "20261118-084106"),
            "api-0-app-previous-20261118-084106"
        );
        let odd = LogTarget {
            object: ObjectKey::namespaced(Kind::Pod, "shop", "../etc/x y"),
            container: "c/d".to_string(),
            previous: false,
        };
        assert_eq!(log_file_base(&odd, "s"), "_etc_x_y-c_d-s");
        // The longest names a cluster allows still make a file name the system takes:
        // `<base>-999.log` fits in 255 bytes.
        let longest = LogTarget {
            object: ObjectKey::namespaced(Kind::Pod, "shop", &"p".repeat(253)),
            container: "c".repeat(63),
            previous: true,
        };
        let base = log_file_base(&longest, "20261118-084106");
        assert!(format!("{base}-999.log").len() <= 255, "{}", base.len());
        assert!(base.ends_with("-previous-20261118-084106"));
        let dir = tempfile::tempdir().expect("a temp folder");
        let saved = save_log_file(dir.path(), &base, "x\n").expect("a long name is saved");
        assert!(saved.starts_with(dir.path()));
    }

    #[test]
    fn a_download_never_overwrites_and_is_private() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let base = "api-0-app-20261118-084106";
        let first = save_log_file(dir.path(), base, "one\n").expect("first");
        let second = save_log_file(dir.path(), base, "two\n").expect("second");
        let third = save_log_file(dir.path(), base, "three\n").expect("third");
        let name = |path: &PathBuf| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        assert_eq!(name(&first), format!("{base}.log"));
        assert_eq!(name(&second), format!("{base}-1.log"));
        assert_eq!(name(&third), format!("{base}-2.log"));
        assert_eq!(
            std::fs::read_to_string(&first).ok().as_deref(),
            Some("one\n")
        );
        assert_eq!(
            std::fs::read_to_string(&third).ok().as_deref(),
            Some("three\n")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&first, &second, &third] {
                let mode = std::fs::metadata(path)
                    .map(|meta| meta.permissions().mode() & 0o777)
                    .unwrap_or(0);
                assert_eq!(mode, 0o600, "{path:?}");
            }
        }
        // A folder that does not exist: an error, nothing written elsewhere.
        assert!(save_log_file(&dir.path().join("missing"), base, "x").is_err());
        // An incident report is saved the same way.
        let report = save_new_file(dir.path(), base, "md", "## api\n").expect("a report");
        let again = save_new_file(dir.path(), base, "md", "## api\n").expect("another one");
        assert_eq!(name(&report), format!("{base}.md"));
        assert_eq!(name(&again), format!("{base}-1.md"));
    }
}
