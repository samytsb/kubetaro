//! The matcher of the command palette: the best objects of the host index for what the
//! user typed, on the UI thread, with the chars to highlight.
//!
//! Rules:
//! - without case and without accents: the query is folded one char at a time, as the index
//!   keys are ([`kd_shell::palette::match_key`]), so a key has as many chars as its name;
//! - the rank, best first: the whole name ([`Rank::Exact`]), its start
//!   ([`Rank::Prefix`]), the start of a word after `-` `.` `/` `_` or a space
//!   ([`Rank::WordStart`]), anywhere ([`Rank::Substring`]), then the query chars in
//!   order with gaps ([`Rank::Subsequence`]);
//! - ties: the most severe first (failing), then the name, then the kind and namespace;
//! - highlight ranges are char indices (start, end exclusive) of the name, never byte
//!   offsets, so that a name with accents or CJK is cut at char boundaries;
//! - one pass over the flat index, a bounded list of the best ones: no allocation per
//!   entry; the ranges are computed for the kept entries only.

use std::cmp::Ordering;

use kd_shell::palette::{PaletteEntry, match_key};

/// How a query matches a name, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rank {
    /// The whole name.
    Exact,
    /// The start of the name.
    Prefix,
    /// The start of a word of the name (after `-` `.` `/` `_` or a space).
    WordStart,
    /// Anywhere in the name.
    Substring,
    /// Every char of the query, in order, with gaps.
    Subsequence,
}

/// A match: its rank and the char ranges of the name to highlight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The rank.
    pub rank: Rank,
    /// Char ranges (start, end exclusive), in order, never overlapping or touching.
    pub ranges: Vec<(usize, usize)>,
}

/// One entry of the index kept for a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The position of the entry in the index.
    pub entry: usize,
    /// How it matched.
    pub hit: Hit,
}

/// The query as the keys are: trimmed, folded one char at a time.
pub fn normalize(query: &str) -> String {
    match_key(query.trim())
}

/// Whether the byte before `at` in `key` starts a word: `at` is 0, or the byte before
/// is a separator. Separators are ASCII, so the byte test is safe in UTF-8.
fn at_word_start(key: &str, at: usize) -> bool {
    at == 0
        || matches!(
            key.as_bytes().get(at - 1),
            Some(b'-' | b'.' | b'/' | b'_' | b' ')
        )
}

/// The rank of `key` for `query` (both normalized), and the byte offset of the
/// substring the rank is about (0 for a subsequence). `None`: no match. An empty query
/// matches nothing.
fn rank_at(key: &str, query: &str) -> Option<(Rank, usize)> {
    // Every match keeps the chars of the query in order: a query longer in bytes than
    // the key cannot match.
    if query.is_empty() || query.len() > key.len() {
        return None;
    }
    if key == query {
        return Some((Rank::Exact, 0));
    }
    if key.starts_with(query) {
        return Some((Rank::Prefix, 0));
    }
    let mut first = None;
    for (at, _) in key.match_indices(query) {
        if at_word_start(key, at) {
            return Some((Rank::WordStart, at));
        }
        if first.is_none() {
            first = Some(at);
        }
    }
    if let Some(at) = first {
        return Some((Rank::Substring, at));
    }
    is_subsequence(key, query).then_some((Rank::Subsequence, 0))
}

/// Whether every char of `query` is in `key`, in order.
fn is_subsequence(key: &str, query: &str) -> bool {
    let mut wanted = query.chars();
    let mut next = wanted.next();
    for letter in key.chars() {
        match next {
            None => return true,
            Some(want) if want == letter => next = wanted.next(),
            Some(_) => {}
        }
    }
    next.is_none()
}

/// The rank of `key` for `query` (both normalized).
pub fn rank(key: &str, query: &str) -> Option<Rank> {
    rank_at(key, query).map(|(rank, _)| rank)
}

/// The rank of `key` for `query` (both normalized) and the char ranges to highlight.
pub fn hit(key: &str, query: &str) -> Option<Hit> {
    let (rank, at) = rank_at(key, query)?;
    let ranges = match rank {
        Rank::Subsequence => subsequence_ranges(key, query),
        _ => {
            let start = key[..at].chars().count();
            vec![(start, start + query.chars().count())]
        }
    };
    Some(Hit { rank, ranges })
}

/// The chars of `key` a greedy, leftmost walk of `query` lands on, as merged char
/// ranges.
fn subsequence_ranges(key: &str, query: &str) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut wanted = query.chars().peekable();
    for (position, letter) in key.chars().enumerate() {
        let Some(want) = wanted.peek() else {
            break;
        };
        if *want != letter {
            continue;
        }
        wanted.next();
        match ranges.last_mut() {
            Some(last) if last.1 == position => last.1 = position + 1,
            _ => ranges.push((position, position + 1)),
        }
    }
    ranges
}

/// A candidate of the bounded list: its rank and entry.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    rank: Rank,
    entry: usize,
}

/// The order of the palette: rank, then the most severe, then name, kind and
/// namespace.
fn order(entries: &[PaletteEntry], first: Candidate, second: Candidate) -> Ordering {
    let (a, b) = (&entries[first.entry], &entries[second.entry]);
    first
        .rank
        .cmp(&second.rank)
        .then_with(|| b.severity.cmp(&a.severity))
        .then_with(|| a.key.name.cmp(&b.key.name))
        .then_with(|| a.key.kind.cmp(&b.key.kind))
        .then_with(|| a.key.namespace.cmp(&b.key.namespace))
}

/// The best `limit` entries of `entries` for `query` (normalized: [`normalize`]), best
/// first, with their highlight ranges. An empty query gives nothing.
pub fn best(entries: &[PaletteEntry], query: &str, limit: usize) -> Vec<Found> {
    if query.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut kept: Vec<Candidate> = Vec::with_capacity(limit + 1);
    for (position, entry) in entries.iter().enumerate() {
        let Some(rank) = rank(&entry.match_key, query) else {
            continue;
        };
        let candidate = Candidate {
            rank,
            entry: position,
        };
        if kept.len() == limit
            && let Some(worst) = kept.last()
            && order(entries, candidate, *worst) != Ordering::Less
        {
            continue;
        }
        let at = kept.partition_point(|kept| order(entries, *kept, candidate) == Ordering::Less);
        kept.insert(at, candidate);
        kept.truncate(limit);
    }
    kept.into_iter()
        .filter_map(|candidate| {
            let hit = hit(&entries[candidate.entry].match_key, query)?;
            Some(Found {
                entry: candidate.entry,
                hit,
            })
        })
        .collect()
}

/// The char segments of `name` cut at the highlight `ranges`: (text, highlighted).
pub fn segments(name: &str, ranges: &[(usize, usize)]) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for (position, letter) in name.chars().enumerate() {
        let lit = ranges
            .iter()
            .any(|(start, end)| (*start..*end).contains(&position));
        match out.last_mut() {
            Some((text, last)) if *last == lit => text.push(letter),
            _ => out.push((letter.to_string(), lit)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::rows::Severity;
    use kd_api::{Kind, ObjectKey};

    fn entry(kind: Kind, namespace: &str, name: &str, severity: Severity) -> PaletteEntry {
        PaletteEntry::new(
            ObjectKey::namespaced(kind, namespace, name),
            String::new(),
            severity,
        )
    }

    fn names(entries: &[PaletteEntry], found: &[Found]) -> Vec<String> {
        found
            .iter()
            .map(|found| entries[found.entry].key.name.clone())
            .collect()
    }

    #[test]
    fn ranks_go_exact_prefix_word_start_substring_subsequence() {
        assert_eq!(rank("db-cred", "db-cred"), Some(Rank::Exact));
        assert_eq!(rank("db-credentials", "db-cred"), Some(Rank::Prefix));
        assert_eq!(
            rank("payments-db-credentials", "db-cred"),
            Some(Rank::WordStart)
        );
        assert_eq!(rank("payments/db.cred", "db"), Some(Rank::WordStart));
        assert_eq!(rank("my_db", "db"), Some(Rank::WordStart));
        assert_eq!(rank("mongodb-0", "db"), Some(Rank::Substring));
        assert_eq!(rank("dashboard", "dbd"), Some(Rank::Subsequence));
        assert_eq!(rank("api", "apix"), None);
        assert_eq!(rank("api", ""), None);
        // A word start later in the name wins over an earlier plain substring.
        assert_eq!(rank("adbx-db", "db"), Some(Rank::WordStart));
    }

    #[test]
    fn a_label_is_found_without_its_accents_and_its_own_letters_are_marked() {
        for (label, query, marked) in [
            ("Problèmes", "problemes", "Problèmes"),
            ("Problèmes", "PROBLÈME", "Problème"),
            ("Tous les événements", "evenem", "événem"),
            ("Übersicht der Größe", "gro", "Grö"),
        ] {
            let hit = hit(&normalize(label), &normalize(query)).expect(label);
            assert_ne!(hit.rank, Rank::Subsequence, "{label}");
            let lit: Vec<String> = segments(label, &hit.ranges)
                .into_iter()
                .filter_map(|(text, lit)| lit.then_some(text))
                .collect();
            assert_eq!(lit, [marked], "{label}");
        }
    }

    #[test]
    fn best_ranks_then_breaks_ties_by_severity_then_name() {
        let entries = vec![
            entry(Kind::Pod, "web", "payments-db-0", Severity::Healthy),
            entry(
                Kind::Secret,
                "payments",
                "db-credentials",
                Severity::Unknown,
            ),
            entry(
                Kind::ExternalSecret,
                "payments",
                "db-credentials",
                Severity::Failing,
            ),
            entry(
                Kind::Secret,
                "reporting",
                "db-credentials-ro",
                Severity::Healthy,
            ),
            entry(Kind::Pod, "web", "mongodb-0", Severity::Failing),
            entry(Kind::Pod, "web", "db", Severity::Healthy),
            entry(Kind::Pod, "web", "d-a-b", Severity::Failing),
        ];
        let found = best(&entries, &normalize("DB"), 10);
        assert_eq!(
            names(&entries, &found),
            [
                "db",
                // Prefix: the failing ExternalSecret before the Secret of the same name,
                // then by name.
                "db-credentials",
                "db-credentials",
                "db-credentials-ro",
                "payments-db-0",
                "mongodb-0",
                "d-a-b",
            ]
        );
        assert_eq!(entries[found[1].entry].key.kind, Kind::ExternalSecret);
        assert_eq!(found[0].hit.rank, Rank::Exact);
        assert_eq!(found[4].hit.rank, Rank::WordStart);
        assert_eq!(found[5].hit.rank, Rank::Substring);
        assert_eq!(found[6].hit.rank, Rank::Subsequence);
        // Bounded: the best ones only, in the same order.
        let three = best(&entries, "db", 3);
        assert_eq!(names(&entries, &three), names(&entries, &found[..3]));
        assert!(best(&entries, "", 8).is_empty());
    }

    #[test]
    fn highlight_ranges_are_chars_even_with_accents_and_cjk() {
        assert_eq!(
            hit("db-credentials", "db-cred").map(|hit| hit.ranges),
            Some(vec![(0, 7)])
        );
        // "été" is 3 chars, 5 bytes: the range of "api" after it starts at char 4.
        let name = "Été-API-π";
        let key = match_key(name);
        let found = hit(&key, &normalize("api")).expect("a match");
        assert_eq!(found.rank, Rank::WordStart);
        assert_eq!(found.ranges, vec![(4, 7)]);
        assert_eq!(
            segments(name, &found.ranges),
            vec![
                ("Été-".to_string(), false),
                ("API".to_string(), true),
                ("-π".to_string(), false),
            ]
        );
        // A subsequence over multibyte chars: 日 and 本 are 3 bytes each.
        let found = hit("日x本-ü", "日本ü").expect("a match");
        assert_eq!(found.rank, Rank::Subsequence);
        assert_eq!(found.ranges, vec![(0, 1), (2, 3), (4, 5)]);
        // Adjacent matched chars merge into one range.
        let found = hit("abxcd", "abcd").expect("a match");
        assert_eq!(found.ranges, vec![(0, 2), (3, 5)]);
        // An uppercase query matches through the lowercased key.
        let key = match_key("ÜBER-Gateway");
        assert_eq!(rank(&key, &normalize("über")), Some(Rank::Prefix));
    }
}
