//! Secrets and ConfigMaps as sanitized metadata, and Events.
//!
//! # Secrets and ConfigMaps
//!
//! They arrive in the metadata-only form (`PartialObjectMetadata`).
//! [`check_metadata_response`] checks the `Content-Type` and the body `kind` of a
//! response before anything is decoded. The decoders check the `kind` and `apiVersion`
//! again, and never declare `data`, `stringData` or `binaryData`: serde skips those fields
//! without allocating them. Metadata goes through the single sanitizer
//! [`crate::model::wire::WireMeta`] (annotation values outside the allowlist are never
//! allocated, `kubectl.kubernetes.io/last-applied-configuration` is always dropped), and
//! key names come from `managedFields` ([`crate::model::wire::WireMeta::key_names`]:
//! union of `f:data`, `f:stringData` and `f:binaryData` across every manager).
//!
//! # Events
//!
//! [`decode_event`] keeps the involved object, type, reason, sanitized message, count and
//! times ([`crate::model::EventCompact`]). [`RecentEvents`] is the single gate through
//! which the Events received by the two Event watches enter and leave
//! [`crate::model::State::events`]: deduplicated (by key, hence by uid), the latest
//! [`crate::model::event::EVENTS_PER_OBJECT`] per object, under a global cap that evicts
//! the least recently updated Event first.
//! It keeps a small index entry per Event, never a second copy of it.
//! [`RecentEvents::events_for`] and [`crate::model::State::events_for`] attach Events to
//! their object.
//!
//! # Display
//!
//! [`display_safe`] removes control characters and bidi controls from any cluster text
//! before a renderer shows it.
//!
//! Depends only on [`crate::model`] and `kd-api`.

mod display;
mod events;
mod media_type;
mod metadata;
mod recent_events;

pub use display::{display_safe, is_unsafe_for_display};
pub use events::{decode_event, decode_event_list};
pub use media_type::{
    METADATA_API_VERSION, METADATA_KIND, METADATA_LIST_KIND, METADATA_MEDIA_TYPE,
    METADATA_OBJECT_MEDIA_TYPE, check_metadata_response,
};
pub use metadata::{
    decode_config_map_meta, decode_config_map_meta_list, decode_secret_meta,
    decode_secret_meta_list,
};
pub use recent_events::{EventInsertOutcome, EventInsertion, MAX_EVENTS_KEPT, RecentEvents};
