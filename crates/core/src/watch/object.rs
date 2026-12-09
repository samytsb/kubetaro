//! The few fields the watcher reads from raw JSON: the `kind`, `uid` and
//! `resourceVersion` of an object, the envelope of a watch line, the head of a list
//! page and the code of an error `Status` (objects stay raw JSON,
//! the engine decoders do the decoding).
//!
//! Every type here borrows or skips what it does not need: an annotation of 1 MB, or the
//! `data` of a Secret that a misbehaving server sent in full, is scanned but never
//! copied.

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::live::RawObject;

/// What the watcher needs to know about an object: who it is and which version it is.
/// kube-runtime gets the same from `ResourceExt`.
pub trait WatchedObject {
    /// `metadata.uid`, when present.
    fn uid(&self) -> Option<String>;

    /// `metadata.resourceVersion`, when present and not empty.
    fn resource_version(&self) -> Option<String>;
}

impl WatchedObject for RawObject {
    fn uid(&self) -> Option<String> {
        ObjectHead::parse(self.json().as_bytes())
            .ok()
            .and_then(|head| head.uid().map(str::to_string))
    }

    fn resource_version(&self) -> Option<String> {
        ObjectHead::parse(self.json().as_bytes())
            .ok()
            .and_then(|head| head.resource_version().map(str::to_string))
    }
}

/// The head of one object: `kind` and a few `metadata` fields.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ObjectHead {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    metadata: Option<HeadMetadata>,
}

/// The `metadata` fields of [`ObjectHead`].
#[derive(Debug, Default, Deserialize)]
struct HeadMetadata {
    #[serde(default)]
    uid: Option<String>,
    #[serde(default, rename = "resourceVersion")]
    resource_version: Option<String>,
    #[serde(default)]
    annotations: Option<BookmarkAnnotations>,
}

/// The only annotation the watcher reads, `k8s.io/initial-events-end` (it marks the
/// bookmark that ends the initial events of a streaming list); every other one is
/// skipped.
#[derive(Debug, Default, Deserialize)]
struct BookmarkAnnotations {
    #[serde(default, rename = "k8s.io/initial-events-end")]
    initial_events_end: Option<String>,
}

impl ObjectHead {
    /// Reads the head of `json`.
    pub(crate) fn parse(json: &[u8]) -> Result<ObjectHead, serde_json::Error> {
        serde_json::from_slice(json)
    }

    /// `kind`, when present.
    pub(crate) fn kind(&self) -> Option<&str> {
        self.kind.as_deref()
    }

    /// `metadata.uid`, when present.
    pub(crate) fn uid(&self) -> Option<&str> {
        self.metadata.as_ref()?.uid.as_deref()
    }

    /// `metadata.resourceVersion`, when present and not empty.
    pub(crate) fn resource_version(&self) -> Option<&str> {
        self.metadata
            .as_ref()?
            .resource_version
            .as_deref()
            .filter(|version| !version.is_empty())
    }

    /// Whether this is the bookmark that ends the initial events of a streaming list.
    pub(crate) fn ends_initial_events(&self) -> bool {
        self.metadata
            .as_ref()
            .and_then(|metadata| metadata.annotations.as_ref())
            .and_then(|annotations| annotations.initial_events_end.as_deref())
            == Some("true")
    }
}

/// One line of a watch body: `{"type": "...", "object": {...}}`.
#[derive(Debug, Deserialize)]
pub(crate) struct WatchLine<'a> {
    /// `ADDED`, `MODIFIED`, `DELETED`, `BOOKMARK` or `ERROR`.
    #[serde(rename = "type")]
    pub(crate) event_type: String,
    /// The object, still raw (a `Status` for `ERROR`).
    #[serde(borrow)]
    pub(crate) object: &'a RawValue,
}

impl<'a> WatchLine<'a> {
    /// Reads a watch line.
    pub(crate) fn parse(line: &'a [u8]) -> Result<WatchLine<'a>, serde_json::Error> {
        serde_json::from_slice(line)
    }
}

/// The code of a `Status` object (an `ERROR` event or an error body). The message is
/// never read: it may quote request data.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct StatusHead {
    #[serde(default)]
    pub(crate) code: Option<u16>,
}

impl StatusHead {
    /// Reads the code of a `Status`.
    pub(crate) fn parse(json: &[u8]) -> Result<StatusHead, serde_json::Error> {
        serde_json::from_slice(json)
    }
}

/// The head of a list page: its `kind` only. `items` is skipped, so that a metadata
/// list can be checked before any item is copied.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListHead {
    #[serde(default)]
    kind: Option<String>,
}

/// `metadata` of a list.
#[derive(Debug, Default, Deserialize)]
struct ListMetadata {
    #[serde(default, rename = "resourceVersion")]
    resource_version: Option<String>,
    #[serde(default, rename = "continue")]
    continue_token: Option<String>,
}

impl ListHead {
    /// Reads the head of a list body.
    pub(crate) fn parse(json: &[u8]) -> Result<ListHead, serde_json::Error> {
        serde_json::from_slice(json)
    }

    /// `kind`, when present.
    pub(crate) fn kind(&self) -> Option<&str> {
        self.kind.as_deref()
    }
}

/// One page of a paginated LIST.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListPage {
    #[serde(default)]
    metadata: Option<ListMetadata>,
    #[serde(default)]
    items: Option<Vec<Box<RawValue>>>,
}

impl ListPage {
    /// Reads a list body; each item stays raw JSON.
    pub(crate) fn parse(json: &[u8]) -> Result<ListPage, serde_json::Error> {
        serde_json::from_slice(json)
    }

    /// `metadata.resourceVersion`, when present and not empty.
    pub(crate) fn resource_version(&self) -> Option<String> {
        self.metadata
            .as_ref()?
            .resource_version
            .clone()
            .filter(|version| !version.is_empty())
    }

    /// `metadata.continue`, when present and not empty.
    pub(crate) fn continue_token(&self) -> Option<String> {
        self.metadata
            .as_ref()?
            .continue_token
            .clone()
            .filter(|token| !token.is_empty())
    }

    /// The items, in order, still raw.
    pub(crate) fn items(&self) -> &[Box<RawValue>] {
        self.items.as_deref().unwrap_or_default()
    }

    /// The items, in order.
    pub(crate) fn into_items(self) -> Vec<Box<RawValue>> {
        self.items.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads_read_kind_uid_and_resource_version() {
        let json = br#"{"kind":"PartialObjectMetadata","metadata":{"name":"a","uid":"u-1","resourceVersion":"42","annotations":{"big":"kd-witness"}}}"#;
        let head = ObjectHead::parse(json).unwrap();
        assert_eq!(head.kind(), Some("PartialObjectMetadata"));
        assert_eq!(head.uid(), Some("u-1"));
        assert_eq!(head.resource_version(), Some("42"));
        assert!(!head.ends_initial_events());
        assert!(!format!("{head:?}").contains("kd-witness"));

        let object = RawObject::from_json(std::str::from_utf8(json).unwrap()).unwrap();
        assert_eq!(object.uid().as_deref(), Some("u-1"));
        assert_eq!(object.resource_version().as_deref(), Some("42"));
    }

    #[test]
    fn the_end_of_initial_events_is_recognised() {
        let json = br#"{"kind":"Pod","metadata":{"resourceVersion":"9","annotations":{"k8s.io/initial-events-end":"true"}}}"#;
        assert!(ObjectHead::parse(json).unwrap().ends_initial_events());
    }

    #[test]
    fn empty_versions_and_tokens_are_absent() {
        let page = ListPage::parse(
            br#"{"kind":"PodList","metadata":{"resourceVersion":"","continue":""},"items":null}"#,
        )
        .unwrap();
        assert_eq!(page.resource_version(), None);
        assert_eq!(page.continue_token(), None);
        assert!(page.into_items().is_empty());
    }

    #[test]
    fn a_list_head_skips_the_items() {
        let head =
            ListHead::parse(br#"{"kind":"SecretList","items":[{"data":{"k":"kd-witness"}}]}"#)
                .unwrap();
        assert_eq!(head.kind(), Some("SecretList"));
        assert!(!format!("{head:?}").contains("kd-witness"));
    }
}
