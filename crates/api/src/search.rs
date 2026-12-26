//! The search of the lists (the `/` field): one rule for every list (Pods, External
//! Secrets, every generic kind, Issues).
//!
//! - The text is cut into terms at white space. A row is shown when it matches every
//!   term.
//! - A term `key=value` matches a row with the label `key` set to `value`. A term `key=`
//!   matches the label `key` with an empty value.
//! - Any other term matches when the name, the namespace, the status or a cell of the
//!   row holds it, or when it is the key of one of its labels. A list that shows a
//!   translated word in place of a name it reads (the state of an ExternalSecret, "En
//!   échec" for `failing`) sends its words with the filter ([`ShownWords`]): a term the
//!   shown word holds matches too, as the user reads the list.
//! - Case is ignored everywhere. Times (ages, dates) are not read: their text changes
//!   with the clock.
//!
//! [`SearchQuery::parse`] runs once per filter change; [`SearchQuery::matches`] reads
//! the texts and labels of a row through [`Searchable`] without allocating (numbers are
//! written on the stack).

use serde::{Deserialize, Serialize};

use crate::resources::{CellValue, GenericRow};
use crate::rows::{ExternalSecretRow, PodRow};

/// The words a list shows in place of a name its search reads: the state of an
/// ExternalSecret is read by its catalog-free name (`failing`,
/// [`crate::rows::EsoSyncState::name`]) but shown translated ("En échec"). The UI sends
/// them with the filter of the list, in its language ([`crate::Command::SetFilter`]),
/// so that a term held by a shown word (any case) matches the rows of that name. Empty:
/// the list shows no such word.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ShownWords(Vec<ShownWord>);

/// One word of [`ShownWords`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownWord {
    /// The name the search reads (`failing`).
    pub name: String,
    /// The word the list shows for it ("En échec").
    pub shown: String,
}

impl ShownWords {
    /// The words of `pairs` (name, word shown).
    pub fn new<N: Into<String>, W: Into<String>>(pairs: impl IntoIterator<Item = (N, W)>) -> Self {
        ShownWords(
            pairs
                .into_iter()
                .map(|(name, shown)| ShownWord {
                    name: name.into(),
                    shown: shown.into(),
                })
                .collect(),
        )
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// What the search reads of a row.
pub trait Searchable {
    /// Calls `found` with each text the search reads (the name, the namespace, the
    /// status, the cells), until it returns `true`; returns whether it did.
    fn any_text(&self, found: &mut dyn FnMut(&str) -> bool) -> bool;

    /// Calls `found` with each label of the row (key, value), until it returns `true`;
    /// returns whether it did. A row without labels has none.
    fn any_label(&self, found: &mut dyn FnMut(&str, &str) -> bool) -> bool {
        let _ = found;
        false
    }

    /// The name of the translated word the row shows, when it shows one ([`ShownWords`]:
    /// the state of an ExternalSecret); `None` for the others.
    fn shown_name(&self) -> Option<&str> {
        None
    }
}

/// One term of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    /// A text, lowercased: the texts of the row hold it, or it is a label key, or the
    /// row shows a word that holds it (`names`: the names of those words,
    /// [`ShownWords`]).
    Text {
        /// The text, lowercased.
        needle: String,
        /// The names whose shown word holds it.
        names: Vec<String>,
    },
    /// `key=value`, both lowercased: a label with this key and this value.
    Label {
        /// The label key.
        key: String,
        /// The label value (empty: a label set to an empty value).
        value: String,
    },
}

/// A search text, parsed once ([`SearchQuery::parse`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchQuery {
    terms: Vec<Term>,
}

impl SearchQuery {
    /// Parses `text`: terms at white space, `key=value` for a label (a term that starts
    /// with `=` is a plain text).
    pub fn parse(text: &str) -> SearchQuery {
        SearchQuery::parse_with(text, &ShownWords::default())
    }

    /// Parses `text` for a list that shows `words` ([`ShownWords`]): a plain term also
    /// matches the rows whose shown word holds it (any case).
    pub fn parse_with(text: &str, words: &ShownWords) -> SearchQuery {
        let shown: Vec<(String, &str)> = words
            .0
            .iter()
            .map(|word| (word.shown.to_lowercase(), word.name.as_str()))
            .collect();
        let terms = text
            .split_whitespace()
            .map(|term| {
                let lower = term.to_lowercase();
                match lower.split_once('=') {
                    Some((key, value)) if !key.is_empty() => Term::Label {
                        key: key.to_string(),
                        value: value.to_string(),
                    },
                    _ => Term::Text {
                        names: shown
                            .iter()
                            .filter(|(word, _)| word.contains(lower.as_str()))
                            .map(|(_, name)| (*name).to_string())
                            .collect(),
                        needle: lower,
                    },
                }
            })
            .collect();
        SearchQuery { terms }
    }

    /// Whether the search has no term (it matches every row).
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Whether `row` matches every term.
    pub fn matches<S: Searchable + ?Sized>(&self, row: &S) -> bool {
        self.terms.iter().all(|term| match term {
            Term::Text { needle, names } => {
                row.any_text(&mut |text| contains_ignoring_case(text, needle))
                    || row.any_label(&mut |key, _| equals_ignoring_case(key, needle))
                    || row
                        .shown_name()
                        .is_some_and(|shown| names.iter().any(|name| name == shown))
            }
            Term::Label { key, value } => row.any_label(&mut |label, set| {
                equals_ignoring_case(label, key) && equals_ignoring_case(set, value)
            }),
        })
    }
}

/// Whether `text` contains `lowercase_needle`, ignoring case.
///
/// Kubernetes names are ASCII, so the common case compares bytes without allocating.
/// Other text is lowercased first (full Unicode lowercasing with `str::to_lowercase`, no
/// accent folding); the needle must already be lowercased the same way.
pub fn contains_ignoring_case(text: &str, lowercase_needle: &str) -> bool {
    if lowercase_needle.is_empty() {
        return true;
    }
    if text.is_ascii() {
        // The lowercase form of ASCII text is ASCII: a non-ASCII needle cannot match.
        return lowercase_needle.is_ascii()
            && text
                .as_bytes()
                .windows(lowercase_needle.len())
                .any(|window| window.eq_ignore_ascii_case(lowercase_needle.as_bytes()));
    }
    text.to_lowercase().contains(lowercase_needle)
}

/// Whether `text` is `lowercase_other`, ignoring case (the same lowercasing as
/// [`contains_ignoring_case`]).
pub fn equals_ignoring_case(text: &str, lowercase_other: &str) -> bool {
    if text.is_ascii() {
        return text.eq_ignore_ascii_case(lowercase_other);
    }
    text.to_lowercase() == lowercase_other
}

/// A number written on the stack, for the search of a number cell.
struct Digits {
    bytes: [u8; 41],
    len: usize,
}

impl Digits {
    fn new() -> Self {
        Digits {
            bytes: [0; 41],
            len: 0,
        }
    }

    /// Appends the decimal digits of `value`.
    fn push_number(&mut self, value: u64) -> &mut Self {
        let mut reversed = [0u8; 20];
        let mut count = 0;
        let mut rest = value;
        loop {
            // A digit is below 10: the cast keeps it whole.
            reversed[count] = b'0' + (rest % 10) as u8;
            count += 1;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        for digit in reversed[..count].iter().rev() {
            self.push_byte(*digit);
        }
        self
    }

    fn push_byte(&mut self, byte: u8) -> &mut Self {
        if let Some(slot) = self.bytes.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        }
        self
    }

    fn as_str(&self) -> &str {
        // Only ASCII digits, `-` and `/` are written.
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

/// Calls `found` with the text of an integer.
fn integer_text(value: i64, found: &mut dyn FnMut(&str) -> bool) -> bool {
    let mut digits = Digits::new();
    if value < 0 {
        digits.push_byte(b'-');
    }
    digits.push_number(value.unsigned_abs());
    found(digits.as_str())
}

/// Calls `found` with the text of a cell; times and empty cells have none.
fn cell_text(cell: &CellValue, found: &mut dyn FnMut(&str) -> bool) -> bool {
    match cell {
        CellValue::Text(text) => found(text),
        CellValue::Integer(value) => integer_text(*value, found),
        CellValue::Number(value) => found(&value.to_string()),
        CellValue::Bool(value) => found(if *value { "true" } else { "false" }),
        CellValue::Empty | CellValue::Date(_) => false,
    }
}

/// The name and the namespace of a key.
fn key_text(name: &str, namespace: Option<&str>, found: &mut dyn FnMut(&str) -> bool) -> bool {
    found(name) || namespace.is_some_and(&mut *found)
}

/// A Pod: its name, namespace, status (`CrashLoopBackOff`), node, ready count (`1/2`)
/// and restarts; its labels.
impl Searchable for PodRow {
    fn any_text(&self, found: &mut dyn FnMut(&str) -> bool) -> bool {
        if key_text(&self.key.name, self.key.namespace.as_deref(), found)
            || found(&self.status)
            || self.node.as_deref().is_some_and(&mut *found)
        {
            return true;
        }
        let mut ready = Digits::new();
        ready
            .push_number(u64::from(self.ready.ready))
            .push_byte(b'/')
            .push_number(u64::from(self.ready.total));
        if found(ready.as_str()) {
            return true;
        }
        integer_text(i64::from(self.restarts), found)
    }

    fn any_label(&self, found: &mut dyn FnMut(&str, &str) -> bool) -> bool {
        self.labels.iter().any(|(key, value)| found(key, value))
    }
}

/// An ExternalSecret: its name, namespace, sync state (its catalog-free name,
/// [`crate::rows::EsoSyncState::name`], and the word the table shows for it when the
/// filter came with [`ShownWords`]) and store; its labels.
impl Searchable for ExternalSecretRow {
    fn any_text(&self, found: &mut dyn FnMut(&str) -> bool) -> bool {
        key_text(&self.key.name, self.key.namespace.as_deref(), found)
            || found(self.state.name())
            || found(&self.store.name)
    }

    fn any_label(&self, found: &mut dyn FnMut(&str, &str) -> bool) -> bool {
        self.labels.iter().any(|(key, value)| found(key, value))
    }

    fn shown_name(&self) -> Option<&str> {
        Some(self.state.name())
    }
}

/// A row of a generic kind: its name, namespace and every cell of the server (shown or
/// not, times excepted); its labels.
impl Searchable for GenericRow {
    fn any_text(&self, found: &mut dyn FnMut(&str) -> bool) -> bool {
        key_text(&self.key.name, self.key.namespace.as_deref(), found)
            || self.cells.iter().any(|cell| cell_text(cell, found))
    }

    fn any_label(&self, found: &mut dyn FnMut(&str, &str) -> bool) -> bool {
        self.labels.iter().any(|(key, value)| found(key, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::{EsoSyncState, ReadyCount, RowLabels, Severity, StoreRefRow};
    use crate::{Kind, ObjectKey};

    fn pod(name: &str, status: &str, labels: &[(&str, &str)]) -> PodRow {
        PodRow {
            key: ObjectKey::namespaced(Kind::Pod, "payments", name),
            ready: ReadyCount { ready: 1, total: 2 },
            status: status.to_string(),
            severity: Severity::Healthy,
            restarts: 12,
            last_restart_at: None,
            node: Some("kind-worker".to_string()),
            created_at: 0,
            labels: RowLabels::from_pairs(labels.iter().copied()),
            meters: Default::default(),
            deleted: false,
        }
    }

    #[test]
    fn ascii_search_ignores_case() {
        assert!(contains_ignoring_case("CrashLoopBackOff", "crash"));
        assert!(contains_ignoring_case("CrashLoopBackOff", "loopback"));
        assert!(!contains_ignoring_case("Running", "crash"));
        assert!(contains_ignoring_case("anything", ""));
        assert!(!contains_ignoring_case("ab", "abc"));
    }

    #[test]
    fn unicode_search_lowercases_the_text() {
        assert!(contains_ignoring_case("ÉchecDémarrage", "échec"));
        assert!(contains_ignoring_case(
            "ÉchecDémarrage",
            &"DÉMARRAGE".to_lowercase()
        ));
        assert!(!contains_ignoring_case("ÉchecDémarrage", "echec"));
        assert!(!contains_ignoring_case("payments", "ü"));
        assert!(equals_ignoring_case("Équipe", "équipe"));
        assert!(!equals_ignoring_case("équipes", "équipe"));
    }

    #[test]
    fn terms_are_anded_and_a_label_term_matches_exactly() {
        let api = pod(
            "api-7f9",
            "CrashLoopBackOff",
            &[("app", "API"), ("tier", "")],
        );
        let matches = |text: &str| SearchQuery::parse(text).matches(&api);
        // Name, namespace, status, node, ready count, restarts: substrings, any case.
        for text in ["API-7", "pay", "crashloop", "worker", "1/2", "12"] {
            assert!(matches(text), "{text}");
        }
        // Every term must match.
        assert!(matches("  api   PAYMENTS crash "));
        assert!(!matches("api web"));
        // `key=value`: the label, exactly, any case; `key=` an empty value.
        assert!(matches("app=api"));
        assert!(matches("APP=Api tier="));
        assert!(!matches("app=ap"), "a value matches whole");
        assert!(!matches("ap=api"), "a key matches whole");
        assert!(!matches("tier=web"));
        // A plain term is a label key (whole), never a part of a key or a value.
        assert!(matches("tier"));
        assert!(!matches("tie"));
        let web = pod("web-1", "Running", &[("app", "frontend")]);
        assert!(!SearchQuery::parse("frontend").matches(&web));
        // A term that starts with `=` is plain text.
        assert!(!SearchQuery::parse("=api").matches(&api));
        // No term: every row.
        let empty = SearchQuery::parse("   ");
        assert!(empty.is_empty() && empty.matches(&web));
    }

    #[test]
    fn an_external_secret_and_a_generic_row_read_their_cells() {
        let mut secret = ExternalSecretRow {
            key: ObjectKey::namespaced(Kind::ExternalSecret, "shop", "db-creds"),
            store: StoreRefRow {
                kind: "ClusterSecretStore".to_string(),
                name: "vault-prod".to_string(),
            },
            state: EsoSyncState::Late,
            severity: Severity::Warning,
            last_success_at: Some(5),
            failing_since: None,
            labels: RowLabels::from_pairs([("team", "shop")]),
            deleted: false,
        };
        let matches = |text: &str| SearchQuery::parse(text).matches(&secret);
        assert!(matches("vault late db"));
        assert!(matches("team=shop"));
        assert!(!matches("synced"));
        // The words the table shows for the states (French here): a term held by the
        // word of its state matches, any case, with the catalog-free name still read.
        let french = ShownWords::new(
            EsoSyncState::ALL
                .into_iter()
                .zip(["En échec", "En retard", "Synchronisé", "Inconnu"])
                .map(|(state, word)| (state.name(), word)),
        );
        let shown = |text: &str| SearchQuery::parse_with(text, &french).matches(&secret);
        for text in ["retard", "EN RETARD", "en", "late", "db retard"] {
            assert!(shown(text), "{text}");
        }
        for text in ["échec", "synchronisé", "retard web"] {
            assert!(!shown(text), "{text}");
        }
        assert!(
            !matches("retard"),
            "without the words, the French word is unknown"
        );
        secret.state = EsoSyncState::Failing;
        assert!(SearchQuery::parse_with("ÉCHEC", &french).matches(&secret));

        let mut row = GenericRow {
            key: ObjectKey::cluster(Kind::Pod, "node-a"),
            uid: None,
            resource_version: None,
            cells: vec![
                CellValue::Text("node-a".to_string()),
                CellValue::Integer(-3),
                CellValue::Bool(true),
                CellValue::Number(0.5),
                CellValue::Date(1_700_000_000_000),
                CellValue::Text("10.0.3.7".to_string()),
            ],
            primary_cells: 2,
            created_at: None,
            deleting_at: None,
            severity: Severity::Healthy,
            marks: crate::view::ViewMarks::NONE,
            labels: vec![("kubernetes.io/os".to_string(), "linux".to_string())],
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        };
        let matches = |row: &GenericRow, text: &str| SearchQuery::parse(text).matches(row);
        // Every cell, shown by default or not; a time is never read.
        for text in ["-3", "TRUE", "0.5", "10.0.3", "kubernetes.io/os=Linux"] {
            assert!(matches(&row, text), "{text}");
        }
        assert!(!matches(&row, "1700000000000"));
        row.labels.clear();
        assert!(!matches(&row, "kubernetes.io/os"));
    }
}
