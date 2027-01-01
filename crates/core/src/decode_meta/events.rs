//! core/v1 Events.
//!
//! Kept: `involvedObject` (kind, namespace, name, uid), `type`, `reason`, `message`
//! (sanitized by [`RawMessage::sanitized`]), the count, the times and the version. Old Events use
//! `count`, `firstTimestamp` and `lastTimestamp`; Events written through
//! `events.k8s.io/v1` use `eventTime` and `series`. Both are read.

use kd_api::{Code, Kind, UnixMillis};
use serde::Deserialize;

use super::display::display_safe;
use crate::model::event::{EventType, InvolvedObject};
use crate::model::wire::{WireMeta, from_json, parse_time, split_list};
use crate::model::{DecodeError, DecodedList, EventCompact, Interner, RawMessage, Uid, Undecoded};

/// `kind` of one Event.
const EVENT_KIND: &str = "Event";

/// `kind` of a list of Events.
const EVENT_LIST_KIND: &str = "EventList";

/// `apiVersion` of core/v1 Events (`events.k8s.io/v1` Events have other fields).
const EVENT_API_VERSION: &str = "v1";

/// A core/v1 Event as sent by the API server, kept fields only.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireEvent {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    api_version: Option<String>,
    #[serde(default)]
    metadata: WireMeta,
    #[serde(default)]
    involved_object: WireInvolvedObject,
    #[serde(default, rename = "type")]
    event_type: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    count: Option<i64>,
    #[serde(default)]
    series: Option<WireEventSeries>,
    #[serde(default)]
    first_timestamp: Option<String>,
    #[serde(default)]
    last_timestamp: Option<String>,
    #[serde(default)]
    event_time: Option<String>,
}

/// `involvedObject`; `apiVersion`, `fieldPath` and `resourceVersion` are skipped.
#[derive(Debug, Default, Deserialize)]
struct WireInvolvedObject {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    namespace: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    uid: Option<String>,
}

/// `series` of an Event that repeats (`events.k8s.io/v1` writers).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireEventSeries {
    #[serde(default)]
    count: Option<i64>,
    #[serde(default)]
    last_observed_time: Option<String>,
}

/// Decodes one core/v1 Event.
///
/// A `kind` other than `Event` gives [`Code::DecodeUnexpectedKind`], an `apiVersion` other
/// than `v1` (an `events.k8s.io/v1` Event) gives [`Code::DecodeUnsupportedVersion`]. Both
/// may be missing (items of an `EventList`).
///
/// - count: `series.count`, else `count`, else 1 (zero and negative values are ignored);
/// - first time: the earliest of `firstTimestamp` and `eventTime`;
/// - last time: the latest of `lastTimestamp` and `series.lastObservedTime`, else
///   `eventTime`;
/// - `reason` loses its control and bidi characters ([`display_safe`]); an empty `reason`
///   or `message` is kept as `None`;
/// - `involvedObject.uid` is kept only when it is a UUID (kubelet writes the node name
///   there for Node Events).
pub fn decode_event(json: &str, interner: &mut Interner) -> Result<EventCompact, DecodeError> {
    let wire: WireEvent = from_json(json)?;
    convert_event(wire, interner)
}

/// Decodes an `EventList`. Items that fail are recorded in [`DecodedList::undecoded`]; the
/// others are kept. A list whose `kind` is not `EventList` or whose `apiVersion` is not
/// `v1` is refused as a whole.
pub fn decode_event_list(
    json: &str,
    interner: &mut Interner,
) -> Result<DecodedList<EventCompact>, DecodeError> {
    let list = split_list(json)?;
    check_header(
        list.kind.as_deref(),
        list.api_version.as_deref(),
        EVENT_LIST_KIND,
    )?;
    let mut decoded = DecodedList {
        items: Vec::with_capacity(list.items.len()),
        undecoded: Vec::new(),
        resource_version: list.metadata.resource_version.clone(),
    };
    for item in &list.items {
        let item_json = item.get();
        match decode_event(item_json, interner) {
            Ok(event) => decoded.items.push(event),
            Err(error) => decoded.undecoded.push(Undecoded::from_failure(
                Kind::Event,
                item_json,
                &error,
                interner,
            )),
        }
    }
    Ok(decoded)
}

/// Converts the wire Event into the compact one.
fn convert_event(wire: WireEvent, interner: &mut Interner) -> Result<EventCompact, DecodeError> {
    check_header(
        wire.kind.as_deref(),
        wire.api_version.as_deref(),
        EVENT_KIND,
    )?;
    // Fallible steps first, so that a failing Event interns as little as possible.
    let first_at = first_time(&wire)?;
    let last_at = last_time(&wire)?;
    let count = event_count(wire.count, wire.series.as_ref());
    let version =
        (wire.metadata.resource_version.as_deref()).and_then(|version| version.parse::<u64>().ok());
    let meta = wire.metadata.into_meta(interner)?;
    let involved = convert_involved(&wire.involved_object, interner);
    let event_type = convert_event_type(wire.event_type.as_deref(), interner);
    let reason =
        non_empty(wire.reason.as_deref()).map(|reason| interner.intern(&display_safe(reason)));
    let message = non_empty(wire.message.as_deref()).map(RawMessage::sanitized);
    Ok(EventCompact {
        meta,
        involved,
        event_type,
        reason,
        message,
        count,
        first_at,
        last_at,
        version,
    })
}

/// `kind` must be `expected_kind` and `apiVersion` must be `v1`, when they are present.
fn check_header(
    kind: Option<&str>,
    api_version: Option<&str>,
    expected_kind: &str,
) -> Result<(), DecodeError> {
    if kind.is_some_and(|kind| kind != expected_kind) {
        return Err(DecodeError::new(Code::DecodeUnexpectedKind, "kind"));
    }
    if api_version.is_some_and(|version| version != EVENT_API_VERSION) {
        return Err(DecodeError::new(
            Code::DecodeUnsupportedVersion,
            "apiVersion",
        ));
    }
    Ok(())
}

/// The earliest of `firstTimestamp` and `eventTime`.
fn first_time(wire: &WireEvent) -> Result<Option<UnixMillis>, DecodeError> {
    let first_timestamp = optional_time(wire.first_timestamp.as_deref(), "firstTimestamp")?;
    let event_time = optional_time(wire.event_time.as_deref(), "eventTime")?;
    Ok([first_timestamp, event_time].into_iter().flatten().min())
}

/// The latest of `lastTimestamp` and `series.lastObservedTime`, else `eventTime`.
fn last_time(wire: &WireEvent) -> Result<Option<UnixMillis>, DecodeError> {
    let last_timestamp = optional_time(wire.last_timestamp.as_deref(), "lastTimestamp")?;
    let last_observed = match &wire.series {
        Some(series) => optional_time(
            series.last_observed_time.as_deref(),
            "series.lastObservedTime",
        )?,
        None => None,
    };
    let latest = [last_timestamp, last_observed].into_iter().flatten().max();
    match latest {
        Some(time) => Ok(Some(time)),
        None => optional_time(wire.event_time.as_deref(), "eventTime"),
    }
}

/// Parses an optional timestamp; a missing or empty one gives `None`.
fn optional_time(text: Option<&str>, json_path: &str) -> Result<Option<UnixMillis>, DecodeError> {
    match non_empty(text) {
        Some(text) => parse_time(text, json_path).map(Some),
        None => Ok(None),
    }
}

/// `series.count`, else `count`, else 1.
fn event_count(count: Option<i64>, series: Option<&WireEventSeries>) -> u32 {
    let from_series = series
        .and_then(|series| series.count)
        .and_then(positive_count);
    let from_count = count.and_then(positive_count);
    from_series.or(from_count).unwrap_or(1)
}

/// A count above zero that fits in a `u32`.
fn positive_count(value: i64) -> Option<u32> {
    u32::try_from(value).ok().filter(|count| *count > 0)
}

/// Converts `involvedObject`. A missing kind or name gives an empty one: such an Event
/// is attached to no object. An empty namespace is treated as missing.
///
/// The uid is kept only when it is a UUID: kubelet writes the node name as the uid of
/// Node Events, and attachment uses the kind, namespace and name anyway.
fn convert_involved(wire: &WireInvolvedObject, interner: &mut Interner) -> InvolvedObject {
    InvolvedObject {
        kind: interner.intern(wire.kind.as_deref().unwrap_or_default()),
        namespace: interner.intern_opt(non_empty(wire.namespace.as_deref())),
        name: interner.intern(wire.name.as_deref().unwrap_or_default()),
        uid: wire.uid.as_deref().and_then(|uid| Uid::parse(uid).ok()),
    }
}

/// Converts `type`; a missing or empty type is `Normal`.
fn convert_event_type(text: Option<&str>, interner: &mut Interner) -> EventType {
    match non_empty(text) {
        None | Some("Normal") => EventType::Normal,
        Some("Warning") => EventType::Warning,
        Some(other) => EventType::Other(interner.intern(&display_safe(other))),
    }
}

/// `None` for a missing or empty string.
fn non_empty(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(json: &str) -> Result<EventCompact, DecodeError> {
        decode_event(json, &mut Interner::new())
    }

    #[test]
    fn old_style_event_uses_count_and_timestamps() {
        let event = decode(
            r#"{"metadata":{"name":"e"},"involvedObject":{"kind":"Pod","name":"p"},
                "count":4,"firstTimestamp":"1970-01-01T00:00:01Z",
                "lastTimestamp":"1970-01-01T00:00:09Z","eventTime":null}"#,
        )
        .unwrap();
        assert_eq!(event.count, 4);
        assert_eq!(event.first_at, Some(1_000));
        assert_eq!(event.last_at, Some(9_000));
    }

    #[test]
    fn new_style_event_uses_series_and_event_time() {
        let event = decode(
            r#"{"metadata":{"name":"e"},"involvedObject":{"kind":"Pod","name":"p"},
                "eventTime":"1970-01-01T00:00:02.500000Z","firstTimestamp":null,
                "series":{"count":7,"lastObservedTime":"1970-01-01T00:00:30.000000Z"}}"#,
        )
        .unwrap();
        assert_eq!(event.count, 7);
        assert_eq!(event.first_at, Some(2_500));
        assert_eq!(event.last_at, Some(30_000));
    }

    #[test]
    fn single_new_style_event_has_event_time_as_last_time() {
        let event =
            decode(r#"{"metadata":{"name":"e"},"eventTime":"1970-01-01T00:00:03Z","count":0}"#)
                .unwrap();
        assert_eq!(event.count, 1);
        assert_eq!(event.last_at, Some(3_000));
    }

    #[test]
    fn missing_type_is_normal_and_unknown_type_is_kept() {
        let normal = decode(r#"{"metadata":{"name":"e"}}"#).unwrap();
        assert_eq!(normal.event_type, EventType::Normal);
        let other = decode(r#"{"metadata":{"name":"e"},"type":"Info"}"#).unwrap();
        assert_eq!(other.event_type, EventType::Other("Info".into()));
    }

    #[test]
    fn empty_strings_are_missing() {
        let event = decode(
            r#"{"metadata":{"name":"e"},"reason":"","message":"",
                "involvedObject":{"kind":"Node","name":"n","namespace":"","uid":""}}"#,
        )
        .unwrap();
        assert_eq!(event.reason, None);
        assert_eq!(event.message, None);
        assert_eq!(event.involved.namespace, None);
        assert_eq!(event.involved.uid, None);
    }

    #[test]
    fn involved_uid_is_parsed() {
        let event = decode(
            r#"{"metadata":{"name":"e"},
                "involvedObject":{"kind":"Pod","name":"p","uid":"0f8e6a1c-3b2d-4c5e-9f10-a1b2c3d4e5f6"}}"#,
        )
        .unwrap();
        let uid = Uid::parse("0f8e6a1c-3b2d-4c5e-9f10-a1b2c3d4e5f6").unwrap();
        assert_eq!(event.involved.uid, Some(uid));
    }

    #[test]
    fn reason_loses_control_characters() {
        let event =
            decode(r#"{"metadata":{"name":"e"},"reason":"Failed\u001b[2JMount\u202e"}"#).unwrap();
        assert_eq!(event.reason.as_deref(), Some("Failed[2JMount"));
    }

    #[test]
    fn errors_carry_the_json_path() {
        let error = decode(r#"{"metadata":{"name":"e"},"series":{"lastObservedTime":"soon"}}"#)
            .unwrap_err();
        assert_eq!(
            error,
            DecodeError::new(Code::DecodeInvalidTimestamp, "series.lastObservedTime")
        );
    }

    #[test]
    fn a_node_name_as_involved_uid_is_dropped() {
        let event = decode(
            r#"{"metadata":{"name":"e"},"involvedObject":{"kind":"Node","name":"n1","uid":"n1"}}"#,
        )
        .unwrap();
        assert_eq!(event.involved.uid, None);
        assert_eq!(event.involved.name.as_str(), "n1");
    }

    #[test]
    fn other_kinds_and_versions_are_refused() {
        let error = decode(r#"{"kind":"Pod","metadata":{"name":"e"}}"#).unwrap_err();
        assert_eq!(error, DecodeError::new(Code::DecodeUnexpectedKind, "kind"));
        let error =
            decode(r#"{"kind":"Event","apiVersion":"events.k8s.io/v1","metadata":{"name":"e"}}"#)
                .unwrap_err();
        assert_eq!(
            error,
            DecodeError::new(Code::DecodeUnsupportedVersion, "apiVersion")
        );
    }

    #[test]
    fn an_event_without_name_is_undecoded_in_a_list() {
        let list = decode_event_list(
            r#"{"kind":"EventList","apiVersion":"v1","items":[
                {"metadata":{"name":"ok","namespace":"n"}},
                {"metadata":{"namespace":"n"}}]}"#,
            &mut Interner::new(),
        )
        .unwrap();
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.undecoded.len(), 1);
        assert_eq!(list.undecoded[0].code, Code::DecodeMissingField);
        assert_eq!(list.undecoded[0].kind, Kind::Event);
    }
}
