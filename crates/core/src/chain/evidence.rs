//! The evidence a chain may use to blame a Secret or a ConfigMap.
//!
//! A Secret or a ConfigMap is blamed only when a kubelet message
//! (`state.waiting.message`) or an Event about the Pod names it. `managedFields` alone
//! never proves that a key is absent.

use kd_api::{Kind, ObjectKey};

use crate::model::pod::{ContainerState, Pod};
use crate::model::{RawMessage, State, Sym};

use super::references::Reference;

/// Every message about one Pod, sanitized: kubelet messages first (init containers,
/// then regular containers), then Event messages, newest first.
#[derive(Debug, Clone, Default)]
pub(crate) struct PodEvidence<'a> {
    messages: Vec<&'a str>,
}

impl<'a> PodEvidence<'a> {
    /// Collects the messages of a Pod.
    pub fn collect(state: &'a State, pod_key: &ObjectKey, pod: &'a Pod) -> Self {
        let mut messages = Vec::new();
        let statuses = pod
            .init_container_statuses
            .iter()
            .chain(pod.container_statuses.iter());
        for status in statuses {
            if let ContainerState::Waiting {
                message: Some(message),
                ..
            } = &status.state
            {
                messages.push(message.as_str());
            }
        }
        for event in state.events_for(pod_key) {
            if let Some(message) = &event.message {
                messages.push(message.as_str());
            }
        }
        PodEvidence { messages }
    }

    /// Whether a message names the object of `reference`: the message names its kind
    /// ("secret", "configmap") and its name, or the volume that holds it.
    pub fn names_reference(&self, reference: &Reference) -> bool {
        self.messages
            .iter()
            .any(|message| message_names_reference(message, reference))
    }

    /// Whether a message names the object of `reference` and the key `key`.
    pub fn names_key(&self, reference: &Reference, key: &str) -> bool {
        self.messages
            .iter()
            .any(|message| message_names_reference(message, reference) && mentions(message, key))
    }
}

/// The raw text of an optional message, for a chain node.
pub(crate) fn raw_text(message: Option<&RawMessage>) -> Option<String> {
    message.map(|message| message.as_str().to_string())
}

/// The text of an optional reason (`SecretSyncedError`, `CreateContainerConfigError`),
/// for [`kd_api::chain::ChainNode::condition_reason`]: cleaned by the display sanitizer
/// (a reason is cluster text, like a message), `None` when absent or empty.
pub(crate) fn reason_text(reason: Option<&Sym>) -> Option<String> {
    let cleaned = kd_api::text::display_safe(reason?.as_str())
        .trim()
        .to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Whether `text` names the object of `reference`, in one of the forms of kubelet
/// messages and Events:
/// - the kind word, then the name: `secret "db" not found`, `couldn't find key password
///   in Secret payments/db`, `image pull secrets (regcred, other)`;
/// - the kind word anywhere, and the volume that holds the object:
///   `MountVolume.SetUp failed for volume "creds" : references non-existent secret key`.
///
/// The name must follow the kind word: a Secret named like its namespace is not named by
/// the `<namespace>/` prefix of another Secret.
fn message_names_reference(text: &str, reference: &Reference) -> bool {
    // ASCII lower case keeps every byte at its place, so positions found in `lower` are
    // valid in `text` too.
    let lower = text.to_ascii_lowercase();
    let kind_ends = kind_word_ends(&lower, reference.target.kind);
    let namespace = reference.target.namespace.as_deref();
    let name = reference.target.name.to_ascii_lowercase();
    let names_object = kind_ends
        .iter()
        .flat_map(|end| names_after(&lower[*end..]))
        .any(|candidate| is_target_name(candidate, namespace, &name));
    let names_volume = !kind_ends.is_empty()
        && reference
            .volume
            .as_ref()
            .is_some_and(|volume| names_volume(text, &lower, volume));
    names_object || names_volume
}

/// The words a kubelet message uses for a kind, in lower case, singular and plural.
fn kind_words(kind: Kind) -> [&'static str; 2] {
    match kind {
        Kind::ConfigMap => ["configmap", "configmaps"],
        _ => ["secret", "secrets"],
    }
}

/// The positions just after each whole-word occurrence of a kind word in `lower`.
fn kind_word_ends(lower: &str, kind: Kind) -> Vec<usize> {
    kind_words(kind)
        .iter()
        .flat_map(|word| whole_word_ends(lower, word))
        .collect()
}

/// The positions just after each occurrence of `word` in `text` that is a whole word.
fn whole_word_ends(text: &str, word: &str) -> Vec<usize> {
    let mut ends = Vec::new();
    if word.is_empty() {
        return ends;
    }
    let mut search_from = 0;
    while let Some(found) = text[search_from..].find(word) {
        let start = search_from + found;
        let end = start + word.len();
        if is_whole_word(text, start, end) {
            ends.push(end);
        }
        search_from = end;
    }
    ends
}

/// The names written right after a kind word: the next token (`"db"`, `payments/db`),
/// or every name of a list in parentheses (`(regcred, other)`).
///
/// `rest` is the text after the kind word. A `/` right after the word (`secret/db`) is
/// read like a space.
fn names_after(rest: &str) -> Vec<&str> {
    let rest = rest.strip_prefix('/').unwrap_or(rest).trim_start();
    if let Some(list) = rest.strip_prefix('(') {
        let inside = list.split(')').next().unwrap_or_default();
        return inside.split(',').map(trim_name).collect();
    }
    let token = rest.split_whitespace().next().unwrap_or_default();
    vec![trim_name(token)]
}

/// A token without the quotes and punctuation around it. Object names start and end
/// with a letter or a digit, so nothing of the name is lost.
fn trim_name(token: &str) -> &str {
    token.trim_matches(|character: char| !character.is_alphanumeric())
}

/// Whether `candidate` is `name`, alone or as `<namespace>/<name>` with the namespace of
/// the reference.
fn is_target_name(candidate: &str, namespace: Option<&str>, name: &str) -> bool {
    let without_namespace = match (candidate.split_once('/'), namespace) {
        (Some((prefix, rest)), Some(namespace)) if prefix == namespace => rest,
        _ => candidate,
    };
    without_namespace == name
}

/// Whether `text` names the volume `volume` in the form `volume "<volume>"`.
fn names_volume(text: &str, lower: &str, volume: &str) -> bool {
    whole_word_ends(lower, "volume").into_iter().any(|end| {
        text[end..]
            .trim_start()
            .strip_prefix('"')
            .and_then(|quoted| quoted.split_once('"'))
            .is_some_and(|(inside, _)| inside == volume)
    })
}

/// Whether `text` contains `word` as a whole name: the characters around it are not
/// letters, digits, `-`, `_`, nor a `.` inside a name (so `db` is not found in `db-0`
/// nor in `mydb`, and `config` is not found in `config.json`).
fn mentions(text: &str, word: &str) -> bool {
    !whole_word_ends(text, word).is_empty()
}

/// Whether `text[start..end]` is not glued to the name characters around it.
fn is_whole_word(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let first = text[start..].chars().next();
    let mut after_end = text[end..].chars();
    let after = after_end.next();
    let after_after = after_end.next();
    !is_name_character(before, first) && !is_name_character(after, after_after)
}

/// Whether `character` belongs to a name, knowing the character that follows it. A `.`
/// belongs to a name only when a letter or a digit follows it (`config.json`); a `.`
/// that ends a sentence does not.
fn is_name_character(character: Option<char>, next: Option<char>) -> bool {
    match character {
        Some('.') => next.is_some_and(char::is_alphanumeric),
        Some(character) => character.is_alphanumeric() || character == '-' || character == '_',
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kd_api::Code;

    use crate::model::Sym;

    fn secret_reference(name: &str, volume: Option<&str>) -> Reference {
        Reference {
            target: ObjectKey::namespaced(Kind::Secret, "payments", name),
            edge: Code::EdgeSecretKeyRef,
            key: Some(Sym::new("password")),
            container: None,
            volume: volume.map(Sym::new),
            optional: false,
        }
    }

    #[test]
    fn mentions_whole_names_only() {
        assert!(mentions("secret \"db\" not found", "db"));
        assert!(mentions(
            "couldn't find key password in Secret payments/db",
            "db"
        ));
        assert!(!mentions("pod db-0 failed", "db"));
        assert!(!mentions("mydb is down", "db"));
        assert!(mentions("db", "db"));
        assert!(!mentions("anything", ""));
    }

    #[test]
    fn a_dot_inside_a_key_is_part_of_the_key() {
        let message = "MountVolume.SetUp failed for volume \"creds\" : references non-existent secret key: config.json";
        assert!(!mentions(message, "config"));
        assert!(!mentions(message, "json"));
        assert!(mentions(message, "config.json"));
        assert!(mentions("missing key: config.", "config"));
        assert!(mentions(
            "key .dockerconfigjson is missing",
            ".dockerconfigjson"
        ));
    }

    #[test]
    fn a_reference_is_named_by_kind_and_name_or_volume() {
        let reference = secret_reference("db", Some("creds"));
        assert!(message_names_reference(
            "secret \"db\" not found",
            &reference
        ));
        assert!(message_names_reference(
            "MountVolume.SetUp failed for volume \"creds\" : references non-existent secret key: password",
            &reference
        ));
        assert!(!message_names_reference(
            "configmap \"db\" not found",
            &reference
        ));
        assert!(!message_names_reference(
            "container has runAsNonRoot and image will run as root",
            &reference
        ));
    }

    #[test]
    fn the_name_must_follow_the_kind_word() {
        let message = "couldn't find key password in Secret payments/db";
        assert!(message_names_reference(
            message,
            &secret_reference("db", None)
        ));
        assert!(!message_names_reference(
            message,
            &secret_reference("payments", None)
        ));
        assert!(!message_names_reference(
            "secret \"db\" not found in namespace payments",
            &secret_reference("payments", None)
        ));
        assert!(!message_names_reference(
            "secret \"db-0\" not found",
            &secret_reference("db", None)
        ));
        assert!(!message_names_reference(
            "the db secret is wrong",
            &secret_reference("db", None)
        ));
        assert!(message_names_reference(
            "secrets/db is forbidden",
            &secret_reference("db", None)
        ));
    }

    #[test]
    fn a_namespace_prefix_counts_only_for_the_pod_namespace() {
        let reference = secret_reference("db", None);
        assert!(message_names_reference(
            "couldn't find key password in Secret payments/db",
            &reference
        ));
        assert!(!message_names_reference(
            "couldn't find key password in Secret billing/db",
            &reference
        ));
    }

    #[test]
    fn a_list_of_pull_secrets_names_each_secret() {
        let message = "Unable to retrieve some image pull secrets (regcred, mirror); attempting to pull the image may not succeed.";
        assert!(message_names_reference(
            message,
            &secret_reference("regcred", None)
        ));
        assert!(message_names_reference(
            message,
            &secret_reference("mirror", None)
        ));
        assert!(!message_names_reference(
            message,
            &secret_reference("some", None)
        ));
    }

    #[test]
    fn the_volume_counts_only_in_its_quoted_form() {
        let reference = secret_reference("db", Some("creds"));
        assert!(!message_names_reference(
            "MountVolume.SetUp failed for volume \"other\" : references non-existent secret key: password",
            &reference
        ));
        assert!(!message_names_reference(
            "secret key missing for the creds volume",
            &reference
        ));
        assert!(!message_names_reference(
            "MountVolume.SetUp failed for volume \"creds\" : configmap \"settings\" not found",
            &reference
        ));
    }
}
