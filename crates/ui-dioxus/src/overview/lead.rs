//! The geometry of the lead chart of the Overview, without drawing: one time axis for the
//! curves, the causes and the lanes, the threads that stand for a fixed number of Pods, and
//! the lanes under them (O1 of `docs/behaviour.md`, "Charts" of `DESIGN.md`).
//!
//! Every function takes numbers and gives numbers or the `d` of an SVG path, so that the
//! same axis serves the chart, the line of the main cause that crosses it, and the hours under
//! it.
//!
//! What the app did not count is never drawn as a zero: a period without a sample gives a
//! hole ([`gaps`]), and a curve stops at its edge.

use std::fmt::Write as _;

use kd_api::UnixMillis;
use kd_api::fleet::PodTrouble;
use kd_api::overview::{OverviewBucket, OverviewSeries, PodCounts};

use super::deck::Deck;
use super::empty_bucket;

/// One minute, in milliseconds.
const MINUTE: i64 = 60_000;

/// The statuses that are stacked, from the bottom: the three failures, then the wait.
pub const BANDS: [PodTrouble; 4] = [
    PodTrouble::CrashLoop,
    PodTrouble::ImagePull,
    PodTrouble::OtherFailure,
    PodTrouble::Pending,
];

/// The place of Pending in [`BANDS`]: it waits, it does not fail.
pub const PENDING: usize = 3;

/// The counts of `pods` in the order of [`BANDS`].
pub fn bands_of(pods: &PodCounts) -> [u32; 4] {
    [
        pods.crash_loop_back_off,
        pods.image_pull_back_off,
        pods.failed,
        pods.pending,
    ]
}

/// The place of a state in [`BANDS`].
pub fn band_of(trouble: PodTrouble) -> Option<usize> {
    BANDS.iter().position(|band| *band == trouble)
}

// ------------------------------------------------------------------ the periods

/// The Pods at the end of one period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    /// The start of the period: the identity of a moment.
    pub start: UnixMillis,
    /// Its end, or now for the one under way: when the Pods were counted.
    pub end: UnixMillis,
    /// The Pods by status, in the order of [`BANDS`]; `None` when nothing was counted.
    pub counts: Option<[u32; 4]>,
    /// The Pods that run.
    pub running: u32,
}

impl Point {
    /// The failing Pods, or none.
    pub fn failing(&self) -> u32 {
        self.counts
            .map_or(0, |counts| counts[..PENDING].iter().sum())
    }

    /// Every Pod out of Running that the chart stacks.
    pub fn total(&self) -> u32 {
        self.counts.map_or(0, |counts| counts.iter().sum())
    }
}

/// When a period ends: a question asked "at that moment" uses it, so a Pod that began to
/// fail inside the period already counts there.
pub fn end_of(series: &OverviewSeries, start: UnixMillis) -> UnixMillis {
    (start + series.bucket_ms).min(series.at).max(start)
}

/// The periods of `series`. The last one takes `now`, the counts of the snapshot at this
/// second, so that the number, the curve and the cabinets never disagree.
pub fn points(series: &OverviewSeries, now: Option<&PodCounts>) -> Vec<Point> {
    let last = series.buckets.len().saturating_sub(1);
    series
        .buckets
        .iter()
        .enumerate()
        .map(|(index, bucket)| {
            let pods = match now {
                Some(now) if index == last => Some(now),
                _ => bucket.pods.as_ref(),
            };
            Point {
                start: bucket.start,
                end: end_of(series, bucket.start),
                counts: pods.map(bands_of),
                running: pods.map_or(0, |pods| pods.running),
            }
        })
        .collect()
}

/// A time without a count, between two periods that have one: the app was closed, or it read
/// a list again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    /// Its start.
    pub from: UnixMillis,
    /// Its end.
    pub to: UnixMillis,
}

/// Whether a period lies before the history of this app: nothing is said of it, and
/// nothing is hatched.
pub fn before_history(series: &OverviewSeries, bucket: &OverviewBucket) -> bool {
    series
        .collecting_since
        .is_none_or(|since| bucket.start + series.bucket_ms <= since)
}

/// The holes of `series`: the app had started its history, and was closed.
pub fn gaps(series: &OverviewSeries) -> Vec<Gap> {
    let mut found: Vec<Gap> = Vec::new();
    let last = series.buckets.len().saturating_sub(1);
    for (index, bucket) in series.buckets.iter().enumerate() {
        // The period under way has no whole minute yet: it is not a hole.
        if index == last || !empty_bucket(bucket) || before_history(series, bucket) {
            continue;
        }
        let end = end_of(series, bucket.start);
        match found.last_mut() {
            Some(gap) if gap.to == bucket.start => gap.to = end,
            _ => found.push(Gap {
                from: bucket.start,
                to: end,
            }),
        }
    }
    found
}

// ------------------------------------------------------------------ the frame

/// A row of the chart, from its top to its foot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    /// Its top.
    pub y0: f64,
    /// Its foot.
    pub y1: f64,
}

impl Row {
    /// Its height.
    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    /// Its middle.
    pub fn middle(&self) -> f64 {
        (self.y0 + self.y1) / 2.0
    }
}

/// The chart in its box: the time axis and the rows on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Plot {
    /// The width of the box.
    pub width: f64,
    /// Its height.
    pub height: f64,
    /// Where the time starts, in pixels.
    pub x0: f64,
    /// Where it ends: now.
    pub x1: f64,
    /// The start of the time.
    pub from: UnixMillis,
    /// Its end.
    pub to: UnixMillis,
    /// The curves.
    pub lead: Row,
    /// The height of the numbers of the causes, when one is on the chart.
    pub rail: Option<f64>,
    /// The top of the words that say of which period the lanes count.
    pub since: f64,
    /// The lanes, from the top.
    pub lanes: Vec<Row>,
    /// The top of the legend.
    pub legend: f64,
    /// Two numbers side by side, centre to centre.
    pub step: f64,
}

/// The height of the axis and its hours.
const AXIS: f64 = 23.0;
/// From one lane to the next, as a share of the height of the chart, and its most: in a high
/// window the height goes to the curves.
const PITCH: (f64, f64) = (0.096, 56.0);
/// The share of that step a lane fills.
const LANE: f64 = 0.66;
/// How many lanes the chart has at most.
pub const LANES: usize = 4;

impl Plot {
    /// The chart of `deck` over `series`, with `lanes` rows under the curves; `causes`:
    /// one of the first issues started inside the period.
    pub fn of(deck: &Deck, series: &OverviewSeries, lanes: usize, causes: bool) -> Plot {
        let to = series.at;
        let from = series.buckets.first().map_or(to, |bucket| bucket.start);
        Plot::over(deck, (from.min(to - 1), to), lanes, causes)
    }

    /// The chart of `deck` before its history is read: the rows alone, on no time.
    pub fn empty(deck: &Deck) -> Plot {
        Plot::over(deck, (0, 1), LANES, true)
    }

    fn over(deck: &Deck, (from, to): (UnixMillis, UnixMillis), lanes: usize, causes: bool) -> Plot {
        let size = deck.size;
        let (width, height) = (f64::from(deck.lead.w), f64::from(deck.lead.h));
        let pitch = (PITCH.0 * height).round().min(PITCH.1);
        let lane = LANE * pitch;
        // The axis is under the last lane; the others stand on it, one step apart.
        let foot = |under: usize| height - AXIS - under as f64 * pitch;
        let lanes: Vec<Row> = (0..lanes)
            .rev()
            .map(|under| Row {
                y0: foot(under) - lane,
                y1: foot(under),
            })
            .collect();
        let first = lanes.first().map_or(height - AXIS, |lane| lane.y0);
        // Between the curves and the first lane: the numbers of the causes, and the period.
        let base = (first - size.pick(27.0, 32.0)).round();
        let top: f64 = size.pick(26.0, 30.0);
        // Without a number under them, the curves come a little lower.
        let y1 = if causes { base } else { base + 8.0 };
        Plot {
            width,
            height,
            x0: size.pick(124.0, 140.0),
            x1: width - 14.0,
            from,
            to,
            lead: Row {
                y0: top,
                y1: y1.max(top + 24.0),
            },
            rail: causes.then_some(base + 15.0),
            since: if causes { base + 8.0 } else { base },
            lanes,
            legend: size.pick(56.0, 68.0),
            step: size.pick(17.0, CAUSE_STEP),
        }
    }

    /// The axis of each row, before there is anything to draw on it.
    pub fn lines(&self) -> String {
        let mut path = Path::default();
        for row in std::iter::once(&self.lead).chain(&self.lanes) {
            path.start(self.x0, row.y1).across(self.x1);
        }
        path.into_text()
    }

    /// The place of an instant on the axis.
    pub fn x(&self, at: UnixMillis) -> f64 {
        let share = (at - self.from) as f64 / (self.to - self.from) as f64;
        self.x0 + share.clamp(0.0, 1.0) * (self.x1 - self.x0)
    }

    /// The foot of the last row: where the axis is.
    pub fn base(&self) -> f64 {
        self.lanes.last().map_or(self.lead.y1, |lane| lane.y1)
    }

    /// Pixels of one minute.
    fn minute(&self) -> f64 {
        (self.x1 - self.x0) * MINUTE as f64 / (self.to - self.from) as f64
    }
}

/// The step between two hours written under the axis, in minutes: the shortest that leaves
/// them room. Days on a week.
pub fn hour_step(plot: &Plot, days: bool) -> i64 {
    if days {
        let day = 1_440.0 * plot.minute();
        return 1_440 * (48.0 / day).ceil().max(1.0) as i64;
    }
    [5, 10, 15, 20, 30, 60, 120, 180, 240, 360, 720]
        .into_iter()
        .find(|step| *step as f64 * plot.minute() > 62.0)
        .unwrap_or(720)
}

/// The instants to write under the axis: `minute_of_day` gives the local minute of the
/// first one, so that the hours are round where the user is.
pub fn hours(plot: &Plot, step: i64, minute_of_day: impl Fn(UnixMillis) -> u16) -> Vec<UnixMillis> {
    let first = i64::from(minute_of_day(plot.from));
    let mut at = plot.from + (step - first % step) % step * MINUTE;
    let mut found = Vec::new();
    while at < plot.to {
        let x = plot.x(at);
        if x <= plot.x1 - 54.0 && x >= plot.x0 + 6.0 {
            found.push(at);
        }
        at += step * MINUTE;
    }
    found
}

/// Round values for the scale of the curves: whole numbers, `wanted` lines at most.
pub fn ticks(max: f64, wanted: f64) -> Vec<f64> {
    let raw = max / wanted;
    let power = 10_f64.powf(raw.max(1.0).log10().floor());
    let steps = [1.0, 2.0, 5.0, 10.0].map(|round| round * power);
    // One line at least: a step over the top would leave the curves without a scale.
    let step = steps
        .into_iter()
        .find(|step| *step >= raw - 1e-9)
        .filter(|step| *step <= max)
        .or_else(|| steps.into_iter().rev().find(|step| *step <= max))
        .unwrap_or(1.0);
    let mut values = Vec::new();
    let mut value = step;
    while value <= max * 1.000_1 {
        values.push(value);
        value += step;
    }
    values
}

// ------------------------------------------------------------------ paths

/// One decimal: enough for a screen, and the same text at each render.
pub fn round1(value: f64) -> f64 {
    let rounded = (value * 10.0).round() / 10.0;
    // Never "-0".
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// The `d` of an SVG path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Path(String);

impl Path {
    /// Goes to a point without a line.
    pub fn start(&mut self, x: f64, y: f64) -> &mut Path {
        self.put(format_args!("M{} {}", round1(x), round1(y)))
    }

    /// A line to a point.
    pub fn line(&mut self, x: f64, y: f64) -> &mut Path {
        self.put(format_args!("L{} {}", round1(x), round1(y)))
    }

    /// A line across, to `x`.
    pub fn across(&mut self, x: f64) -> &mut Path {
        self.put(format_args!("H{}", round1(x)))
    }

    /// A line up or down, to `y`.
    pub fn down(&mut self, y: f64) -> &mut Path {
        self.put(format_args!("V{}", round1(y)))
    }

    /// Back to where it started.
    pub fn close(&mut self) -> &mut Path {
        self.put(format_args!("Z"))
    }

    fn put(&mut self, part: std::fmt::Arguments<'_>) -> &mut Path {
        // Writing to a String never fails.
        let _ = self.0.write_fmt(part);
        self
    }

    /// Nothing is drawn.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The text of the attribute.
    pub fn into_text(self) -> String {
        self.0
    }
}

/// A run of points through which a line goes.
fn through(path: &mut Path, points: &[(f64, f64)]) {
    for (index, (x, y)) in points.iter().enumerate() {
        if index == 0 && path.is_empty() {
            path.start(*x, *y);
        } else {
            path.line(*x, *y);
        }
    }
}

// ------------------------------------------------------------------ the threads

/// How many Pods one thread stands for, from the height of one Pod: the smallest round
/// number that leaves 5 px between two threads: closer, they read as a ground.
pub fn threads_step(one: f64) -> u32 {
    [1_u32, 2, 5, 10, 20, 50, 100]
        .into_iter()
        .find(|step| f64::from(*step) * one >= 5.0)
        .unwrap_or(200)
}

/// The curve of one status.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    /// Its status.
    pub trouble: PodTrouble,
    /// Its ground.
    pub ground: String,
    /// Its threads.
    pub threads: String,
    /// Its upper edge.
    pub crest: String,
    /// The end of each thread, at the right of now: one Pod, or a few, as a dot.
    pub ends: Vec<(f64, f64)>,
}

/// The curves of the lead chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Threads {
    /// How many Pods one thread stands for.
    pub per: u32,
    /// So few Pods that each has its own thick line.
    pub lone: bool,
    /// The radius of the end of a thread.
    pub radius: f64,
    /// The number of Pods at the top of the row.
    pub max: f64,
    /// The row they are drawn in.
    pub row: Row,
    /// The statuses that had a Pod in the period, from the bottom.
    pub bands: Vec<Band>,
}

/// What the words over the curves cover: nothing goes under them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Words {
    /// Their right edge.
    pub right: f64,
    /// Their foot.
    pub foot: f64,
}

/// One period of a run of periods that were counted.
struct Stop {
    x: f64,
    /// The foot and the top of each band.
    stack: [(f64, f64); 4],
    counts: [u32; 4],
}

/// The runs of periods that were counted. The first one of a run starts with its period:
/// its count is known at its end only, and it is the only one there is.
fn runs(plot: &Plot, points: &[Point]) -> Vec<Vec<Stop>> {
    let mut runs: Vec<Vec<Stop>> = Vec::new();
    let mut open = false;
    for point in points {
        let Some(counts) = point.counts else {
            open = false;
            continue;
        };
        let mut foot = 0.0;
        let stack = counts.map(|count| {
            let band = (foot, foot + f64::from(count));
            foot = band.1;
            band
        });
        let stop = |at| Stop {
            x: plot.x(at),
            stack,
            counts,
        };
        if !open {
            runs.push(vec![stop(point.start)]);
            open = true;
        }
        if let Some(run) = runs.last_mut() {
            run.push(stop(point.end));
        }
    }
    runs
}

impl Threads {
    /// The curves of `points` on `plot`. `words`: what is written over them, at the left.
    pub fn of(plot: &Plot, points: &[Point], words: Words) -> Threads {
        let row = plot.lead;
        let most = points.iter().map(Point::total).max().unwrap_or(0).max(1);
        let most = f64::from(most);
        let mut max = if most < 12.0 {
            (most + 0.6).max(2.6)
        } else {
            most * 1.04
        };
        // Under the words the curves stay lower than their foot: the whole scale grows.
        let under = points
            .iter()
            .filter(|point| plot.x(point.start) < words.right)
            .map(Point::total)
            .max()
            .unwrap_or(0);
        let room = (row.y1 - words.foot.max(row.y0)).max(20.0);
        max = max.max(f64::from(under) * row.height() / room);

        let one = row.height() / max;
        let per = threads_step(one);
        let lone = per == 1 && one > 6.0;
        let radius = if lone {
            (one * 0.3).min(4.0)
        } else {
            (f64::from(per) * one * 0.36).min(1.5)
        };
        let mut threads = Threads {
            per,
            lone,
            radius,
            max,
            row,
            bands: Vec::new(),
        };
        let runs = runs(plot, points);
        for (index, trouble) in BANDS.into_iter().enumerate() {
            let used = |stop: &Stop| stop.counts[index] > 0;
            if runs.iter().flatten().any(used) {
                let band = threads.band(index, trouble, &runs);
                threads.bands.push(band);
            }
        }
        threads
    }

    /// The height of a number of Pods.
    pub fn y(&self, pods: f64) -> f64 {
        self.row.y1 - pods * self.row.height() / self.max
    }

    /// The curve of the status at `index` of [`BANDS`].
    fn band(&self, index: usize, trouble: PodTrouble, runs: &[Vec<Stop>]) -> Band {
        let (mut ground, mut lines, mut crest) =
            (Path::default(), Path::default(), Path::default());
        let mut ends = Vec::new();
        let per = f64::from(self.per);
        // Alone, a thread is the Pod itself: it goes through the middle of its place.
        let middle = if self.lone { 0.5 } else { 0.0 };
        for (run_index, run) in runs.iter().enumerate() {
            let top = |stop: &Stop| (stop.x, self.y(stop.stack[index].1));
            if !self.lone && run.iter().any(|stop| stop.counts[index] > 0) {
                for (at, stop) in run.iter().enumerate() {
                    let (x, y) = top(stop);
                    if at == 0 {
                        ground.start(x, y);
                    } else {
                        ground.line(x, y);
                    }
                }
                for stop in run.iter().rev() {
                    ground.line(stop.x, self.y(stop.stack[index].0));
                }
                ground.close();
            }
            let most = run.iter().map(|stop| stop.counts[index]).max().unwrap_or(0);
            let mut value = self.per;
            while value <= most {
                let height = f64::from(value) - middle;
                let mut on = false;
                for (at, stop) in run.iter().enumerate() {
                    if stop.counts[index] < value {
                        on = false;
                        continue;
                    }
                    let (x, y) = (stop.x, self.y(stop.stack[index].0 + height));
                    if on && self.lone {
                        // One Pod is there or is not: its line is level, and makes room at
                        // once for one that comes under it.
                        lines.down(y).across(x);
                    } else if on {
                        lines.line(x, y);
                    } else {
                        // It starts where the count reached it, between the two periods.
                        match at.checked_sub(1).and_then(|before| run.get(before)) {
                            Some(before) => {
                                let had = f64::from(before.counts[index]);
                                let share = (f64::from(value) - had)
                                    / (f64::from(stop.counts[index]) - had);
                                let left = before.x + (stop.x - before.x) * share;
                                if self.lone {
                                    lines.start(left, y).across(x);
                                } else {
                                    let foot = before.stack[index].0
                                        + (stop.stack[index].0 - before.stack[index].0) * share;
                                    lines.start(left, self.y(foot + height)).line(x, y);
                                }
                            }
                            None => {
                                lines.start(x, y);
                            }
                        }
                        on = true;
                    }
                }
                let last = run.last().filter(|_| run_index + 1 == runs.len());
                if let Some(last) = last.filter(|last| last.counts[index] >= value) {
                    let half = if self.lone { 0.5 } else { per / 2.0 };
                    let foot = last.stack[index].0;
                    ends.push((last.x + 5.0, self.y(foot + f64::from(value) - half)));
                }
                value += self.per;
            }
            if self.lone {
                continue;
            }
            // The edge is drawn while there is something under it, and one step before.
            let mut on = false;
            for (at, stop) in run.iter().enumerate() {
                let before = at.checked_sub(1).and_then(|before| run.get(before));
                let had = before.is_some_and(|before| before.counts[index] > 0);
                if stop.counts[index] == 0 && !had {
                    on = false;
                    continue;
                }
                if !on {
                    let first = before.unwrap_or(stop);
                    let (x, y) = top(first);
                    crest.start(x, y);
                    on = true;
                }
                let (x, y) = top(stop);
                crest.line(x, y);
            }
        }
        Band {
            trouble,
            ground: ground.into_text(),
            threads: lines.into_text(),
            crest: crest.into_text(),
            ends,
        }
    }

    /// While the app was closed the Pods that still fail now had started already: at least
    /// so many. `starts` are the known starts of those Pods, unknown ones as the past.
    pub fn at_least(&self, plot: &Plot, gap: Gap, starts: &[UnixMillis]) -> String {
        let mut count = starts.iter().filter(|start| **start <= gap.from).count();
        let mut path = Path::default();
        path.start(plot.x(gap.from), self.y(count as f64));
        let mut inside: Vec<UnixMillis> = starts
            .iter()
            .copied()
            .filter(|start| *start > gap.from && *start < gap.to)
            .collect();
        inside.sort_unstable();
        for start in inside {
            count += 1;
            path.across(plot.x(start)).down(self.y(count as f64));
        }
        path.across(plot.x(gap.to));
        path.into_text()
    }
}

// ------------------------------------------------------------------ a calm cluster

/// The curve of a cluster where nothing fails: what runs, in threads as well.
#[derive(Debug, Clone, PartialEq)]
pub struct Flow {
    /// How many Pods one thread stands for.
    pub per: u32,
    /// The number at the top.
    pub max: f64,
    /// Its row, under the words.
    pub row: Row,
    /// Its ground.
    pub ground: String,
    /// Its threads, from the foot, with their opacity.
    pub threads: Vec<(String, f64)>,
    /// Its upper edge.
    pub crest: String,
    /// The end of each thread, with its opacity.
    pub ends: Vec<(f64, f64, f64)>,
    /// What failed or waited during the period, on the edge.
    pub trouble: Vec<Trouble>,
}

/// A time when Pods failed or waited in a period that ends well.
#[derive(Debug, Clone, PartialEq)]
pub struct Trouble {
    /// Its line, on the edge of the curve.
    pub path: String,
    /// The most Pods that failed, or waited when none failed.
    pub pods: u32,
    /// Whether they failed.
    pub failing: bool,
    /// The middle of its number.
    pub x: f64,
    /// The foot of its number.
    pub y: f64,
}

impl Flow {
    /// The curve of the Pods that run, in `points`.
    pub fn of(plot: &Plot, points: &[Point], words: Words) -> Flow {
        let top = plot.lead.y0.max(words.foot);
        let row = Row {
            y0: top.min(plot.lead.y1 - 20.0),
            y1: plot.lead.y1,
        };
        let counted = |point: &&Point| point.counts.is_some();
        let max = f64::from(
            points
                .iter()
                .filter(counted)
                .map(|point| point.running)
                .max()
                .unwrap_or(0)
                .max(1),
        );
        let one = row.height() / max;
        let per = [1_u32, 2, 5, 10, 20, 50, 100, 200, 500, 1_000, 2_000, 5_000]
            .into_iter()
            .find(|step| f64::from(*step) * one >= 2.9)
            .unwrap_or(10_000);
        let y = |pods: f64| row.y1 - pods * one;

        // The runs of counted periods, as (x, Pods).
        let mut runs: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut open = false;
        for point in points {
            if point.counts.is_none() {
                open = false;
                continue;
            }
            if !open {
                runs.push(vec![(plot.x(point.start), f64::from(point.running))]);
                open = true;
            }
            if let Some(run) = runs.last_mut() {
                run.push((plot.x(point.end), f64::from(point.running)));
            }
        }
        let (mut ground, mut crest) = (Path::default(), Path::default());
        for run in &runs {
            for path in [&mut ground, &mut crest] {
                for (index, (x, pods)) in run.iter().enumerate() {
                    if index == 0 {
                        path.start(*x, y(*pods));
                    } else {
                        path.line(*x, y(*pods));
                    }
                }
            }
            if let Some((x, _)) = run.first() {
                ground.down(row.y1).across(*x).close();
            }
        }
        let count = (max / f64::from(per)).floor();
        let mut threads = Vec::new();
        let mut ends = Vec::new();
        let mut rank = 1.0;
        while rank <= count {
            let value = rank * f64::from(per);
            let mut path = Path::default();
            for run in &runs {
                let mut before: Option<(f64, f64)> = None;
                for (x, pods) in run {
                    let (on, was) = (*pods >= value, before.is_some_and(|(_, had)| had >= value));
                    let crossing = before.map_or(*x, |(from, had)| {
                        if (had - pods).abs() < f64::EPSILON {
                            from
                        } else {
                            from + (x - from) * (value - had) / (pods - had)
                        }
                    });
                    match (was, on) {
                        (false, true) => {
                            path.start(if before.is_some() { crossing } else { *x }, y(value))
                                .across(*x);
                        }
                        (true, true) => {
                            path.across(*x);
                        }
                        (true, false) => {
                            path.across(crossing);
                        }
                        (false, false) => {}
                    }
                    before = Some((*x, *pods));
                }
            }
            let share: f64 = rank / count;
            threads.push((path.into_text(), 0.10 + 0.34 * share.powf(1.6)));
            let last = runs.last().and_then(|run| run.last());
            if let Some((x, _)) = last.filter(|(_, pods)| *pods >= value) {
                let middle = y(value - f64::from(per) / 2.0);
                ends.push((x + 5.0, middle, 0.45 + 0.5 * share));
            }
            rank += 1.0;
        }
        Flow {
            per,
            max,
            row,
            ground: ground.into_text(),
            threads,
            crest: crest.into_text(),
            ends,
            trouble: trouble(plot, points, &y),
        }
    }

    /// The height of a number of Pods.
    pub fn y(&self, pods: f64) -> f64 {
        self.row.y1 - pods * self.row.height() / self.max
    }
}

/// The runs of periods when a Pod failed or waited. A period that was not counted cuts a
/// run: a run holds only what was counted.
fn troubled(points: &[Point]) -> impl Iterator<Item = &[Point]> {
    points
        .split(|point| point.total() == 0)
        .filter(|run| !run.is_empty())
}

/// The most Pods of a run that failed at one time, and that they failed; else the most that
/// waited.
fn most_of(run: &[Point]) -> (u32, bool) {
    let failing = run.iter().map(Point::failing).max().unwrap_or(0);
    let most = run.iter().map(Point::total).max().unwrap_or(0);
    if failing > 0 {
        (failing, true)
    } else {
        (most, false)
    }
}

/// A time when Pods failed or waited, and which ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// The start of its first period: the moment a row of the list points at.
    pub from: UnixMillis,
    /// The end of its last one.
    pub to: UnixMillis,
    /// The most Pods that failed at one time, or that waited when none failed.
    pub pods: u32,
    /// Whether they failed.
    pub failing: bool,
}

/// What ended in `points`, the oldest first. What still goes on is not in it. The chart
/// draws the same runs ([`Flow::trouble`]), so the list and the chart cannot disagree.
pub fn ended(points: &[Point]) -> Vec<Ended> {
    let now = points.last().map(|point| point.start);
    troubled(points)
        .filter_map(|run| {
            let (first, last) = (run.first()?, run.last()?);
            let (pods, failing) = most_of(run);
            (Some(last.start) != now).then_some(Ended {
                from: first.start,
                to: last.end,
                pods,
                failing,
            })
        })
        .collect()
}

/// The times of `points` when a Pod failed or waited, on the edge of the curve.
fn trouble(plot: &Plot, points: &[Point], y: &dyn Fn(f64) -> f64) -> Vec<Trouble> {
    let mut found = Vec::new();
    let mut last = f64::NEG_INFINITY;
    for run in troubled(points) {
        let (Some(first), Some(end)) = (run.first(), run.last()) else {
            continue;
        };
        let line: Vec<(f64, f64)> = run
            .iter()
            .flat_map(|point| [point.start, point.end].map(|at| (at, point.running)))
            .map(|(at, running)| (plot.x(at), y(f64::from(running))))
            .collect();
        let mut path = Path::default();
        through(&mut path, &line);
        let (most, failing) = most_of(run);
        let x =
            ((plot.x(first.start) + plot.x(end.end)) / 2.0).clamp(plot.x0 + 34.0, plot.x1 - 34.0);
        // Two numbers never lie over each other: the second one is in the table.
        let pods = if x - last > 78.0 {
            last = x;
            most
        } else {
            0
        };
        found.push(Trouble {
            path: path.into_text(),
            pods,
            failing,
            x,
            y: line
                .iter()
                .map(|point| point.1)
                .fold(row_top(plot), f64::min)
                - 9.0,
        });
    }
    found
}

/// The foot of the curves, as a start to look for the highest point.
fn row_top(plot: &Plot) -> f64 {
    plot.lead.y1
}

// ------------------------------------------------------------------ the causes

/// The number of an issue on the chart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cause {
    /// The rank of the issue, from 0.
    pub index: usize,
    /// Where it started.
    pub x: f64,
    /// Where its number stands: two numbers never touch.
    pub place: f64,
}

/// Whether an issue that started at `start` is on a chart that begins at `from`. One that started
/// after the last reading of the history, up to a minute old, is at its right edge: now.
pub fn on_chart(from: UnixMillis, start: UnixMillis) -> bool {
    start > from
}

/// The step of two numbers: the width of a disc. They are smaller in a small window, where the
/// end of the chart is near.
const CAUSE_STEP: f64 = 20.0;

/// Places the numbers of the issues on their rail, from their starts (rank, instant). The
/// first issue keeps its exact place, which its line goes to, and the others are pushed away
/// from it. They all stay in the chart, as the list of the problems is beside it with the same
/// numbers: those that have no room left on one side of the first stand on its other side.
pub fn causes(plot: &Plot, starts: &[(usize, UnixMillis)]) -> Vec<Cause> {
    let mut list: Vec<Cause> = starts
        .iter()
        .filter(|(_, at)| on_chart(plot.from, *at))
        .map(|(index, at)| {
            let x = plot.x(*at);
            Cause {
                index: *index,
                x,
                place: x.clamp(plot.x0 + 9.0, plot.x1 + 2.0),
            }
        })
        .collect();
    list.sort_by(|left, right| {
        left.x
            .total_cmp(&right.x)
            .then(left.index.cmp(&right.index))
    });
    let Some(last) = list.len().checked_sub(1) else {
        return list;
    };
    let (low, high) = (plot.x0 + 9.0, plot.width - CAUSE_STEP / 2.0);
    let main = match list.iter().position(|cause| cause.index == 0) {
        Some(main) => {
            let first = list.remove(main);
            let room = |width: f64| (width / plot.step) as usize;
            let (before, after) = (room(first.place - low), room(high - first.place));
            let main = main.min(before).max(last.saturating_sub(after));
            list.insert(main, first);
            main
        }
        None => 0,
    };
    let push_right = |list: &mut [Cause], from: usize| {
        for next in from + 1..list.len() {
            list[next].place = list[next].place.max(list[next - 1].place + plot.step);
        }
    };
    let push_left = |list: &mut [Cause], from: usize| {
        for next in (0..from).rev() {
            list[next].place = list[next].place.min(list[next + 1].place - plot.step);
        }
    };
    push_right(&mut list, main);
    push_left(&mut list, main);
    if list[last].place > high {
        list[last].place = high;
        push_left(&mut list, last);
    }
    if list[0].place < low {
        list[0].place = low;
        push_right(&mut list, 0);
    }
    list
}

// ------------------------------------------------------------------ the lanes

/// A lane of sums: one step per period, up, and down for what failed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Steps {
    /// The outline of the whole periods.
    pub line: String,
    /// The ground of the whole periods.
    pub ground: String,
    /// The outline of the periods counted in part.
    pub partial: String,
    /// Their ground.
    pub partial_ground: String,
}

/// The two directions of a lane of sums.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sums {
    /// Where nothing is: the foot of the lane, or the line between the two directions.
    pub zero: f64,
    /// What went well, or the only count there is.
    pub up: Steps,
    /// What failed.
    pub down: Option<Steps>,
}

/// The lane of a count per period, in `row`. `down`: a second count, drawn downward.
pub fn sums(
    plot: &Plot,
    row: Row,
    series: &OverviewSeries,
    up: impl Fn(&OverviewBucket) -> u32,
    down: Option<&dyn Fn(&OverviewBucket) -> u32>,
) -> Sums {
    let most = |count: &dyn Fn(&OverviewBucket) -> u32| {
        f64::from(series.buckets.iter().map(count).max().unwrap_or(0).max(1))
    };
    let failed = down.filter(|count| series.buckets.iter().any(|bucket| count(bucket) > 0));
    let high = most(&up);
    let low = failed.map_or(0.0, |count| most(count) * 1.15);
    let one = row.height() / (high + low);
    let zero = if failed.is_some() {
        row.y0 + high * one
    } else {
        row.y1
    };
    Sums {
        zero,
        up: steps(plot, series, zero, -one, &up),
        down: failed.map(|count| steps(plot, series, zero, one, count)),
    }
}

/// The steps of one count from the line `zero`, `one` pixels for each.
fn steps(
    plot: &Plot,
    series: &OverviewSeries,
    zero: f64,
    one: f64,
    count: &dyn Fn(&OverviewBucket) -> u32,
) -> Steps {
    let (mut line, mut ground) = (Path::default(), Path::default());
    let (mut partial, mut partial_ground) = (Path::default(), Path::default());
    let mut open = false;
    let last = series.buckets.len().saturating_sub(1);
    for (index, bucket) in series.buckets.iter().enumerate() {
        let value = count(bucket);
        // Downward only what failed is drawn; upward a zero is an answer.
        if empty_bucket(bucket) || (one > 0.0 && value == 0) {
            if open {
                line.down(zero);
                open = false;
            }
            continue;
        }
        let end = end_of(series, bucket.start);
        let (left, right) = (plot.x(bucket.start), plot.x(end));
        let y = zero + f64::from(value) * one;
        // The period under way is whole so far: it is dashed only when the app missed a
        // part of it.
        let whole = if index == last {
            end - bucket.start - 2 * MINUTE
        } else {
            series.bucket_ms - MINUTE / 2
        };
        if bucket.covered < whole {
            if open {
                line.down(zero);
                open = false;
            }
            partial.start(left, zero).down(y).across(right).down(zero);
            partial_ground
                .start(left, zero)
                .down(y)
                .across(right)
                .down(zero)
                .close();
            continue;
        }
        if !open {
            line.start(left, zero);
            open = true;
        }
        line.down(y).across(right);
        if value > 0 {
            ground
                .start(left, zero)
                .down(y)
                .across(right)
                .down(zero)
                .close();
        }
    }
    if open {
        line.down(zero);
    }
    Steps {
        line: line.into_text(),
        ground: ground.into_text(),
        partial: partial.into_text(),
        partial_ground: partial_ground.into_text(),
    }
}

/// The lane of a count that lasts: a line while it is zero, a step while it is not.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Level {
    /// The times it was counted.
    pub line: String,
    /// The steps over zero.
    pub steps: String,
    /// Their ground.
    pub ground: String,
}

/// The lane of `count`, in `row`; `None`: not known in that period.
pub fn level(
    plot: &Plot,
    row: Row,
    series: &OverviewSeries,
    count: impl Fn(&OverviewBucket) -> Option<u32>,
) -> Level {
    let most = series.buckets.iter().filter_map(&count).max().unwrap_or(0);
    let one = row.height() / (f64::from(most.max(2)) * 1.08);
    let (mut line, mut up, mut ground) = (Path::default(), Path::default(), Path::default());
    let mut open: Option<f64> = None;
    let close = |up: &mut Path, ground: &mut Path, open: &mut Option<f64>| {
        if let Some(left) = open.take() {
            up.down(row.y1);
            ground.down(row.y1).across(left).close();
        }
    };
    for bucket in &series.buckets {
        let Some(value) = count(bucket) else {
            close(&mut up, &mut ground, &mut open);
            continue;
        };
        let (left, right) = (plot.x(bucket.start), plot.x(end_of(series, bucket.start)));
        line.start(left, row.y1 - 0.5).across(right);
        if value == 0 {
            close(&mut up, &mut ground, &mut open);
            continue;
        }
        let y = row.y1 - f64::from(value) * one;
        for path in [&mut up, &mut ground] {
            if open.is_none() {
                path.start(left, row.y1);
            }
            path.down(y).across(right);
        }
        open.get_or_insert(left);
    }
    // The last step stays open at now: it goes on.
    if let Some(left) = open.take() {
        ground.down(row.y1).across(left).close();
    }
    Level {
        line: line.into_text(),
        steps: up.into_text(),
        ground: ground.into_text(),
    }
}

/// The width of the legend of a chart that starts at `plot`: it stops before the first
/// hole, which has its own words.
pub fn legend_width(plot: &Plot, gaps: &[Gap]) -> f64 {
    let hole = gaps
        .iter()
        .map(|gap| plot.x(gap.from))
        .find(|x| x - plot.x0 > 200.0);
    hole.unwrap_or(plot.x1) - plot.x0 - 12.0
}

/// The height of a line of the legend, with the space to the next one.
const LEGEND_LINE: f64 = 23.0;

/// What the legend covers in `width`, when it needs `whole` to stand on one line.
pub fn legend_words(plot: &Plot, width: f64, whole: f64) -> Words {
    let lines = (whole / width.max(1.0)).ceil().clamp(1.0, 3.0);
    Words {
        right: plot.x0 + whole.min(width),
        foot: plot.legend + lines * LEGEND_LINE + 5.0,
    }
}

#[cfg(test)]
mod tests {
    use kd_api::overview::OverviewRange;

    use super::*;
    use crate::state::WindowSize;

    const HOUR: i64 = 60 * MINUTE;
    /// 08:46 UTC of a day whose midnight is a multiple of a day.
    const NOW: i64 = 20_440 * 24 * HOUR + 8 * HOUR + 46 * MINUTE;

    fn deck() -> Deck {
        Deck::of(
            WindowSize {
                width: 1440.0,
                height: 900.0,
            },
            216.0,
        )
    }

    /// A day where `failing` Pods fail at the end of each hour; `None`: the app was closed.
    fn day(failing: &[Option<u32>]) -> OverviewSeries {
        let range = OverviewRange::Day;
        OverviewSeries {
            range,
            bucket_ms: range.bucket_ms(),
            at: NOW,
            buckets: range
                .bucket_starts(NOW)
                .into_iter()
                .zip(failing)
                .map(|(start, count)| OverviewBucket {
                    start,
                    covered: if count.is_some() {
                        HOUR.min(NOW - start)
                    } else {
                        0
                    },
                    pods: count.map(|count| PodCounts {
                        crash_loop_back_off: count,
                        running: 1_000,
                        ..PodCounts::default()
                    }),
                    ..OverviewBucket::default()
                })
                .collect(),
            collecting_since: Some(NOW - 30 * 24 * HOUR),
        }
    }

    const NO_WORDS: Words = Words {
        right: 0.0,
        foot: 0.0,
    };

    #[test]
    fn a_thread_stands_for_a_round_number_of_pods_and_leaves_room_to_the_next() {
        assert_eq!(threads_step(9.0), 1);
        assert_eq!(threads_step(5.0), 1);
        assert_eq!(threads_step(4.99), 2);
        // The approved picture: 185 Pods at 1440×900, and in the small window.
        assert_eq!(threads_step(0.92), 10);
        assert_eq!(threads_step(0.65), 10);
        assert_eq!(threads_step(0.1), 50);
        assert_eq!(threads_step(0.001), 200, "the last step has no limit");
        // On the chart: 312 Pods over 120 px, a thread for 10, 3.4 px apart at least.
        let series = day(&[Some(312); 24]);
        let plot = Plot::of(&deck(), &series, 4, true);
        let threads = Threads::of(&plot, &points(&series, None), NO_WORDS);
        assert_eq!(threads.per, 10);
        assert_eq!(threads.bands[0].ends.len(), 31);
        let apart = threads.y(0.0) - threads.y(f64::from(threads.per));
        assert!(apart >= 3.4, "{apart}");
        // Three Pods: three thick lines, one each.
        let few = day(&[Some(3); 24]);
        let threads = Threads::of(&plot, &points(&few, None), NO_WORDS);
        assert!(threads.lone && threads.per == 1);
        assert_eq!(threads.bands[0].ends.len(), 3);
        assert!(threads.bands[0].crest.is_empty());
        // Two more come: their lines are level, a Pod is never on its way.
        let mut counts = [Some(1); 24];
        counts[22] = Some(3);
        counts[23] = Some(3);
        let more = day(&counts);
        let threads = Threads::of(&plot, &points(&more, None), NO_WORDS);
        assert_eq!(threads.bands[0].ends.len(), 3);
        assert!(!threads.bands[0].threads.contains('L'), "{threads:?}");
    }

    #[test]
    fn the_rows_fill_the_deck_and_the_axis_ends_now() {
        let series = day(&[Some(5); 24]);
        // The foot of the curves, the step of the lanes and their height, in the windows of
        // the design.
        for (width, height, sidebar, base, pitch, lane) in [
            (1100.0, 700.0, 56.0, 142.0, 29.0, 19.1),
            (1100.0, 700.0, 216.0, 142.0, 29.0, 19.1),
            (1280.0, 800.0, 216.0, 147.0, 30.0, 19.8),
            (1440.0, 900.0, 216.0, 206.0, 39.0, 25.7),
            (1920.0, 1080.0, 216.0, 294.0, 52.0, 34.3),
            (2560.0, 1440.0, 216.0, 622.0, 56.0, 37.0),
        ] {
            let deck = Deck::of(WindowSize { width, height }, sidebar);
            let plot = Plot::of(&deck, &series, 4, true);
            assert_eq!(plot.x(series.at), plot.x1);
            assert_eq!(plot.x(series.buckets[0].start), plot.x0);
            assert_eq!(plot.height - plot.base(), AXIS, "{plot:?}");
            assert_eq!(plot.lead.y1, base, "{width}");
            assert_eq!(plot.lanes.len(), 4);
            assert_eq!(plot.lanes[1].y1 - plot.lanes[0].y1, pitch, "{width}");
            assert_eq!(round1(plot.lanes[0].height()), lane, "{width}");
            // The numbers of the causes stand between the curves and the first lane.
            let rail = plot.rail.expect("a cause");
            assert!(
                rail - 9.0 > plot.lead.y1 && rail + 9.0 < plot.lanes[0].y0,
                "{plot:?}"
            );
        }
        // A lane that is not drawn gives its height to the curves.
        let four = Plot::of(&deck(), &series, 4, true).lead.height();
        assert_eq!(
            Plot::of(&deck(), &series, 3, true).lead.height(),
            four + 39.0
        );
    }

    #[test]
    fn a_closed_app_is_a_hole_and_the_time_before_the_history_is_not() {
        let mut counts = [Some(50); 24];
        counts[10] = None;
        counts[11] = None;
        let mut series = day(&counts);
        let hole = Gap {
            from: series.buckets[10].start,
            to: series.buckets[12].start,
        };
        assert_eq!(gaps(&series), [hole]);
        let plot = Plot::of(&deck(), &series, 4, true);
        let threads = Threads::of(&plot, &points(&series, None), NO_WORDS);
        assert_eq!(
            threads.bands[0].crest.matches('M').count(),
            2,
            "the curve stops at the hole"
        );
        // Two of them had started before, one inside, one after.
        let starts = [0, hole.from - 1, hole.from + HOUR, hole.to + 1];
        let floor = threads.at_least(&plot, hole, &starts);
        assert_eq!(floor.matches('V').count(), 1, "{floor}");
        // The history starts in the hole: the hour before it says nothing.
        series.collecting_since = Some(series.buckets[11].start);
        assert_eq!(gaps(&series)[0].from, series.buckets[11].start);
        series.collecting_since = None;
        assert!(gaps(&series).is_empty());
    }

    #[test]
    fn the_last_point_is_the_count_of_this_second() {
        let series = day(&[Some(5); 24]);
        let now = PodCounts {
            crash_loop_back_off: 2,
            pending: 1,
            ..PodCounts::default()
        };
        let points = points(&series, Some(&now));
        assert_eq!(points[22].failing(), 5);
        let last = points[23];
        assert_eq!((last.failing(), last.total(), last.end), (2, 3, NOW));
    }

    #[test]
    fn the_numbers_of_the_causes_never_touch_and_the_first_keeps_its_place() {
        let series = day(&[Some(5); 24]);
        let plot = Plot::of(&deck(), &series, 4, true);
        let at = NOW - 160 * MINUTE;
        let starts = [
            (0, at),
            (1, at - 5 * MINUTE),
            (2, NOW - 1_200 * MINUTE),
            (3, NOW),
            (4, NOW - 10 * MINUTE),
            (5, NOW - 40 * 60 * MINUTE),
        ];
        let placed = causes(&plot, &starts);
        assert_eq!(placed.len(), 5, "one started before the day");
        for pair in placed.windows(2) {
            assert!(pair[1].place - pair[0].place >= CAUSE_STEP - 0.01);
        }
        let first = placed.iter().find(|cause| cause.index == 0).expect("first");
        assert_eq!(first.place, first.x);
        // Near now they do not leave the chart: the list of the problems is beside it, with
        // numbers of its own.
        let window = WindowSize {
            width: 1100.0,
            height: 700.0,
        };
        for deck in [deck(), Deck::of(window, 216.0)] {
            let plot = Plot::of(&deck, &series, 4, true);
            let late = |index| (index, NOW - (60 - 10 * index as i64) * MINUTE);
            let placed = causes(&plot, &[late(0), late(1), late(2), late(3), late(4)]);
            assert_eq!(placed.len(), 5);
            for cause in &placed {
                assert!(cause.place + 10.0 <= plot.width, "{cause:?}");
            }
            for pair in placed.windows(2) {
                assert!(pair[1].place - pair[0].place >= plot.step - 0.01);
            }
        }
    }

    /// The line of the first issue is where it started: its number stands on it, wherever that
    /// is, and those that have no room left beside it go to its other side.
    #[test]
    fn at_an_end_of_the_chart_the_number_of_the_first_issue_stays_on_its_line() {
        let series = day(&[Some(5); 24]);
        let window = WindowSize {
            width: 1100.0,
            height: 700.0,
        };
        for deck in [deck(), Deck::of(window, 216.0)] {
            let plot = Plot::of(&deck, &series, 4, true);
            let (first, last) = (plot.from + 45 * MINUTE, NOW - 2 * MINUTE);
            for start in [first, last] {
                let starts = [0, 1, 2, 3, 4].map(|index| (index, start + index as i64 * 10_000));
                let earlier = starts.map(|(index, at)| (index, at - index as i64 * 20_000));
                for starts in [starts, earlier] {
                    let placed = causes(&plot, &starts);
                    assert_eq!(placed.len(), 5);
                    let main = placed.iter().find(|cause| cause.index == 0).expect("first");
                    assert!((main.place - main.x).abs() < 0.01, "{placed:?}");
                    for pair in placed.windows(2) {
                        assert!(pair[1].place - pair[0].place >= plot.step - 0.01);
                    }
                    for cause in &placed {
                        assert!(cause.place >= plot.x0 && cause.place + 10.0 <= plot.width);
                    }
                }
            }
        }
    }

    /// The history is read each minute, a problem is found at any second.
    #[test]
    fn a_problem_found_since_the_last_reading_is_at_the_end_of_the_chart() {
        let plot = Plot::of(&deck(), &day(&[Some(5); 24]), 4, true);
        let starts = [
            (0, NOW + 30_000),
            (1, NOW - 10 * MINUTE),
            (2, plot.from - MINUTE),
        ];
        let placed = causes(&plot, &starts);
        assert_eq!(placed.len(), 2, "{placed:?}");
        let main = placed.iter().find(|cause| cause.index == 0);
        assert_eq!(main.expect("the first").x, plot.x1);
    }

    #[test]
    fn the_hours_are_round_where_the_user_is() {
        let series = day(&[Some(5); 24]);
        let plot = Plot::of(&deck(), &series, 4, true);
        let step = hour_step(&plot, false);
        assert_eq!(step, 180);
        // Half an hour east of UTC: the hours are round there, not here.
        let local = |at: i64| ((at / MINUTE + 30) % 1_440) as u16;
        let found = hours(&plot, step, local);
        assert!(found.len() > 4);
        assert!(found.iter().all(|at| local(*at) % 180 == 0));
        assert_eq!(ticks(324.0, 2.0), [200.0]);
        // The next step would be over the top.
        assert_eq!(ticks(430.0, 2.0), [200.0, 400.0]);
        assert_eq!(ticks(2.6, 2.0), [2.0]);
        assert_eq!(ticks(47.0, 4.0), [20.0, 40.0]);
    }

    #[test]
    fn a_lane_shows_what_failed_downward_and_a_hole_as_nothing() {
        let mut series = day(&[Some(5); 24]);
        for bucket in &mut series.buckets {
            bucket.syncs_succeeded = 40;
        }
        series.buckets[20].syncs_failed = 8;
        series.buckets[8].covered = 20 * MINUTE;
        series.buckets[9].covered = 0;
        let plot = Plot::of(&deck(), &series, 4, true);
        let row = plot.lanes[2];
        let failed = |bucket: &OverviewBucket| bucket.syncs_failed;
        let lane = sums(
            &plot,
            row,
            &series,
            |bucket| bucket.syncs_succeeded,
            Some(&failed),
        );
        assert!(lane.zero > row.y0 && lane.zero < row.y1);
        assert_eq!(
            lane.up.line.matches('M').count(),
            2,
            "on both sides of the hole"
        );
        assert_eq!(lane.up.partial.matches('M').count(), 1);
        assert_eq!(
            lane.down.expect("one failed").ground.matches('M').count(),
            1
        );
        // Nothing failed: one direction, from the foot.
        let up = sums(&plot, row, &series, |bucket| bucket.syncs_succeeded, None);
        assert_eq!((up.zero, up.down), (row.y1, None));

        let down = |at: usize| {
            move |bucket: &OverviewBucket| {
                Some(u32::from(bucket.start >= day(&[Some(5); 24]).buckets[at].start) * 3)
            }
        };
        let nodes = level(&plot, plot.lanes[3], &series, down(20));
        assert_eq!(nodes.steps.matches('M').count(), 1);
        assert!(!nodes.steps.ends_with(&format!("V{}", plot.lanes[3].y1)));
    }

    #[test]
    fn a_calm_day_draws_what_runs_and_the_trouble_it_had() {
        let mut series = day(&[Some(0); 24]);
        if let Some(pods) = series.buckets[12].pods.as_mut() {
            pods.crash_loop_back_off = 3;
        }
        let plot = Plot::of(&deck(), &series, 4, false);
        let flow = Flow::of(&plot, &points(&series, None), NO_WORDS);
        assert_eq!(flow.threads.len(), flow.ends.len());
        assert!((flow.y(0.0) - flow.y(f64::from(flow.per))) >= 2.9);
        assert_eq!(flow.trouble.len(), 1);
        assert_eq!((flow.trouble[0].pods, flow.trouble[0].failing), (3, true));
    }

    #[test]
    fn what_ended_is_what_the_chart_shows_and_what_was_counted() {
        // Two runs, one cut by a hole, and one that still goes on.
        let mut counts = [Some(0); 24];
        counts[3] = Some(2);
        counts[4] = Some(5);
        counts[8] = Some(1);
        counts[9] = None;
        counts[10] = Some(4);
        counts[22] = Some(7);
        counts[23] = Some(7);
        let mut series = day(&counts);
        // Nothing failed there: one Pod waited.
        if let Some(pods) = series.buckets[15].pods.as_mut() {
            pods.pending = 1;
        }
        let points = points(&series, None);
        let start = |at: usize| series.buckets[at].start;
        let run = |from: usize, to: usize, pods, failing| Ended {
            from: start(from),
            to: start(to),
            pods,
            failing,
        };
        let expected = [
            run(3, 5, 5, true),
            run(8, 9, 1, true),
            run(10, 11, 4, true),
            run(15, 16, 1, false),
        ];
        assert_eq!(ended(&points), expected);
        let plot = Plot::of(&deck(), &series, 4, false);
        let flow = Flow::of(&plot, &points, NO_WORDS);
        assert_eq!(flow.trouble.len(), expected.len() + 1, "and the one of now");
        assert!(ended(&self::points(&day(&[Some(0); 24]), None)).is_empty());
        assert!(ended(&[]).is_empty());
    }

    #[test]
    fn the_legend_stops_before_the_hole_and_the_curves_stay_under_it() {
        let mut counts = [Some(5); 24];
        counts[16] = None;
        let series = day(&counts);
        let plot = Plot::of(&deck(), &series, 4, true);
        let width = legend_width(&plot, &gaps(&series));
        assert_eq!(plot.x0 + width + 12.0, plot.x(series.buckets[16].start));
        let one = legend_words(&plot, width, width - 10.0);
        let two = legend_words(&plot, width, width + 10.0);
        assert!(one.right < two.right && one.foot < two.foot);
        assert_eq!(legend_width(&plot, &[]), plot.x1 - plot.x0 - 12.0);
    }
}
