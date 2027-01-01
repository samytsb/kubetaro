//! "Copier la chaîne": the chain as Markdown text and as JSON, to paste in a ticket, a
//! Slack thread or a GitHub issue.
//!
//! The Markdown says what the panel says, with the same catalog phrases and in the same
//! order: the title, the context, the verdict and the live indicator, then the main
//! track with the cause first and the starting point last (one numbered item per node,
//! the edge label and the sibling group between two nodes), then "Autres pistes (n)".
//! The proposed fixes are left out, as in the panel.
//!
//! Safety rules:
//! - every cluster string goes through [`display_safe`] first (C0 and C1 controls, bidi
//!   controls);
//! - text outside code is Markdown-escaped (`escape_text`) and kept on one line, and
//!   a line never starts with a block marker (`guarded`: list item, setext underline,
//!   indented code);
//! - object names, keys and the other parameter values of a sentence go in inline code
//!   spans, raw messages in fenced blocks; each is delimited by a backtick run longer
//!   than any run inside it, so that its content cannot close it. A raw message is
//!   never written outside a fenced block;
//! - no Secret value: the document never holds one, and the witness leak test of kd-core
//!   (`tests/engine/e2e_leak.rs`) checks the copied Markdown and JSON.
//!
//! The JSON ([`chain_json`]) is the document itself, with its `schema_version`
//! ([`kd_api::chain::CHAIN_SCHEMA_VERSION`]), every string cleaned with
//! [`display_safe`].

use kd_api::chain::{ChainDocument, ChainEdge, ChainNode, NodeRole, SiblingGroup};
use kd_api::codes::param;
use kd_api::text::display_safe;
use kd_api::{Code, Params, UnixMillis};
use serde_json::Value;

use crate::chain_look::{NodeTag, node_tags};
use crate::{Catalog, keys, node_kind_name, node_params};

/// A hard line break (CommonMark: two spaces before the newline). Invisible where a
/// newline already breaks the line (Slack, GitHub comments).
pub(crate) const BREAK: &str = "  \n";

/// The arrow of an edge whose lower node references the upper one (a Pod reads a
/// Secret), as the panel draws it.
const ARROW_UP: &str = "↑";

/// The arrow of an edge whose upper node references the lower one (an ExternalSecret
/// writes its Secret).
const ARROW_DOWN: &str = "↓";

/// Opens a marker that stands for a parameter value inside a rendered catalog sentence
/// (a private use character: never in a catalog template).
const MARK_OPEN: char = '\u{E000}';

/// Closes a marker opened by [`MARK_OPEN`].
const MARK_CLOSE: char = '\u{E001}';

/// One piece of a line of copied text: text, escaped for Markdown when written, or a
/// value (an object name, a key, a code) written in an inline code span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyPart {
    /// Text outside code (`escape_text` when written).
    Text(String),
    /// A value in an inline code span (`code_span` when written).
    Code(String),
}

/// One line of copied text: its parts, in order. Every part is cleaned with
/// [`display_safe`] when written, so cluster text can go in as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CopyText(pub Vec<CopyPart>);

impl CopyText {
    /// A line of plain text.
    pub fn text(text: impl Into<String>) -> CopyText {
        CopyText(vec![CopyPart::Text(text.into())])
    }

    /// Adds plain text.
    pub fn push_text(&mut self, text: impl Into<String>) {
        self.0.push(CopyPart::Text(text.into()));
    }

    /// Adds a value in a code span.
    pub fn push_code(&mut self, value: impl Into<String>) {
        self.0.push(CopyPart::Code(value.into()));
    }

    /// Adds the parts of `other`.
    pub fn append(&mut self, other: CopyText) {
        self.0.extend(other.0);
    }

    /// The parts joined with `separator` (plain text) between two of them.
    pub fn joined(parts: Vec<CopyText>, separator: &str) -> CopyText {
        let mut line = CopyText::default();
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                line.push_text(separator);
            }
            line.append(part);
        }
        line
    }

    /// The Markdown of the line: text escaped, values in code spans.
    fn markdown(&self) -> String {
        self.0
            .iter()
            .map(|part| match part {
                CopyPart::Text(text) => escape_text(text),
                CopyPart::Code(value) => code_span(value),
            })
            .collect()
    }
}

/// A raw message of a node: its head line and the message, written in a fenced block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyRaw {
    /// The head line (condition reason or state, and its time).
    pub head: String,
    /// The message.
    pub message: String,
}

/// One node of a copied chain, numbered when written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyNode {
    /// Kind, `ns/name`, tags, state.
    pub header: CopyText,
    /// The sentence.
    pub sentence: CopyText,
    /// The stable codes (reason, rule), when the node has some.
    pub codes: Option<CopyText>,
    /// The raw message, in a fenced block.
    pub raw: Option<CopyRaw>,
}

/// One line of the trace of a copied chain, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyLine {
    /// The label of the edge between two nodes, after its arrow.
    Edge {
        /// The arrow points up (the lower node references the upper one).
        upward: bool,
        /// The label.
        label: CopyText,
    },
    /// A line between two nodes (a sibling group: "3 Pods · 3 CreateContainerConfigError").
    Note(CopyText),
    /// A node.
    Node(CopyNode),
}

/// A titled list after the trace ("Autres pistes (n)", "Where it comes from").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyList {
    /// The title line.
    pub title: CopyText,
    /// One item per line.
    pub items: Vec<CopyText>,
}

/// A chain as the copy writes it ([`write_markdown`]): every "Why?" of the app (the
/// chain of the core, the Argo CD and cert-manager adapters of the UI) fills one, so
/// that one writer and one set of safety rules make every copied chain.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CopyChain {
    /// The title (after `### `).
    pub heading: CopyText,
    /// The lines under the title (context, verdict, live indicator), one per line.
    pub summary: Vec<CopyText>,
    /// The trace, cause first.
    pub lines: Vec<CopyLine>,
    /// The lists after the trace.
    pub lists: Vec<CopyList>,
}

/// The Markdown of a chain, following the safety rules of this module: the title, the
/// summary lines, the trace (one numbered item per node, the edge and the notes between
/// two nodes, raw messages in fenced blocks), then the lists.
pub fn write_markdown(chain: &CopyChain) -> String {
    let mut blocks = vec![format!("### {}", chain.heading.markdown())];
    let summary: Vec<String> = chain
        .summary
        .iter()
        .map(|line| guarded(&line.markdown()))
        .collect();
    // A quiet "Why?" (an adapter) may have no line under its title.
    if !summary.is_empty() {
        blocks.push(summary.join(BREAK));
    }
    let mut number = 0;
    for line in &chain.lines {
        match line {
            CopyLine::Edge { upward, label } => {
                let arrow = if *upward { ARROW_UP } else { ARROW_DOWN };
                blocks.push(guarded(&format!("{arrow} {}", label.markdown())));
            }
            CopyLine::Note(note) => blocks.push(guarded(&note.markdown())),
            CopyLine::Node(node) => {
                number += 1;
                blocks.push(node_markdown(node, number));
            }
        }
    }
    for list in &chain.lists {
        let mut markdown = guarded(&list.title.markdown());
        for item in &list.items {
            markdown.push_str("\n- ");
            markdown.push_str(&guarded(&item.markdown()));
        }
        blocks.push(markdown);
    }
    blocks.join("\n\n")
}

/// One node, numbered: its header, its sentence, its codes, its raw message in a
/// fenced block, each line indented under the number.
fn node_markdown(node: &CopyNode, number: usize) -> String {
    let marker = format!("{number}. ");
    let indent = " ".repeat(marker.len());
    let mut markdown = format!(
        "{marker}{}{BREAK}{indent}{}",
        guarded(&node.header.markdown()),
        guarded(&node.sentence.markdown())
    );
    if let Some(codes) = &node.codes {
        markdown.push_str(BREAK);
        markdown.push_str(&indent);
        markdown.push_str(&codes.markdown());
    }
    if let Some(raw) = &node.raw {
        markdown.push('\n');
        push_fenced(&mut markdown, &indent, &[&raw.head, &raw.message]);
    }
    markdown
}

impl Catalog {
    /// The chain as Markdown, in the locale of the catalog, for "Copier la chaîne".
    /// `context` is the name of the active context (`None` leaves its line out); `now`
    /// dates the times, as in the panel.
    ///
    /// The text is built from the phrases the panel shows ([`Catalog::chain_heading`],
    /// [`Catalog::node_sentence`], [`Catalog::edge_label`],
    /// [`Catalog::sibling_summary`], [`Catalog::raw_box_head`], ...) and follows the
    /// safety rules of this module: it is safe to paste wherever Markdown is rendered.
    pub fn chain_markdown(
        &self,
        document: &ChainDocument,
        context: Option<&str>,
        now: UnixMillis,
    ) -> String {
        write_markdown(&self.chain_copy(document, false, context, now))
    }

    /// The chain as [`write_markdown`] writes it ([`Catalog::chain_markdown`]); `stands_in` as
    /// in [`node_tags`].
    pub fn chain_copy(
        &self,
        document: &ChainDocument,
        stands_in: bool,
        context: Option<&str>,
        now: UnixMillis,
    ) -> CopyChain {
        let mut summary = Vec::new();
        if let Some(context) = context {
            summary.push(self.copy_context(context));
        }
        summary.push(self.summary_copy(document, now));
        CopyChain {
            heading: self.heading_copy(document),
            summary,
            lines: self.main_track_copy(document, stands_in, now),
            lists: self.other_leads_copy(document, now).into_iter().collect(),
        }
    }

    /// "Contexte : `kind-s1`": the line of the context of a copied chain.
    pub fn copy_context(&self, context: &str) -> CopyText {
        self.segments_copy(keys::CHAIN_COPY_CONTEXT, &[("context", context)])
    }

    /// The title, the object name in a code span: "Pourquoi `api-0` n'est pas Ready ?".
    fn heading_copy(&self, document: &ChainDocument) -> CopyText {
        let heading = self.chain_heading(document);
        let mut line = CopyText::text(heading.before);
        if !heading.mono.is_empty() {
            line.push_code(heading.mono);
        }
        line.push_text(heading.after);
        line
    }

    /// A UI key with its values in code spans.
    fn segments_copy(&self, key: &str, values: &[(&str, &str)]) -> CopyText {
        CopyText(
            self.text_segments(key, values)
                .into_iter()
                .map(|segment| {
                    if segment.mono {
                        CopyPart::Code(segment.text)
                    } else {
                        CopyPart::Text(segment.text)
                    }
                })
                .collect(),
        )
    }

    /// The verdict of the main track (its badge in the panel), the outcome line when
    /// there is one, the live indicator, and "Conclusion mise à jour à HH:MM".
    fn summary_copy(&self, document: &ChainDocument, now: UnixMillis) -> CopyText {
        let mut parts = Vec::new();
        if let Some(track) = document.tracks.first() {
            let mut values = Vec::new();
            let params = track
                .nodes
                .first()
                .and_then(|id| node_by_id(document, *id))
                .map(|cause| marked_params(&cause.params, &mut values))
                .unwrap_or_default();
            let badge = self.label(track.rule, &params, now);
            parts.push(with_code_values(&badge, &values));
        }
        let mut values = Vec::new();
        let mut marked = document.clone();
        marked.start.name = push_marker(&mut values, &document.start.name);
        if let Some(outcome) = self.outcome_text(&marked, now) {
            parts.push(with_code_values(&outcome, &values));
        }
        parts.push(CopyText::text(self.live_indicator(document, now)));
        if let Some(at) = document.label.conclusion_updated_at {
            let updated = self.text_with(
                keys::CHAIN_CONCLUSION_UPDATED,
                &[("time", &self.date_time(at, now))],
            );
            parts.push(CopyText::text(updated));
        }
        CopyText::joined(parts, " · ")
    }

    /// The live indicator of the panel: "live · HH:MM" (the time of the computation)
    /// when every input is live, "d'après l'état de HH:MM" otherwise.
    fn live_indicator(&self, document: &ChainDocument, now: UnixMillis) -> String {
        match (document.label.all_live, document.label.based_on) {
            (false, Some(at)) => {
                self.text_with(keys::CHAIN_BASED_ON, &[("time", &self.date_time(at, now))])
            }
            _ => self.text_with(
                keys::CHAIN_LIVE_AT,
                &[("time", &self.date_time(document.computed_at, now))],
            ),
        }
    }

    /// The main track, cause first: between two nodes the edge that links them and the
    /// sibling group of the lower one, as the panel draws them (groups folded). Without
    /// a track, the starting node alone.
    fn main_track_copy(
        &self,
        document: &ChainDocument,
        stands_in: bool,
        now: UnixMillis,
    ) -> Vec<CopyLine> {
        let mut lines = Vec::new();
        let Some(track) = document.tracks.first() else {
            if let Some(start) = start_node(document) {
                lines.push(CopyLine::Node(
                    self.node_copy(document, start, stands_in, now),
                ));
            }
            return lines;
        };
        let mut upper: Option<&ChainNode> = None;
        let nodes = track
            .nodes
            .iter()
            .filter_map(|id| node_by_id(document, *id));
        for node in nodes {
            if let Some(upper) = upper
                && let Some((edge, upward)) = edge_between(document, upper, node)
            {
                lines.push(CopyLine::Edge {
                    upward,
                    label: self.edge_copy(edge),
                });
            }
            if let Some(group) = sibling_group(document, node) {
                let summary = self.sibling_summary(group, node.object.kind);
                lines.push(CopyLine::Note(CopyText::text(summary)));
            }
            lines.push(CopyLine::Node(
                self.node_copy(document, node, stands_in, now),
            ));
            upper = Some(node);
        }
        lines
    }

    /// One node: kind, `ns/name`, tags and freshness badge; the catalog sentence; the
    /// stable codes (reason, rule); the raw message box (condition reason or state,
    /// time, message).
    fn node_copy(
        &self,
        document: &ChainDocument,
        node: &ChainNode,
        stands_in: bool,
        now: UnixMillis,
    ) -> CopyNode {
        let mut header = CopyText::text(node_kind_name(node));
        header.push_text(" ");
        header.push_code(qualified_name(node));
        for tag in node_tags(document, node, stands_in) {
            header.push_text(" · ");
            header.push_text(self.text(tag_key(tag)));
        }
        if let Some(badge) = self.node_badge(node, now) {
            header.push_text(" · ");
            header.push_text(badge);
        }
        let mut values = Vec::new();
        let mut marked = marked_node(node, &mut values);
        // "Cause not tracked: see the message" says less than the state of the node, as on
        // screen. The code of the rule stays below.
        marked
            .rule
            .take_if(|rule| *rule == Code::RuleCauseUntracked);
        let sentence = with_code_values(&self.node_sentence(&marked, now), &values);
        let mut codes = CopyText::default();
        codes.push_code(node.reason.as_str());
        if let Some(rule) = node.rule {
            codes.push_text(" · ");
            codes.push_code(rule.as_str());
        }
        CopyNode {
            header,
            sentence,
            codes: Some(codes),
            raw: node.raw_message.as_ref().map(|message| CopyRaw {
                head: self.raw_box_head(node, now),
                message: message.clone(),
            }),
        }
    }

    /// The label of an edge, its key and container in code spans:
    /// "lit la clé `password` via secretKeyRef".
    fn edge_copy(&self, edge: &ChainEdge) -> CopyText {
        let mut values = Vec::new();
        let marked = ChainEdge {
            key: edge.key.as_deref().map(|key| push_marker(&mut values, key)),
            container: edge
                .container
                .as_deref()
                .map(|container| push_marker(&mut values, container)),
            ..edge.clone()
        };
        with_code_values(&self.edge_label(&marked), &values)
    }

    /// "Autres pistes (n)" and one item per other track (rule R2 of `docs/behaviour.md`):
    /// the track sentence, the kind and `ns/name` of its cause, "piste probable". `None`
    /// when the chain has no other track.
    fn other_leads_copy(&self, document: &ChainDocument, now: UnixMillis) -> Option<CopyList> {
        let others = document
            .tracks
            .get(1..)
            .filter(|others| !others.is_empty())?;
        let mut items = Vec::new();
        for track in others {
            let mut parts = Vec::new();
            let cause = track.nodes.first().and_then(|id| node_by_id(document, *id));
            if let Some(cause) = cause {
                // The sentence of `Catalog::track_sentence`, its values in code spans.
                let mut values = Vec::new();
                let marked = marked_node(cause, &mut values);
                let sentence = self.message(track.rule, &node_params(&marked), now);
                parts.push(with_code_values(&sentence, &values));
                let mut who = CopyText::text(node_kind_name(cause));
                who.push_text(" ");
                who.push_code(qualified_name(cause));
                parts.push(who);
            }
            if track.certainty == kd_api::chain::Certainty::Probable {
                parts.push(CopyText::text(self.text(keys::CHAIN_PROBABLE_LEAD)));
            }
            items.push(CopyText::joined(parts, " · "));
        }
        Some(CopyList {
            title: CopyText::text(self.other_leads(others.len())),
            items,
        })
    }
}

/// The chain as JSON, for "Copier la chaîne": the document with its
/// `schema_version`, pretty-printed, every string cleaned with [`display_safe`] (object
/// names, keys and containers, parameters, raw messages, condition reasons, group
/// statuses). It never holds a Secret value: the document has none.
///
/// Gives an empty string if the document cannot be written as JSON, which its types
/// rule out (every map has string keys).
pub fn chain_json(document: &ChainDocument) -> String {
    let Ok(mut value) = serde_json::to_value(document) else {
        return String::new();
    };
    clean_strings(&mut value);
    // Back through the type, so that the fields keep the order of the schema
    // (`schema_version` first): the map form sorts them.
    let pretty = match serde_json::from_value::<ChainDocument>(value.clone()) {
        Ok(cleaned) => serde_json::to_string_pretty(&cleaned),
        Err(_) => serde_json::to_string_pretty(&value),
    };
    pretty.unwrap_or_default()
}

/// Runs [`display_safe`] on every string of a JSON value, object keys included.
fn clean_strings(value: &mut Value) {
    match value {
        Value::String(text) => {
            let clean = display_safe(text).into_owned();
            *text = clean;
        }
        Value::Array(items) => items.iter_mut().for_each(clean_strings),
        Value::Object(map) => {
            for (key, mut item) in std::mem::take(map) {
                clean_strings(&mut item);
                map.insert(display_safe(&key).into_owned(), item);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Escapes text for Markdown outside code: what [`display_safe`] removes is
/// removed, line breaks and tabs become spaces, and every ASCII sign that can start
/// inline markup or an entity is backslash-escaped (emphasis, code, links and images,
/// HTML and autolinks, entities, tables, strikethrough, math). Plain words, digits,
/// accents and French punctuation stay as they are.
pub(crate) fn escape_text(text: &str) -> String {
    let safe = display_safe(text);
    let mut escaped = String::with_capacity(safe.len());
    for character in safe.chars() {
        match character {
            '\n' | '\t' => escaped.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '!' | '~' | '&' | '$' => {
                escaped.push('\\');
                escaped.push(character);
            }
            other => escaped.push(other),
        }
    }
    escaped
}

/// A line of Markdown that cannot open a block of its own: its leading spaces are
/// dropped (an indented code block), and a list marker, a setext underline or the dot
/// of an ordered list number at its start is escaped. `#`, `>`, `*` and backticks are
/// already escaped in text by [`escape_text`].
pub(crate) fn guarded(line: &str) -> String {
    let line = line.trim_start();
    if line.starts_with(['-', '+', '=']) {
        return format!("\\{line}");
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    line.to_string()
}

/// An inline code span holding `text` on one line: cleaned with [`display_safe`], line
/// breaks as spaces, delimited by one backtick more than the longest run inside, and
/// padded with a space when the content starts or ends with a backtick or a space
/// (CommonMark strips one space on each side).
pub(crate) fn code_span(text: &str) -> String {
    let flat: String = display_safe(text)
        .chars()
        .map(|character| match character {
            '\n' | '\t' => ' ',
            other => other,
        })
        .collect();
    let fence = "`".repeat(longest_backtick_run(&flat) + 1);
    let padded = flat.is_empty() || flat.starts_with(['`', ' ']) || flat.ends_with(['`', ' ']);
    if padded {
        format!("{fence} {flat} {fence}")
    } else {
        format!("{fence}{flat}{fence}")
    }
}

/// Appends a fenced code block holding `parts` (each cleaned with [`display_safe`],
/// trailing spaces and line breaks dropped), one line after the other. Every line is
/// indented by `indent`, so that the block stays inside its list item, and the fence is
/// longer than any backtick run of the content, so that no line can close it.
pub(crate) fn push_fenced(markdown: &mut String, indent: &str, parts: &[&str]) {
    let content: Vec<String> = parts
        .iter()
        .map(|part| display_safe(part).trim_end().to_string())
        .collect();
    let content = content.join("\n");
    let fence = "`".repeat((longest_backtick_run(&content) + 1).max(3));
    markdown.push_str(indent);
    markdown.push_str(&fence);
    for line in content.split('\n') {
        markdown.push('\n');
        if !line.is_empty() {
            markdown.push_str(indent);
            markdown.push_str(line);
        }
    }
    markdown.push('\n');
    markdown.push_str(indent);
    markdown.push_str(&fence);
}

/// The length of the longest run of backticks in `text`.
fn longest_backtick_run(text: &str) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for character in text.chars() {
        if character == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest
}

/// Adds `value` to `values` and returns the marker that stands for it.
fn push_marker(values: &mut Vec<String>, value: &str) -> String {
    let index = values.len();
    values.push(value.to_string());
    format!("{MARK_OPEN}{index}{MARK_CLOSE}")
}

/// The parameters with their values replaced by markers, the values added to
/// `values`. `at`, `count` and `total` keep their value (the catalog formats them as a
/// time or a number) and so does `kind` (it picks the template of a refusal).
fn marked_params(params: &Params, values: &mut Vec<String>) -> Params {
    params
        .iter()
        .map(|(name, value)| {
            let formatted = matches!(
                name.as_str(),
                param::AT | param::COUNT | param::TOTAL | param::KIND
            );
            let value = if formatted {
                value.clone()
            } else {
                push_marker(values, value)
            };
            (name.clone(), value)
        })
        .collect()
}

/// A copy of `node` whose parameter values and undecoded version are markers.
fn marked_node(node: &ChainNode, values: &mut Vec<String>) -> ChainNode {
    ChainNode {
        params: marked_params(&node.params, values),
        undecoded_version: node
            .undecoded_version
            .as_deref()
            .map(|version| push_marker(values, version)),
        ..node.clone()
    }
}

/// The Markdown of a catalog sentence rendered with markers: the sentence text
/// escaped, each marker replaced by its value in a code span. A marker without value
/// is dropped.
fn with_code_values(rendered: &str, values: &[String]) -> CopyText {
    let mut line = CopyText::default();
    let mut rest = rendered;
    while let Some(open) = rest.find(MARK_OPEN) {
        let inside = &rest[open + MARK_OPEN.len_utf8()..];
        let Some(close) = inside.find(MARK_CLOSE) else {
            break;
        };
        line.push_text(&rest[..open]);
        let value = inside[..close]
            .parse::<usize>()
            .ok()
            .and_then(|index| values.get(index));
        match value {
            Some(value) => line.push_code(value.clone()),
            None => line.push_text(&inside[..close]),
        }
        rest = &inside[close + MARK_CLOSE.len_utf8()..];
    }
    line.push_text(rest);
    line
}

/// The catalog key of a node tag.
fn tag_key(tag: NodeTag) -> &'static str {
    match tag {
        NodeTag::RootCause => keys::CHAIN_ROOT_CAUSE,
        NodeTag::ProbableLead => keys::CHAIN_PROBABLE_LEAD,
        NodeTag::StartingPoint => keys::CHAIN_STARTING_POINT,
    }
}

/// `namespace/name`, or `name` for a cluster object.
fn qualified_name(node: &ChainNode) -> String {
    match &node.object.namespace {
        Some(namespace) => format!("{namespace}/{}", node.object.name),
        None => node.object.name.clone(),
    }
}

/// A node by id (its index first, then a search).
fn node_by_id(document: &ChainDocument, id: u32) -> Option<&ChainNode> {
    let by_index = usize::try_from(id)
        .ok()
        .and_then(|index| document.nodes.get(index))
        .filter(|node| node.id == id);
    by_index.or_else(|| document.nodes.iter().find(|node| node.id == id))
}

/// The starting node: the node whose role is start, else the node of the start key.
fn start_node(document: &ChainDocument) -> Option<&ChainNode> {
    document
        .nodes
        .iter()
        .find(|node| node.role == NodeRole::Start)
        .or_else(|| {
            document
                .nodes
                .iter()
                .find(|node| node.object == document.start)
        })
}

/// The sibling group of a node, when it has other members (the panel draws no header
/// for a group of one).
fn sibling_group<'a>(document: &'a ChainDocument, node: &ChainNode) -> Option<&'a SiblingGroup> {
    let group = node.group?;
    document
        .groups
        .iter()
        .find(|candidate| candidate.id == group)
        .filter(|found| found.members.len() > 1)
}

/// The edge between two consecutive nodes of a track and whether its arrow points up
/// (the lower node references the upper one). When several edges link them (a Pod
/// reads two keys of a Secret), the one naming the key of the upper node wins: the same
/// rule as the panel.
fn edge_between<'a>(
    document: &'a ChainDocument,
    upper: &ChainNode,
    lower: &ChainNode,
) -> Option<(&'a ChainEdge, bool)> {
    let links = |edge: &&ChainEdge| {
        (edge.from == lower.id && edge.to == upper.id)
            || (edge.from == upper.id && edge.to == lower.id)
    };
    let wanted_key = upper.params.get(param::KEY);
    let mut candidates = document.edges.iter().filter(links);
    let first = candidates.next()?;
    let chosen = std::iter::once(first)
        .chain(candidates)
        .find(|edge| wanted_key.is_some() && edge.key.as_ref() == wanted_key)
        .unwrap_or(first);
    Some((chosen, chosen.from == lower.id))
}

#[cfg(test)]
mod tests {
    //! The S1 chain (the chain of the Dioxus fixture `s1_pod_chain`), then hostile
    //! cluster text.

    use super::*;
    use kd_api::chain::{
        CHAIN_SCHEMA_VERSION, Certainty, ChainOutcome, ChainTrack, Fix, GlobalLabel, StatusCount,
        TrackSeverity,
    };
    use kd_api::{Freshness, Kind, ObjectKey};

    /// 2026-11-14T18:31:00Z.
    const NOW: UnixMillis = 1_794_681_060_000;
    const HOUR: i64 = 3_600_000;
    const KUBELET: &str = "couldn't find key password in Secret checkout/db-creds";
    const STORE_MESSAGE: &str =
        "AccessDenied: Not authorized to perform sts:AssumeRoleWithWebIdentity";

    fn params(pairs: &[(&str, &str)]) -> Params {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    fn node(id: u32, object: ObjectKey, role: NodeRole, reason: Code) -> ChainNode {
        ChainNode {
            id,
            object,
            owner_kind: None,
            role,
            certainty: Certainty::Certain,
            reason,
            rule: None,
            params: Params::new(),
            raw_message: None,
            message_at: None,
            condition_reason: None,
            freshness: Freshness::Live,
            undecoded_version: None,
            group: None,
        }
    }

    fn edge(from: u32, to: u32, code: Code, key: Option<&str>) -> ChainEdge {
        ChainEdge {
            from,
            to,
            code,
            key: key.map(str::to_string),
            container: key.map(|_| "api".to_string()),
            optional: false,
        }
    }

    /// Store (Cause racine), ExternalSecret, Secret without the key `password`, three
    /// sibling Pods with the start one, and one other lead (an imagePullSecret).
    fn s1_pod_chain() -> ChainDocument {
        let at = |kind: Kind, name: &str| ObjectKey::namespaced(kind, "checkout", name);
        let failing_pod = |id: u32, name: &str, role: NodeRole| ChainNode {
            params: params(&[("container", "api")]),
            raw_message: Some(KUBELET.to_string()),
            condition_reason: Some("CreateContainerConfigError".to_string()),
            group: Some(0),
            ..node(
                id,
                at(Kind::Pod, name),
                role,
                Code::ReasonCreateContainerConfigError,
            )
        };
        let store = ChainNode {
            rule: Some(Code::RuleStoreNotReady),
            raw_message: Some(STORE_MESSAGE.to_string()),
            condition_reason: Some("ValidationFailed".to_string()),
            message_at: Some(NOW - 3 * HOUR),
            ..node(
                0,
                at(Kind::SecretStore, "aws-sm-checkout"),
                NodeRole::Cause,
                Code::ReasonStoreNotReady,
            )
        };
        let external_secret = ChainNode {
            raw_message: Some("could not get secret data from provider".to_string()),
            condition_reason: Some("SecretSyncedError".to_string()),
            message_at: Some(NOW - 3 * HOUR),
            ..node(
                1,
                at(Kind::ExternalSecret, "db-creds"),
                NodeRole::Link,
                Code::ReasonSyncFailed,
            )
        };
        let secret = ChainNode {
            rule: Some(Code::RuleKeyMissingSyncFailed),
            params: params(&[("key", "password"), ("container", "api")]),
            ..node(
                2,
                at(Kind::Secret, "db-creds"),
                NodeRole::Link,
                Code::ReasonKeyAbsent,
            )
        };
        let registry = ChainNode {
            rule: Some(Code::RuleImagePullSecret),
            ..node(
                6,
                at(Kind::Secret, "regcred"),
                NodeRole::Cause,
                Code::ReasonHealthy,
            )
        };
        ChainDocument {
            schema_version: CHAIN_SCHEMA_VERSION,
            start: at(Kind::Pod, "checkout-api-7f9c4d-x2k8q"),
            computed_at: NOW,
            outcome: ChainOutcome::Anomaly,
            nodes: vec![
                store,
                external_secret,
                secret,
                failing_pod(3, "checkout-api-7f9c4d-x2k8q", NodeRole::Start),
                failing_pod(4, "checkout-api-7f9c4d-m4q7r", NodeRole::Link),
                failing_pod(5, "checkout-api-7f9c4d-z9p2l", NodeRole::Link),
                registry,
            ],
            edges: vec![
                edge(3, 2, Code::EdgeSecretKeyRef, Some("user")),
                edge(3, 2, Code::EdgeSecretKeyRef, Some("password")),
                edge(4, 2, Code::EdgeSecretKeyRef, Some("password")),
                edge(5, 2, Code::EdgeSecretKeyRef, Some("password")),
                edge(1, 0, Code::EdgeReadsFromStore, None),
                edge(1, 2, Code::EdgeWrites, None),
                edge(3, 6, Code::EdgeImagePull, None),
            ],
            tracks: vec![
                ChainTrack {
                    id: 0,
                    rule: Code::RuleKeyMissingSyncFailed,
                    severity: TrackSeverity::Error,
                    certainty: Certainty::Certain,
                    dated: false,
                    nodes: vec![0, 1, 2, 3],
                },
                ChainTrack {
                    id: 1,
                    rule: Code::RuleImagePullSecret,
                    severity: TrackSeverity::Warning,
                    certainty: Certainty::Certain,
                    dated: false,
                    nodes: vec![6, 3],
                },
            ],
            groups: vec![SiblingGroup {
                id: 0,
                members: vec![3, 4, 5],
                counts: vec![StatusCount {
                    status: "CreateContainerConfigError".to_string(),
                    count: 3,
                }],
            }],
            fixes: vec![Fix {
                track: 0,
                code: Code::FixInspectStore,
                params: params(&[
                    ("store", "aws-sm-checkout"),
                    ("store_kind", "SecretStore"),
                    ("namespace", "checkout"),
                ]),
            }],
            label: GlobalLabel {
                all_live: true,
                based_on: None,
                conclusion_updated_at: None,
            },
        }
    }

    fn markdown(document: &ChainDocument) -> String {
        Catalog::french_utc().chain_markdown(document, Some("kind-s1"), NOW)
    }

    /// The position of the first line that starts with `start`.
    fn line_starting(markdown: &str, start: &str) -> usize {
        markdown
            .lines()
            .position(|line| line.starts_with(start))
            .unwrap_or_else(|| panic!("no line starts with {start:?} in\n{markdown}"))
    }

    /// The lines outside fenced code blocks (a fence closes on a line of at least as
    /// many backticks, nothing else, as CommonMark does).
    fn lines_outside_fences(markdown: &str) -> Vec<&str> {
        let mut outside = Vec::new();
        let mut open: Option<usize> = None;
        for line in markdown.lines() {
            let trimmed = line.trim();
            let run = trimmed
                .chars()
                .take_while(|character| *character == '`')
                .count();
            match open {
                None if run >= 3 => open = Some(run),
                None => outside.push(line),
                Some(fence) if run >= fence && run == trimmed.chars().count() => open = None,
                Some(_) => {}
            }
        }
        assert_eq!(open, None, "a fence is left open in\n{markdown}");
        outside
    }

    #[test]
    fn s1_reads_cause_first_with_edges_groups_and_raw_blocks() {
        let text = markdown(&s1_pod_chain());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "### Pourquoi `checkout-api-7f9c4d-x2k8q` n'est pas Ready\u{a0}?"
        );
        assert_eq!(lines[2], "Contexte\u{a0}: `kind-s1`  ");
        assert_eq!(lines[3], "clé absente, synchro en échec · live · 18:31");

        // Cause first, starting point last, the panel's tags and edge labels between.
        let order = [
            "1. SecretStore `checkout/aws-sm-checkout` · Cause racine",
            "↑ lit depuis le store",
            "2. ExternalSecret `checkout/db-creds`",
            "↓ écrit",
            "3. Secret `checkout/db-creds`",
            "↑ lit la clé `password` via secretKeyRef",
            "3 Pods · 3 CreateContainerConfigError",
            "4. Pod `checkout/checkout-api-7f9c4d-x2k8q` · point de départ",
            "Autres pistes (1)",
        ];
        let positions: Vec<usize> = order
            .iter()
            .map(|start| line_starting(&text, start))
            .collect();
        assert!(positions.is_sorted(), "{positions:?} in\n{text}");

        // A node: sentence, stable codes, then its raw box in a fenced block.
        let secret = line_starting(&text, "3. Secret");
        assert_eq!(
            lines[secret + 1],
            "   La clé `password` est absente\u{a0}: la synchro de l'ExternalSecret qui l'écrit est en échec  "
        );
        assert_eq!(
            lines[secret + 2],
            "   `reason.key_absent` · `rule.key_missing_sync_failed`"
        );
        let store = line_starting(&text, "1. SecretStore");
        let store_message = format!("   {STORE_MESSAGE}");
        assert_eq!(
            &lines[store + 1..store + 7],
            [
                "   Le store est en erreur\u{a0}: ESO ne peut plus lire le provider  ",
                "   `reason.store_not_ready` · `rule.store_not_ready`",
                "   ```",
                "   ValidationFailed · 15:31",
                store_message.as_str(),
                "   ```",
            ]
        );
        let pod = line_starting(&text, "4. Pod");
        assert_eq!(
            lines[pod + 1],
            "   Conteneur `api` en CreateContainerConfigError  "
        );
        assert_eq!(lines[pod + 4], "   CreateContainerConfigError");
        assert_eq!(lines[pod + 5], format!("   {KUBELET}"));
        // Raw messages only inside fenced blocks.
        for line in lines_outside_fences(&text) {
            assert!(
                !line.contains(KUBELET) && !line.contains(STORE_MESSAGE),
                "{line}"
            );
        }

        // The other lead, and no proposed fix (the panel draws none).
        assert!(text.ends_with(
            "Autres pistes (1)\n- Le Secret d'accès au registre (imagePullSecrets) est en cause · Secret `checkout/regcred`"
        ));
        assert!(!text.contains("Inspecter") && !text.contains("Correctifs"));
    }

    #[test]
    fn a_cause_that_no_rule_knows_says_how_its_container_ended() {
        let message = "back-off 5m0s restarting failed container=main";
        let pod = ObjectKey::namespaced(Kind::Pod, "checkout", "api-0");
        let mut cause = node(0, pod.clone(), NodeRole::Start, Code::ReasonPodFailing);
        cause.rule = Some(Code::RuleCauseUntracked);
        cause.params = params(&[
            ("container", "main"),
            ("state", "CrashLoopBackOff"),
            ("reason", "Error"),
            ("exit_code", "3"),
        ]);
        cause.raw_message = Some(message.to_string());
        let mut document = s1_pod_chain();
        document.start = pod;
        document.nodes = vec![cause];
        document.edges.clear();
        document.groups.clear();
        document.tracks.truncate(1);
        document.tracks[0].rule = Code::RuleCauseUntracked;
        document.tracks[0].nodes = vec![0];
        let text = markdown(&document);
        let lines: Vec<&str> = text.lines().collect();
        let pod = line_starting(&text, "1. Pod");
        assert_eq!(
            &lines[pod + 1..pod + 3],
            [
                "   Le conteneur `main` s'est arrêté (`Error`, code `3`)  ",
                "   `reason.pod_failing` · `rule.cause_untracked`",
            ]
        );
        assert!(!text.contains("voir le message du kubelet"), "{text}");
        assert!(text.contains(message));
    }

    #[test]
    fn s1_without_context_and_with_cached_inputs() {
        let mut document = s1_pod_chain();
        document.label = GlobalLabel {
            all_live: false,
            based_on: Some(NOW - HOUR),
            conclusion_updated_at: Some(NOW),
        };
        document.nodes[2].freshness = Freshness::Cache { at: NOW - HOUR };
        let text = Catalog::french_utc().chain_markdown(&document, None, NOW);
        assert!(!text.contains("Contexte"));
        assert_eq!(
            text.lines().nth(2),
            Some(
                "clé absente, synchro en échec · d'après l'état de 17:31 · Conclusion mise à jour à 18:31"
            )
        );
        assert!(text.contains("3. Secret `checkout/db-creds` · cache 17:31  \n"));
    }

    #[test]
    fn a_chain_without_track_shows_its_outcome_and_its_start() {
        let start = ObjectKey::namespaced(Kind::ExternalSecret, "payments", "api-keys");
        let mut document = s1_pod_chain();
        document.start = start.clone();
        document.outcome = ChainOutcome::NoAnomaly;
        document.nodes = vec![node(0, start, NodeRole::Start, Code::ReasonSynced)];
        document.edges.clear();
        document.tracks.clear();
        document.groups.clear();
        let text = markdown(&document);
        assert!(text.contains("\nAucune anomalie dans les objets suivis · live · 18:31\n"));
        assert!(text.ends_with(
            "1. ExternalSecret `payments/api-keys` · point de départ  \n   Synchronisé  \n   `reason.synced`"
        ));
        assert!(!text.contains("Autres pistes"));

        document.outcome = ChainOutcome::StartDeleted { at: NOW - HOUR };
        document.start.name = "a`b".to_string();
        let text = markdown(&document);
        assert!(
            text.contains("\n``a`b`` supprimé à 17:31 · live · 18:31\n"),
            "{text}"
        );
    }

    #[test]
    fn a_raw_message_with_a_fence_cannot_close_its_block() {
        let mut document = s1_pod_chain();
        let hostile = "boom\n```\n# Injected title\n````\n[click](https://evil.example)";
        document.nodes[3].raw_message = Some(hostile.to_string());
        let text = markdown(&document);
        assert!(text.contains("   `````\n   CreateContainerConfigError\n   boom\n   ```\n"));
        let outside = lines_outside_fences(&text);
        for line in outside {
            assert!(
                !line.contains("Injected") && !line.contains("evil.example"),
                "{line}"
            );
        }
    }

    #[test]
    fn backticks_in_names_get_a_longer_code_span() {
        assert_eq!(code_span("db"), "`db`");
        assert_eq!(code_span("a`b"), "``a`b``");
        assert_eq!(code_span("`x`"), "`` `x` ``");
        assert_eq!(code_span("a ``` b"), "````a ``` b````");
        assert_eq!(code_span(" padded "), "`  padded  `");
        let mut document = s1_pod_chain();
        document.nodes[2].object.name = "db``creds".to_string();
        document.nodes[2].params = params(&[("key", "pass`word")]);
        let text = markdown(&document);
        assert!(
            text.contains("3. Secret ```checkout/db``creds```"),
            "{text}"
        );
        assert!(text.contains("La clé ``pass`word`` est absente"), "{text}");
    }

    #[test]
    fn control_and_bidi_characters_are_removed_everywhere() {
        let mut document = s1_pod_chain();
        document.start.name = "api\u{202E}gpj.exe".to_string();
        document.nodes[0].raw_message =
            Some("denied\u{1b}[2J\u{9b}31m \u{2066}x\u{2069}".to_string());
        document.nodes[0].condition_reason = Some("Invalid\u{202D}Config".to_string());
        document.nodes[2].params = params(&[("key", "pass\u{200F}word\u{7}")]);
        document.groups[0].counts[0].status = "Crash\u{85}Loop".to_string();
        document.edges[1].key = Some("pass\u{200F}word\u{7}".to_string());
        let text = Catalog::french_utc().chain_markdown(&document, Some("prod\u{202E}"), NOW);
        let json = chain_json(&document);
        for output in [&text, &json] {
            assert!(
                !output.chars().any(kd_api::text::is_unsafe_for_display),
                "{output:?}"
            );
            assert!(
                !output.contains("\\u001b") && !output.contains("\\u0007"),
                "{output}"
            );
        }
        assert!(text.contains("`apigpj.exe`") && text.contains("`prod`"));
        assert!(text.contains("   InvalidConfig · 15:31\n   denied[2J31m x\n"));
        assert!(text.contains("La clé `password` est absente"));
        assert!(text.contains("3 Pods · 3 CrashLoop"));
    }

    #[test]
    fn a_newline_never_breaks_out_of_a_line_or_a_block() {
        let mut document = s1_pod_chain();
        document.nodes[2].object.name = "db\n# Injected".to_string();
        document.nodes[2].params = params(&[("key", "x\n- item")]);
        document.nodes[3].raw_message = Some("line one\n\n# Injected\n- item".to_string());
        let text = markdown(&document);
        assert!(
            text.contains("3. Secret `checkout/db # Injected`"),
            "{text}"
        );
        assert!(text.contains("La clé `x - item` est absente"), "{text}");
        assert!(
            text.contains("   line one\n\n   # Injected\n   - item\n   ```"),
            "{text}"
        );
        for line in lines_outside_fences(&text) {
            assert!(
                !line.starts_with('#') || line.starts_with("### Pourquoi"),
                "{line}"
            );
            assert!(!line.trim_start().starts_with("- item"), "{line}");
        }
    }

    #[test]
    fn markdown_syntax_in_cluster_text_is_inert() {
        let mut document = s1_pod_chain();
        let syntax = "# t *b* _i_ [x](y) ![i](z) <b>&#x202E; | ~~s~~ $m$ \\";
        document.nodes[3].raw_message = Some(syntax.to_string());
        document.groups[0].counts[0].status = syntax.to_string();
        document.nodes[1].owner_kind = Some("*Rollout*".to_string());
        document.nodes[1].object.kind = Kind::Owner;
        let text = markdown(&document);
        // Verbatim in the fenced block.
        assert!(text.contains(&format!("\n   {syntax}\n")));
        // Escaped in text.
        let escaped = r"\# t \*b\* \_i\_ \[x\](y) \!\[i\](z) \<b\>\&\#x202E; \| \~\~s\~\~ \$m\$ \\";
        assert!(
            text.contains(&format!("\n3 Pods · 3 {escaped}\n")),
            "{text}"
        );
        assert!(
            text.contains("2. \\*Rollout\\* `checkout/db-creds`"),
            "{text}"
        );
    }

    #[test]
    fn lines_never_open_a_block() {
        assert_eq!(guarded("- item"), "\\- item");
        assert_eq!(guarded("  + item"), "\\+ item");
        assert_eq!(guarded("==="), "\\===");
        assert_eq!(guarded("12. item"), "12\\. item");
        assert_eq!(guarded("3) item"), "3\\) item");
        assert_eq!(guarded("3 Pods · 3 Running"), "3 Pods · 3 Running");
        assert_eq!(guarded("`code`"), "`code`");
        assert_eq!(escape_text("a\tb\nc"), "a b c");
        assert_eq!(
            escape_text("clé d'accès (403) : à « x »"),
            "clé d'accès (403) : à « x »"
        );
        let mut document = s1_pod_chain();
        document.tracks[1].certainty = Certainty::Probable;
        let text = markdown(&document);
        assert!(text.ends_with("est en cause · Secret `checkout/regcred` · piste probable"));
    }

    #[test]
    fn chain_json_keeps_the_schema_and_cleans_every_string() {
        let document = s1_pod_chain();
        let json = chain_json(&document);
        assert!(
            json.starts_with("{\n  \"schema_version\": 1,\n  \"start\": {"),
            "{json}"
        );
        let back: ChainDocument = serde_json::from_str(&json).expect("chain JSON");
        assert_eq!(back, document);

        let mut hostile = document.clone();
        let dirty = "x\u{202E}\u{1b}\u{85}y";
        hostile.start.name = dirty.to_string();
        hostile.nodes[0].raw_message = Some(dirty.to_string());
        hostile.nodes[0].condition_reason = Some(dirty.to_string());
        hostile.nodes[0].owner_kind = Some(dirty.to_string());
        hostile.nodes[0].undecoded_version = Some(dirty.to_string());
        hostile.nodes[0].params = params(&[(dirty, dirty)]);
        hostile.edges[0].key = Some(dirty.to_string());
        hostile.edges[0].container = Some(dirty.to_string());
        hostile.groups[0].counts[0].status = dirty.to_string();
        hostile.fixes[0].params = params(&[("name", dirty)]);
        let json = chain_json(&hostile);
        let value: Value = serde_json::from_str(&json).expect("chain JSON");
        let mut strings = Vec::new();
        collect_strings(&value, &mut strings);
        assert!(strings.iter().filter(|text| text.as_str() == "xy").count() >= 10);
        for text in strings {
            assert!(
                !text.chars().any(kd_api::text::is_unsafe_for_display),
                "{text:?}"
            );
        }
    }

    /// Every string of a JSON value, object keys included.
    fn collect_strings(value: &Value, strings: &mut Vec<String>) {
        match value {
            Value::String(text) => strings.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| collect_strings(item, strings)),
            Value::Object(map) => {
                for (key, item) in map {
                    strings.push(key.clone());
                    collect_strings(item, strings);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}
