//! The incident report: one problem as Markdown, to paste in a chat, a ticket or a
//! post-mortem (rules Y1 to Y9 of `docs/behaviour.md`), and its texts.
//!
//! Whoever asks for a report says what each part holds, as [`Section`]s of [`Block`]s;
//! [`Catalog::write_incident`] is the only thing that turns them into Markdown.
//!
//! Safety rules, beside those of [`crate::chain_copy`] (the escaping is the same):
//! - every string of a section goes through the function that hides what looks like a secret
//!   ([`Hide`]) **before** it is escaped or cut. This is not a habit but a type: the functions
//!   that write Markdown only take a [`Clean`], and only a [`Cleaner`] makes one;
//! - a message of the cluster ([`Words::Said`]) is plain text when Markdown would leave it as
//!   it is, and a code span otherwise: it can make no link, no mention and no heading;
//! - a log and a raw message go in a fenced block longer than any run of backticks in it;
//! - the notes of the user are the only text that is written as it is: they typed it, and they
//!   read it in the report.

use kd_api::UnixMillis;

use crate::chain_copy::{BREAK, guarded, push_fenced};
use crate::{Catalog, CopyChain, CopyLine, CopyNode, CopyPart, CopyText, format};

/// The keys, each with its English text.
pub mod keys {
    /// "Incident report".
    pub const TITLE: &str = "incident.title";
    /// "Incident report…".
    pub const ACTION: &str = "incident.action";
    /// "Your notes, at the top of the report: what was done, who was told… They are kept only while this window is open.".
    pub const NOTES: &str = "incident.notes";
    /// "Your notes".
    pub const NOTES_LABEL: &str = "incident.notes_label";
    /// "Text of the report".
    pub const PREVIEW: &str = "incident.preview";
    /// "Length of the report".
    pub const LENGTH: &str = "incident.length";
    /// "Short".
    pub const SHORT: &str = "incident.short";
    /// "Full".
    pub const FULL: &str = "incident.full";
    /// "Parts of the report".
    pub const PARTS: &str = "incident.parts";
    /// "Summary".
    pub const PART_SUMMARY: &str = "incident.part.summary";
    /// "Why".
    pub const PART_WHY: &str = "incident.part.why";
    /// "Events".
    pub const PART_EVENTS: &str = "incident.part.events";
    /// "Logs".
    pub const PART_LOGS: &str = "incident.part.logs";
    /// "CPU and memory".
    pub const PART_USAGE: &str = "incident.part.usage";
    /// "What the app did not see".
    pub const PART_UNSEEN: &str = "incident.part.unseen";
    /// "{count} values looked like secrets: they are hidden." (counted).
    pub const HIDDEN: &str = "incident.hidden";
    /// "No value was hidden.".
    pub const HIDDEN_NONE: &str = "incident.hidden_none";
    /// "Hiding is no guarantee: read the text before you paste it.".
    pub const NO_GUARANTEE: &str = "incident.no_guarantee";
    /// "It holds the names of the context, the namespaces and the objects. The app puts no Secret value, no server address and no account of yours in it. Nothing is sent.".
    pub const HOLDS: &str = "incident.holds";
    /// "{count} characters" (counted).
    pub const CHARS: &str = "incident.chars";
    /// "{count} lines" (counted).
    pub const LINES: &str = "incident.lines";
    /// "Save as .md".
    pub const SAVE: &str = "incident.save";
    /// "Could not save the report: {reason}".
    pub const SAVE_FAILED: &str = "incident.save_failed";
    /// "Ongoing".
    pub const ONGOING: &str = "incident.ongoing";
    /// "from {from} to {to}".
    pub const FROM_TO: &str = "incident.from_to";
    /// "Context {context}".
    pub const CONTEXT: &str = "incident.context";
    /// "namespace {namespace}".
    pub const NAMESPACE: &str = "incident.namespace";
    /// "times in {zone}".
    pub const ZONE: &str = "incident.zone";
    /// "{before}, then {after}".
    pub const ZONE_CHANGE: &str = "incident.zone_change";
    /// "State".
    pub const STATE: &str = "incident.state";
    /// "Objects".
    pub const OBJECTS: &str = "incident.objects";
    /// "state, duration, cause, objects".
    pub const SUMMARY_LINE: &str = "incident.summary_line";
    /// "Container {container}".
    pub const CONTAINER: &str = "incident.container";
    /// "{count} restarts" (counted).
    pub const RESTARTS: &str = "incident.restarts";
    /// "last stop {reason} (code {code}) at {time}".
    pub const LAST_END: &str = "incident.last_end";
    /// "last stop {reason} (code {code})".
    pub const LAST_END_UNDATED: &str = "incident.last_end_undated";
    /// "{count} steps" (counted).
    pub const STEPS: &str = "incident.steps";
    /// "The chain of causes was not read".
    pub const WHY_UNREAD: &str = "incident.why_unread";
    /// "{count} changes" (counted).
    pub const CHANGES: &str = "incident.changes";
    /// "no change seen".
    pub const CHANGES_NONE: &str = "incident.changes_none";
    /// "The changes were not read yet".
    pub const CHANGES_UNREAD: &str = "incident.changes_unread";
    /// "{count} warnings" (counted).
    pub const EVENTS: &str = "incident.events";
    /// "The cluster holds no warning about these objects".
    pub const EVENTS_NONE: &str = "incident.events_none";
    /// "The events were not read yet".
    pub const EVENTS_UNREAD: &str = "incident.events_unread";
    /// "and {count} others" (counted).
    pub const OTHERS: &str = "incident.others";
    /// "{shown} of {total}".
    pub const SOME: &str = "incident.some";
    /// "none".
    pub const NONE: &str = "incident.none";
    /// "being read…".
    pub const READING: &str = "incident.reading";
    /// "not read".
    pub const NOT_READ: &str = "incident.not_read";
    /// "{container} in {pod}".
    pub const LOG_OF: &str = "incident.log_of";
    /// "previous run".
    pub const PREVIOUS_RUN: &str = "incident.previous_run";
    /// "current run".
    pub const CURRENT_RUN: &str = "incident.current_run";
    /// "last {count} lines of {total} read" (counted).
    pub const LAST_LINES: &str = "incident.last_lines";
    /// "{count} lines of {total}" (counted).
    pub const SOME_LINES: &str = "incident.some_lines";
    /// "… {count} more lines" (counted).
    pub const MORE_LINES: &str = "incident.more_lines";
    /// "None: the container {container} did not start".
    pub const LOG_NOT_STARTED: &str = "incident.log_not_started";
    /// "None: the container {container} did not start ({reason})".
    pub const LOG_NOT_STARTED_REASON: &str = "incident.log_not_started_reason";
    /// "the container did not start".
    pub const NOT_STARTED: &str = "incident.not_started";
    /// "None: no container of this problem fails".
    pub const LOG_NO_CONTAINER: &str = "incident.log_no_container";
    /// "no failing container".
    pub const NO_CONTAINER: &str = "incident.no_container";
    /// "Could not be read: {reason}".
    pub const LOG_FAILED: &str = "incident.log_failed";
    /// "The logs were not read yet".
    pub const LOG_READING: &str = "incident.log_reading";
    /// "The container {container} wrote nothing".
    pub const LOG_EMPTY: &str = "incident.log_empty";
    /// "{value} at {time}".
    pub const AT: &str = "incident.at";
    /// "{value} at {time} (highest)".
    pub const HIGHEST_AT: &str = "incident.highest_at";
    /// "limit {value}".
    pub const LIMIT: &str = "incident.limit";
    /// "{count} readings" (counted).
    pub const READINGS: &str = "incident.readings";
    /// "Nothing measured: the container did not start".
    pub const USAGE_NOT_STARTED: &str = "incident.usage_not_started";
    /// "Nothing to measure: no container of this problem fails".
    pub const USAGE_NO_CONTAINER: &str = "incident.usage_no_container";
    /// "Nothing was measured for this Pod in this period".
    pub const USAGE_NONE: &str = "incident.usage_none";
    /// "The readings were not there yet".
    pub const USAGE_UNREAD: &str = "incident.usage_unread";
    /// "nothing measured".
    pub const NOTHING_MEASURED: &str = "incident.nothing_measured";
    /// "{count} points" (counted).
    pub const POINTS: &str = "incident.points";
    /// "nothing is missing".
    pub const NOTHING_MISSING: &str = "incident.nothing_missing";
    /// "Report by Kubetaro, {time}.".
    pub const FOOTER: &str = "incident.footer";
    /// "{count} hidden values: {mark}." (counted).
    pub const FOOTER_HIDDEN: &str = "incident.footer_hidden";
}

/// Every key of [`keys`].
pub const ALL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::ACTION,
    keys::NOTES,
    keys::NOTES_LABEL,
    keys::PREVIEW,
    keys::LENGTH,
    keys::SHORT,
    keys::FULL,
    keys::PARTS,
    keys::PART_SUMMARY,
    keys::PART_WHY,
    keys::PART_EVENTS,
    keys::PART_LOGS,
    keys::PART_USAGE,
    keys::PART_UNSEEN,
    keys::HIDDEN,
    keys::HIDDEN_NONE,
    keys::NO_GUARANTEE,
    keys::HOLDS,
    keys::CHARS,
    keys::LINES,
    keys::SAVE,
    keys::SAVE_FAILED,
    keys::ONGOING,
    keys::FROM_TO,
    keys::CONTEXT,
    keys::NAMESPACE,
    keys::ZONE,
    keys::ZONE_CHANGE,
    keys::STATE,
    keys::OBJECTS,
    keys::SUMMARY_LINE,
    keys::CONTAINER,
    keys::RESTARTS,
    keys::LAST_END,
    keys::LAST_END_UNDATED,
    keys::STEPS,
    keys::WHY_UNREAD,
    keys::CHANGES,
    keys::CHANGES_NONE,
    keys::CHANGES_UNREAD,
    keys::EVENTS,
    keys::EVENTS_NONE,
    keys::EVENTS_UNREAD,
    keys::OTHERS,
    keys::SOME,
    keys::NONE,
    keys::READING,
    keys::NOT_READ,
    keys::LOG_OF,
    keys::PREVIOUS_RUN,
    keys::CURRENT_RUN,
    keys::LAST_LINES,
    keys::SOME_LINES,
    keys::MORE_LINES,
    keys::LOG_NOT_STARTED,
    keys::LOG_NOT_STARTED_REASON,
    keys::NOT_STARTED,
    keys::LOG_NO_CONTAINER,
    keys::NO_CONTAINER,
    keys::LOG_FAILED,
    keys::LOG_READING,
    keys::LOG_EMPTY,
    keys::AT,
    keys::HIGHEST_AT,
    keys::LIMIT,
    keys::READINGS,
    keys::USAGE_NOT_STARTED,
    keys::USAGE_NO_CONTAINER,
    keys::USAGE_NONE,
    keys::USAGE_UNREAD,
    keys::NOTHING_MEASURED,
    keys::POINTS,
    keys::NOTHING_MISSING,
    keys::FOOTER,
    keys::FOOTER_HIDDEN,
];

// ---------------------------------------------------------------- what a report is made of

/// Some words of a line. Every one of them is cleaned before it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Words {
    /// Words of the app.
    Text(String),
    /// Words of the app, in bold.
    Strong(String),
    /// A name, a reason, an amount: in a code span.
    Value(String),
    /// A sentence the cluster wrote: as it is, or in a code span when Markdown would change
    /// it. A long one is cut.
    Said(String),
}

/// A line of the report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line(pub Vec<Words>);

impl Line {
    /// A line of words of the app.
    pub fn text(text: impl Into<String>) -> Line {
        Line(vec![Words::Text(text.into())])
    }

    /// Adds `words`.
    pub fn push(&mut self, words: Words) {
        self.0.push(words);
    }

    /// Adds words of the app.
    pub fn push_text(&mut self, text: impl Into<String>) {
        self.push(Words::Text(text.into()));
    }

    /// Adds a value.
    pub fn push_value(&mut self, value: impl Into<String>) {
        self.push(Words::Value(value.into()));
    }

    /// Adds the words of `other`.
    pub fn append(&mut self, other: Line) {
        self.0.extend(other.0);
    }

    /// The lines of `parts` one after the other, " · " between two.
    pub fn joined(parts: impl IntoIterator<Item = Line>) -> Line {
        let mut line = Line::default();
        for part in parts {
            if !line.0.is_empty() {
                line.push_text(" · ");
            }
            line.append(part);
        }
        line
    }
}

impl From<CopyText> for Line {
    fn from(copy: CopyText) -> Line {
        let words = copy.0.into_iter().map(|part| match part {
            CopyPart::Text(text) => Words::Text(text),
            CopyPart::Code(value) => Words::Value(value),
        });
        Line(words.collect())
    }
}

/// A line of a log, and the values that were hidden in it before it came here.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LogText {
    /// The line, its time in front.
    pub text: String,
    /// The values hidden in it already.
    pub hidden: u32,
}

/// A piece of a part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// Lines, one under the other.
    Lines(Vec<Line>),
    /// A list.
    Items(Vec<Line>),
    /// A "Why?": its steps numbered, the cause first.
    Chain(Box<CopyChain>),
    /// The lines of a log.
    Log(Vec<LogText>),
}

/// One part of the report. Without a block, nothing is written, not even its title.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Section {
    /// Its title; `None` for the summary, under the title of the report.
    pub title: Option<String>,
    /// What it says.
    pub blocks: Vec<Block>,
}

/// How long the report is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Length {
    /// Read on a phone, in a chat.
    #[default]
    Short,
    /// Everything the app has, to keep with a ticket.
    Full,
}

impl Length {
    /// The longest line of a log or sentence of the cluster, in characters.
    fn chars(self) -> usize {
        match self {
            Length::Short => 240,
            Length::Full => 1_000,
        }
    }

    /// The most lines of a raw message.
    fn raw_lines(self) -> usize {
        match self {
            Length::Short => 6,
            Length::Full => 40,
        }
    }
}

/// What a report is written from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// The sentence of the problem.
    pub title: String,
    /// What the user typed.
    pub notes: String,
    /// The parts, in order.
    pub sections: Vec<Section>,
    /// How long it is.
    pub length: Length,
    /// The instant it shows.
    pub at: UnixMillis,
}

/// A report, written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Written {
    /// Its Markdown.
    pub text: String,
    /// The values hidden in it.
    pub hidden: u32,
}

// ---------------------------------------------------------------- what may be written

/// What hides the secrets: a text without what looks like one, and how many values went.
/// Running it on its own answer hides nothing more.
pub type Hide<'a> = &'a dyn Fn(&str) -> (String, u32);

/// The place where [`Clean`] is out of reach: nothing outside can make one from a string.
mod clean {
    use super::Hide;
    use crate::chain_copy::{code_span, escape_text};

    /// What a hidden value is replaced with starts so (`[REDACTED]`, `[REDACTED PEM BLOCK]`).
    const MARK: &str = "[REDACTED";

    /// A text that went through the function that hides the secrets.
    pub(super) struct Clean(String);

    /// Makes the [`Clean`] texts of a report and counts what it hides.
    pub(super) struct Cleaner<'a> {
        hide: Hide<'a>,
        hidden: u32,
    }

    impl<'a> Cleaner<'a> {
        pub(super) fn new(hide: Hide<'a>) -> Cleaner<'a> {
            Cleaner { hide, hidden: 0 }
        }

        /// `text` without what looks like a secret.
        pub(super) fn clean(&mut self, text: &str) -> Clean {
            let (text, hidden) = (self.hide)(text);
            self.hidden = self.hidden.saturating_add(hidden);
            Clean(text)
        }

        /// How many secrets `text` holds, without counting them.
        pub(super) fn holds(&self, text: &str) -> u32 {
            (self.hide)(text).1
        }

        /// Counts values hidden before the text came here.
        pub(super) fn count(&mut self, hidden: u32) {
            self.hidden = self.hidden.saturating_add(hidden);
        }

        pub(super) fn hidden(&self) -> u32 {
            self.hidden
        }
    }

    impl Clean {
        /// The Markdown of the text outside code, on one line: escaped, each mark of a hidden
        /// value in a code span.
        pub(super) fn text(&self) -> String {
            let mut markdown = String::new();
            let mut rest = self.0.as_str();
            while let Some(at) = rest.find(MARK) {
                let end = rest[at..].find(']').map_or(rest.len(), |end| at + end + 1);
                markdown.push_str(&escape_text(&rest[..at]));
                markdown.push_str(&code_span(&rest[at..end]));
                rest = &rest[end..];
            }
            markdown.push_str(&escape_text(rest));
            markdown
        }

        /// The Markdown of the text in a code span.
        pub(super) fn value(&self) -> String {
            code_span(&self.0)
        }

        /// The Markdown of a sentence of the cluster, on one line of at most `chars`
        /// characters.
        pub(super) fn said(&self, chars: usize) -> String {
            let words: Vec<&str> = self.0.split_whitespace().collect();
            let line = Clean(cut(&words.join(" "), chars));
            if line.is_plain() {
                line.text()
            } else {
                line.value()
            }
        }

        /// The lines of the text, for a fenced block, each of at most `chars` characters.
        pub(super) fn lines(&self, chars: usize) -> Vec<Clean> {
            let lines = self.0.trim_end().lines();
            lines.map(|line| Clean(cut(line, chars))).collect()
        }

        /// The text as it is, for a fenced block only.
        pub(super) fn raw(&self) -> &str {
            &self.0
        }

        /// Whether Markdown, and what a chat or a forge adds to it (links, mentions, emoji),
        /// leaves the text as it is. The marks of the hidden values do not count.
        fn is_plain(&self) -> bool {
            let text = self.0.replace(MARK, "").replace(']', "");
            let marks = self.0.matches(MARK).count() == self.0.matches(']').count();
            let emoji = text.split(':').skip(1).any(|word| {
                !word.is_empty()
                    && word
                        .chars()
                        .all(|letter| letter.is_ascii_alphanumeric() || letter == '-')
            }) && text.matches(':').count() > 1;
            marks
                && escape_text(&text) == text
                && !text.contains('@')
                && !text.contains("://")
                && !text.contains("www.")
                && !emoji
        }
    }

    /// The first `chars` characters of `text`, with an ellipsis when there are more.
    fn cut(text: &str, chars: usize) -> String {
        match text.char_indices().nth(chars) {
            Some((end, _)) => format!("{}…", text[..end].trim_end()),
            None => text.to_string(),
        }
    }
}

use clean::{Clean, Cleaner};

/// A report being written.
struct Page<'a> {
    catalog: &'a Catalog,
    cleaner: Cleaner<'a>,
    length: Length,
}

impl Page<'_> {
    /// The Markdown of a line.
    fn line(&mut self, line: &Line) -> String {
        line.0
            .iter()
            .map(|words| match words {
                Words::Text(text) => self.cleaner.clean(text).text(),
                Words::Strong(text) => format!("**{}**", self.cleaner.clean(text).text()),
                Words::Value(value) => self.cleaner.clean(value).value(),
                Words::Said(said) => self.cleaner.clean(said).said(self.length.chars()),
            })
            .collect()
    }

    /// The Markdown of a line that may have cut a message of the cluster in two
    /// ([`CopyText`]): when the whole hides more than its pieces, it is written whole.
    fn sentence(&mut self, copy: &CopyText) -> String {
        let whole: String = copy
            .0
            .iter()
            .map(|part| match part {
                CopyPart::Text(text) | CopyPart::Code(text) => text.as_str(),
            })
            .collect();
        let line = Line::from(copy.clone());
        let pieces: u32 = line
            .0
            .iter()
            .map(|words| match words {
                Words::Text(text)
                | Words::Strong(text)
                | Words::Value(text)
                | Words::Said(text) => self.cleaner.holds(text),
            })
            .sum();
        if self.cleaner.holds(&whole) > pieces {
            return self.line(&Line(vec![Words::Said(whole)]));
        }
        self.line(&line)
    }

    /// The Markdown of a section.
    fn section(&mut self, section: &Section) -> Option<String> {
        let mut text = String::new();
        let mut before: Option<&Block> = None;
        for block in &section.blocks {
            let markdown = self.block(block);
            if markdown.is_empty() {
                continue;
            }
            match (before, block) {
                (None, _) => {}
                // Under a title, a list and a fenced block follow their paragraph at once.
                (Some(Block::Lines(_)), Block::Items(_) | Block::Log(_))
                    if section.title.is_some() =>
                {
                    text.push('\n');
                }
                _ => text.push_str("\n\n"),
            }
            text.push_str(&markdown);
            before = Some(block);
        }
        if text.is_empty() {
            return None;
        }
        Some(match &section.title {
            Some(title) => {
                let title = self.cleaner.clean(title).text();
                format!("### {title}\n{text}")
            }
            None => text,
        })
    }

    /// The Markdown of a block.
    fn block(&mut self, block: &Block) -> String {
        match block {
            Block::Lines(lines) => {
                let lines = lines.iter().map(|line| guarded(&self.line(line)));
                lines.collect::<Vec<_>>().join(BREAK)
            }
            Block::Items(items) => {
                let items = items
                    .iter()
                    .map(|item| format!("- {}", guarded(&self.line(item))));
                items.collect::<Vec<_>>().join("\n")
            }
            Block::Chain(chain) => self.chain(chain),
            Block::Log(lines) => {
                let mut kept = Vec::new();
                for line in lines {
                    self.cleaner.count(line.hidden);
                    kept.extend(self.cleaner.clean(&line.text).lines(self.length.chars()));
                }
                if kept.is_empty() {
                    return String::new();
                }
                fenced(&kept, "")
            }
        }
    }

    /// The steps of a chain, the cause first; what stands between two steps goes to the one
    /// that follows. The labels of the edges and the codes are left out; the lists ("Other
    /// leads") are in the full report only.
    fn chain(&mut self, chain: &CopyChain) -> String {
        let mut blocks: Vec<String> = Vec::new();
        let mut steps: Vec<String> = Vec::new();
        let mut notes: Vec<CopyText> = Vec::new();
        for line in &chain.lines {
            match line {
                CopyLine::Edge { .. } => {}
                CopyLine::Note(note) => notes.push(note.clone()),
                CopyLine::Node(node) => {
                    let number = steps.len() + 1;
                    steps.push(self.step(node, std::mem::take(&mut notes), number));
                }
            }
        }
        if !steps.is_empty() {
            blocks.push(steps.join("\n"));
        }
        let after: Vec<String> = notes
            .iter()
            .map(|note| guarded(&self.sentence(note)))
            .collect();
        if !after.is_empty() {
            blocks.push(after.join(BREAK));
        }
        if self.length == Length::Full {
            for list in &chain.lists {
                let mut text = guarded(&self.sentence(&list.title));
                for item in &list.items {
                    text.push_str("\n- ");
                    text.push_str(&guarded(&self.sentence(item)));
                }
                blocks.push(text);
            }
        }
        blocks.join("\n\n")
    }

    /// One step, numbered.
    fn step(&mut self, node: &CopyNode, notes: Vec<CopyText>, number: usize) -> String {
        let marker = format!("{number}. ");
        let indent = " ".repeat(marker.len());
        let mut parts = vec![guarded(&self.sentence(&node.header))];
        parts.extend(notes.iter().map(|note| self.sentence(note)));
        let mut text = format!("{marker}{}", parts.join(" · "));
        let sentence = self.sentence(&node.sentence);
        if !sentence.trim().is_empty() {
            text.push_str(BREAK);
            text.push_str(&indent);
            text.push_str(&guarded(&sentence));
        }
        if let Some(raw) = &node.raw {
            let mut lines = self.cleaner.clean(&raw.head).lines(self.length.chars());
            let mut message = self.cleaner.clean(&raw.message).lines(self.length.chars());
            let left = message.len().saturating_sub(self.length.raw_lines());
            message.truncate(self.length.raw_lines());
            lines.append(&mut message);
            if left > 0 {
                let more = self.catalog.text_count(keys::MORE_LINES, left as u64, &[]);
                lines.push(self.cleaner.clean(&more));
            }
            text.push('\n');
            text.push_str(&fenced(&lines, &indent));
        }
        text
    }
}

/// `lines` in a fenced block.
fn fenced(lines: &[Clean], indent: &str) -> String {
    let lines: Vec<&str> = lines.iter().map(Clean::raw).collect();
    let mut text = String::new();
    push_fenced(&mut text, indent, &lines);
    text
}

impl Catalog {
    /// The Markdown of `report`, in the language of the catalog. `hide` hides what looks like
    /// a secret in every text but the notes of the user.
    pub fn write_incident(&self, report: &Report, hide: Hide<'_>) -> Written {
        let mut page = Page {
            catalog: self,
            cleaner: Cleaner::new(hide),
            length: report.length,
        };
        let title = Words::Said(report.title.clone());
        let mut blocks = vec![format!("## {}", page.line(&Line(vec![title])))];
        let notes = report.notes.trim();
        if !notes.is_empty() {
            blocks.push(notes.to_string());
        }
        for section in &report.sections {
            blocks.extend(page.section(section));
        }
        let hidden = page.cleaner.hidden();
        blocks.push(self.incident_footer(report.at, hidden));
        Written {
            text: format!("{}\n", blocks.join("\n\n")),
            hidden,
        }
    }

    /// "Report by Kubetaro, 2026-11-13 21:47 UTC+1. 1 hidden value: `[REDACTED]`."
    fn incident_footer(&self, at: UnixMillis, hidden: u32) -> String {
        let time = format!("{} {}", self.incident_time(at), self.utc_offset(at));
        let mut footer = self.text_with(keys::FOOTER, &[("time", &time)]);
        if hidden > 0 {
            footer.push(' ');
            footer.push_str(&self.text_count(
                keys::FOOTER_HIDDEN,
                u64::from(hidden),
                &[("mark", "`[REDACTED]`")],
            ));
        }
        footer
    }

    /// "2026-11-13 18:59": a time of the report, with its whole date.
    pub fn incident_time(&self, at: UnixMillis) -> String {
        format::iso_date_time(at, &self.time_zone)
    }

    /// "UTC+1": the zone of the times of the app at the time `at`.
    pub fn utc_offset(&self, at: UnixMillis) -> String {
        format::utc_offset(at, &self.time_zone)
    }
}

#[cfg(test)]
mod tests;
