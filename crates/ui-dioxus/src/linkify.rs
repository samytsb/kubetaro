//! Object names in raw messages, as links ("couldn't find key password in Secret
//! `payments/db-credentials`"): a shared helper for the peek and, later, the detail.
//!
//! A reference is linked only when it names an object the app holds in its caches
//! ([`Lookup::holds`]), and only when it is not ambiguous:
//!
//! - a kind word followed by a name: `Secret payments/db-credentials`, `secret
//!   "db-credentials"` (the kind word is the name of a kind the app knows, in any case;
//!   a quoted name is read without its quotes); a bare name is resolved in the
//!   namespace of the object the message belongs to, then cluster-wide;
//! - a `namespace/name` alone, when exactly one kind was named before it in the same
//!   sentence (two kinds: no link).
//!
//! Everything else stays plain text, so a message that names nothing the app knows is
//! drawn as it is. The helper is pure: it never asks for anything.

use kd_api::{Kind, ObjectKey};

/// A piece of a message: text, or a link to an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Plain text.
    Text(String),
    /// The name of an object the app holds, as written in the message.
    Link {
        /// The text of the link.
        text: String,
        /// The object.
        key: ObjectKey,
    },
}

/// What the helper may know: the kinds by their name, and the objects in the caches.
pub trait Lookup {
    /// The kind whose name is `word` (`Secret`, `ConfigMap`, `PersistentVolumeClaim`),
    /// in any case.
    fn kind_of(&self, word: &str) -> Option<Kind>;
    /// Whether the app holds `key` in its caches.
    fn holds(&self, key: &ObjectKey) -> bool;
}

/// One word of a message and where it is.
#[derive(Debug, Clone, Copy)]
struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// Splits `text` into words: runs of characters that can be part of a kind or a name
/// (letters, digits, `-`, `.`, `/`, `_`, `:` and quotes).
fn words(text: &str) -> Vec<Word<'_>> {
    let is_word =
        |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | '/' | '_' | ':' | '"' | '\'');
    let mut list = Vec::new();
    let mut start = None;
    for (index, c) in text.char_indices() {
        match (is_word(c), start) {
            (true, None) => start = Some(index),
            (false, Some(from)) => {
                list.push(Word {
                    text: &text[from..index],
                    start: from,
                    end: index,
                });
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        list.push(Word {
            text: &text[from..],
            start: from,
            end: text.len(),
        });
    }
    list
}

/// The name a word holds, without surrounding quotes and trailing punctuation, with
/// where it sits in the word; `None` when it is not a Kubernetes name (DNS-1123
/// labels and subdomains, with one `/` for `namespace/name`).
fn name_in(word: &Word<'_>) -> Option<(usize, usize)> {
    let raw = word.text;
    let trimmed_start = raw.len() - raw.trim_start_matches(['"', '\'']).len();
    let rest = &raw[trimmed_start..];
    let core = rest.trim_end_matches(['"', '\'', '.', ':', ',', ';']);
    if core.is_empty() || core.matches('/').count() > 1 {
        return None;
    }
    let valid = |part: &str| {
        !part.is_empty()
            && part.len() <= 253
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'))
            && part.starts_with(|c: char| c.is_ascii_alphanumeric())
            && part.ends_with(|c: char| c.is_ascii_alphanumeric())
    };
    if !core.split('/').all(valid) {
        return None;
    }
    let start = word.start + trimmed_start;
    Some((start, start + core.len()))
}

/// Whether a word ends a sentence (`.`, `!`, `?` or `;` at its end).
fn ends_sentence(text: &str, word: &Word<'_>) -> bool {
    let after = text[word.end..].chars().next();
    let last = word.text.chars().last();
    matches!(last, Some('.' | ';')) && after.is_none_or(char::is_whitespace)
        || matches!(after, Some('!' | '?' | ';' | '\n'))
}

/// The key a name of `kind` stands for: `namespace/name` as written, a bare name in
/// `namespace` (then cluster-wide), when the app holds it.
fn resolve(
    name: &str,
    kind: Kind,
    namespace: Option<&str>,
    lookup: &dyn Lookup,
) -> Option<ObjectKey> {
    if let Some((space, object)) = name.split_once('/') {
        let key = ObjectKey::namespaced(kind, space, object);
        return lookup.holds(&key).then_some(key);
    }
    let candidates = namespace
        .map(|namespace| ObjectKey::namespaced(kind, namespace, name))
        .into_iter()
        .chain(std::iter::once(ObjectKey {
            kind,
            namespace: None,
            name: name.to_string(),
        }));
    candidates.into_iter().find(|key| lookup.holds(key))
}

/// The pieces of `text`, the message of an object of `namespace`: its references to
/// objects the app holds are links, the rest text.
pub fn linkify(text: &str, namespace: Option<&str>, lookup: &dyn Lookup) -> Vec<Segment> {
    let words = words(text);
    let mut links: Vec<(usize, usize, ObjectKey)> = Vec::new();
    // The kinds named so far in the sentence.
    let mut named: Vec<Kind> = Vec::new();
    let mut index = 0;
    while index < words.len() {
        let word = words[index];
        let bare = word.text.trim_matches(['"', '\'', '.', ':', ',', ';']);
        if let Some(kind) = lookup.kind_of(bare) {
            if !named.contains(&kind) {
                named.push(kind);
            }
            // The next word, right after one space: the name of an object of that kind.
            if let Some(next) = words.get(index + 1)
                && &text[word.end..next.start] == " "
                && let Some((start, end)) = name_in(next)
                && let Some(key) = resolve(&text[start..end], kind, namespace, lookup)
            {
                links.push((start, end, key));
                index += 2;
                if ends_sentence(text, next) {
                    named.clear();
                }
                continue;
            }
        } else if let ([kind], Some((start, end))) = (named.as_slice(), name_in(&word))
            && text[start..end].contains('/')
            && let Some(key) = resolve(&text[start..end], *kind, namespace, lookup)
        {
            links.push((start, end, key));
        }
        if ends_sentence(text, &word) {
            named.clear();
        }
        index += 1;
    }
    let mut segments = Vec::new();
    let mut at = 0;
    for (start, end, key) in links {
        if start > at {
            segments.push(Segment::Text(text[at..start].to_string()));
        }
        segments.push(Segment::Link {
            text: text[start..end].to_string(),
            key,
        });
        at = end;
    }
    if at < text.len() || segments.is_empty() {
        segments.push(Segment::Text(text[at..].to_string()));
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::resources::ResourceId;

    struct Held(Vec<ObjectKey>);

    impl Lookup for Held {
        fn kind_of(&self, word: &str) -> Option<Kind> {
            match word.to_ascii_lowercase().as_str() {
                "secret" => Some(Kind::Secret),
                "configmap" => Some(Kind::ConfigMap),
                "pod" => Some(Kind::Pod),
                "node" => Some(Kind::Resource(ResourceId::of("", "nodes"))),
                _ => None,
            }
        }
        fn holds(&self, key: &ObjectKey) -> bool {
            self.0.contains(key)
        }
    }

    fn held() -> Held {
        Held(vec![
            ObjectKey::namespaced(Kind::Secret, "payments", "db-credentials"),
            ObjectKey::namespaced(Kind::ConfigMap, "payments", "app-config"),
            ObjectKey {
                kind: Kind::Resource(ResourceId::of("", "nodes")),
                namespace: None,
                name: "kwok-node-1".to_string(),
            },
        ])
    }

    fn links(segments: &[Segment]) -> Vec<(&str, &ObjectKey)> {
        segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Link { text, key } => Some((text.as_str(), key)),
                Segment::Text(_) => None,
            })
            .collect()
    }

    fn text_of(segments: &[Segment]) -> String {
        segments
            .iter()
            .map(|segment| match segment {
                Segment::Text(text) | Segment::Link { text, .. } => text.as_str(),
            })
            .collect()
    }

    #[test]
    fn a_kind_and_its_name_link_the_object_the_app_holds() {
        let message = "couldn't find key password in Secret payments/db-credentials";
        let segments = linkify(message, Some("payments"), &held());
        assert_eq!(text_of(&segments), message, "the text is unchanged");
        assert_eq!(
            links(&segments),
            [(
                "payments/db-credentials",
                &ObjectKey::namespaced(Kind::Secret, "payments", "db-credentials")
            )]
        );
        // kubelet words: a lowercase kind and a quoted name, in the object's namespace.
        let segments = linkify(
            "configmap \"app-config\" not found",
            Some("payments"),
            &held(),
        );
        assert_eq!(links(&segments).len(), 1);
        assert_eq!(links(&segments)[0].0, "app-config");
        // A cluster-scoped object.
        let segments = linkify("Scheduled on node kwok-node-1.", Some("web"), &held());
        assert_eq!(links(&segments)[0].0, "kwok-node-1");
    }

    #[test]
    fn what_the_app_does_not_hold_or_cannot_tell_stays_plain() {
        let held = held();
        for message in [
            // Not in the caches.
            "secret \"other\" not found",
            // No kind before the name.
            "payments/db-credentials is missing",
            // Two kinds named in the sentence: the name alone is ambiguous.
            "Secret and ConfigMap differ: payments/db-credentials",
            // Not a Kubernetes name.
            "Secret Payments/DB",
            "",
        ] {
            let segments = linkify(message, Some("payments"), &held);
            assert!(links(&segments).is_empty(), "{message}");
            assert_eq!(text_of(&segments), message);
        }
        // One kind earlier in the sentence: its namespace/name links.
        let segments = linkify(
            "the Secret is read from payments/db-credentials by the app",
            None,
            &held,
        );
        assert_eq!(links(&segments).len(), 1);
        // A new sentence forgets the kinds of the previous one.
        let segments = linkify(
            "the Secret is fine. Read payments/db-credentials again",
            None,
            &held,
        );
        assert!(links(&segments).is_empty());
    }
}
