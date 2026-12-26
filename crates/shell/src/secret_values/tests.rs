//! The values host without threads: its gate, one read at a time, and every way the
//! values go.

use std::cell::RefCell;

use kd_api::Kind;
use kd_api::resources::GenericRow;
use kd_api::rows::Severity;
use kd_api::secret_values::{RevealedEncoding, RevealedValue};
use secrecy::SecretString;
use serde_json::json;

use super::*;

const WITNESS: &str = "kd-witness-host-value";
const CONTEXT: &str = "kind-payments";

fn db() -> ObjectKey {
    ObjectKey::namespaced(Kind::Secret, "payments", "db")
}

fn token() -> ObjectKey {
    ObjectKey::namespaced(Kind::Secret, "web", "token")
}

fn gate(open: Option<&ObjectKey>) -> SecretValuesGate<'_> {
    SecretValuesGate {
        connected: true,
        context: Some(CONTEXT),
        open_detail: open,
        engine_held: true,
    }
}

fn show(secret: &ObjectKey) -> Command {
    Command::ShowSecretValues {
        secret: secret.clone(),
    }
}

struct Sink(RefCell<Vec<Event>>);

impl EventSink for Sink {
    fn waiting(&self) -> usize {
        0
    }

    fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
        self.0.borrow_mut().push(message.body);
        None
    }
}

fn sent(host: &mut SecretValuesHost) -> Vec<Event> {
    let sink = Sink(RefCell::new(Vec::new()));
    host.flush(Generation::default(), &sink);
    sink.0.take()
}

/// The values of a read: `password` with the witness.
fn values(version: Option<&str>) -> SecretValuesResult {
    SecretValuesResult::Read {
        resource_version: version.map(str::to_string),
        values: vec![SecretValue {
            key: "password".to_string(),
            value: RevealedValue::new(RevealedEncoding::Text, SecretString::from(WITNESS)),
        }],
    }
}

/// Asks for the values of `secret` (open) and returns the number of its read.
fn read(host: &mut SecretValuesHost, secret: &ObjectKey) -> u64 {
    let tasks = host.handle(&show(secret), &gate(Some(secret)));
    match tasks.as_slice() {
        [.., SecretValuesTask::Read { id, secret: read }] if read == secret => *id,
        _ => panic!("{tasks:?}"),
    }
}

/// Reads the values of `secret` at `version` and delivers them.
fn shown(host: &mut SecretValuesHost, secret: &ObjectKey, version: Option<&str>) {
    let id = read(host, secret);
    host.apply(SecretValuesInput {
        id,
        result: values(version),
    });
    let events = sent(host);
    assert!(
        matches!(events.as_slice(), [Event::SecretValuesShown { secret: shown, .. }] if shown == secret),
        "{events:?}"
    );
}

fn hidden(events: &[Event]) -> Option<HideReason> {
    match events {
        [Event::SecretValuesHidden { reason, .. }] => Some(*reason),
        _ => None,
    }
}

fn delta(op: &str, version: Option<&str>) -> Delta {
    let mut metadata = json!({"name": "db", "namespace": "payments"});
    if let Some(version) = version {
        metadata["resourceVersion"] = json!(version);
    }
    serde_json::from_value(json!({
        "seq": 1, "at_ms": 0, "kind": "Secret", "namespace": "payments", "op": op,
        "object": {"kind": "PartialObjectMetadata", "metadata": metadata},
    }))
    .expect("a delta")
}

fn row(key: ObjectKey, version: Option<&str>) -> GenericRow {
    GenericRow {
        key,
        uid: None,
        resource_version: version.map(str::to_string),
        cells: Vec::new(),
        primary_cells: 0,
        created_at: None,
        deleting_at: None,
        severity: Severity::Unknown,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    }
}

#[test]
fn a_show_needs_a_readable_open_secret_and_a_connection() {
    let mut host = SecretValuesHost::new();
    let db = db();
    // Nothing open, or another object open.
    for open in [None, Some(token())] {
        let tasks = host.handle(&show(&db), &gate(open.as_ref()));
        assert!(tasks.is_empty());
        let events = sent(&mut host);
        let [Event::SecretValuesFailed { code, params, .. }] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(*code, Code::ProtectedInvalidTarget);
        assert_eq!(params.get(param::NAME).map(String::as_str), Some("db"));
    }
    // Not a Secret, even when it is the one open.
    let config = ObjectKey::namespaced(Kind::ConfigMap, "payments", "db");
    assert!(host.handle(&show(&config), &gate(Some(&config))).is_empty());
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::SecretValuesFailed {
            code: Code::ProtectedInvalidTarget,
            ..
        }]
    ));
    // Offline.
    let offline = SecretValuesGate {
        connected: false,
        ..gate(Some(&db))
    };
    assert!(host.handle(&show(&db), &offline).is_empty());
    let events = sent(&mut host);
    let [Event::SecretValuesFailed { code, params, .. }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(*code, Code::ProtectedOffline);
    assert_eq!(
        params.get(param::CONTEXT).map(String::as_str),
        Some(CONTEXT)
    );
    assert_eq!(host.current(), None);
    // Open and connected: one read, no confirmation.
    let tasks = host.handle(&show(&db), &gate(Some(&db)));
    assert_eq!(
        tasks,
        [SecretValuesTask::Read {
            id: 1,
            secret: db.clone()
        }]
    );
    assert!(sent(&mut host).is_empty());
    assert_eq!(host.current(), Some(&db));
}

#[test]
fn a_show_for_an_invalid_name_sends_nothing() {
    let mut host = SecretValuesHost::new();
    for (namespace, name) in [
        ("payments", ""),
        ("", "db"),
        ("payments", "."),
        ("payments", ".."),
        ("payments", "a/b"),
        ("payments", "A"),
        ("payments", "x?watch=1"),
    ] {
        let key = ObjectKey::namespaced(Kind::Secret, namespace, name);
        assert!(host.handle(&show(&key), &gate(Some(&key))).is_empty());
        assert!(
            matches!(
                sent(&mut host).as_slice(),
                [Event::SecretValuesFailed {
                    code: Code::ProtectedInvalidTarget,
                    ..
                }]
            ),
            "{namespace}/{name}"
        );
    }
    assert_eq!(host.current(), None);
}

#[test]
fn a_second_click_while_reading_sends_nothing() {
    let mut host = SecretValuesHost::new();
    let db = db();
    let id = read(&mut host, &db);
    assert!(host.handle(&show(&db), &gate(Some(&db))).is_empty());
    assert!(sent(&mut host).is_empty());
    host.apply(SecretValuesInput {
        id,
        result: values(Some("42")),
    });
    let events = sent(&mut host);
    let [
        Event::SecretValuesShown {
            secret,
            resource_version,
            values,
        },
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(secret, &db);
    assert_eq!(resource_version.as_deref(), Some("42"));
    assert_eq!(values[0].value.expose(), WITNESS);
    // Shown: a show reads again (after "Masquer" or a change, in the UI).
    let again = read(&mut host, &db);
    assert!(again > id);
}

#[test]
fn an_answer_for_an_older_read_is_dropped() {
    let mut host = SecretValuesHost::new();
    let db = db();
    let first = read(&mut host, &db);
    // Hidden then asked again: the first answer is late.
    host.handle(&Command::HideSecretValues, &gate(Some(&db)));
    let second = read(&mut host, &db);
    sent(&mut host);
    host.apply(SecretValuesInput {
        id: first,
        result: values(Some("1")),
    });
    assert!(sent(&mut host).is_empty(), "an older answer is dropped");
    host.apply(SecretValuesInput {
        id: second,
        result: SecretValuesResult::Failed {
            code: Code::RevealForbidden,
            params: Params::new(),
        },
    });
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::SecretValuesFailed {
            code: Code::RevealForbidden,
            ..
        }]
    ));
    assert_eq!(host.current(), None);
    // Nothing is read any more: any answer is dropped.
    host.apply(SecretValuesInput {
        id: second,
        result: values(Some("1")),
    });
    assert!(sent(&mut host).is_empty());
}

#[test]
fn masquer_cancels_the_read_and_drops_an_undelivered_value() {
    let mut host = SecretValuesHost::new();
    let db = db();
    read(&mut host, &db);
    let tasks = host.handle(&Command::HideSecretValues, &gate(Some(&db)));
    assert_eq!(tasks, [SecretValuesTask::Cancel]);
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Asked));
    // Values read but not yet delivered (the UI channel was full) never leave.
    let id = read(&mut host, &db);
    host.apply(SecretValuesInput {
        id,
        result: values(Some("1")),
    });
    let tasks = host.handle(&Command::HideSecretValues, &gate(Some(&db)));
    assert!(tasks.is_empty(), "nothing in flight");
    let events = sent(&mut host);
    assert_eq!(hidden(&events), Some(HideReason::Asked), "{events:?}");
    // Nothing shown: a hide says nothing.
    assert!(
        host.handle(&Command::HideSecretValues, &gate(Some(&db)))
            .is_empty()
    );
    assert!(sent(&mut host).is_empty());
}

#[test]
fn leaving_the_secret_hides_its_values() {
    let mut host = SecretValuesHost::new();
    let db = db();
    shown(&mut host, &db, Some("1"));
    // The same Secret still open (another tab of its detail): nothing goes.
    assert!(host.navigated(Some(&db)).is_empty());
    assert!(sent(&mut host).is_empty());
    assert!(host.navigated(Some(&token())).is_empty());
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Navigation));
    // A read in flight is cancelled by a close.
    read(&mut host, &db);
    assert_eq!(host.navigated(None), [SecretValuesTask::Cancel]);
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Navigation));
    assert_eq!(host.current(), None);
    // The values of another Secret asked while some are shown: the old ones go first.
    shown(&mut host, &db, Some("1"));
    let token = token();
    let tasks = host.handle(&show(&token), &gate(Some(&token)));
    assert!(
        matches!(tasks.as_slice(), [SecretValuesTask::Read { secret, .. }] if *secret == token)
    );
    let events = sent(&mut host);
    assert!(
        matches!(events.as_slice(), [Event::SecretValuesHidden { secret, reason: HideReason::Navigation }] if *secret == db),
        "{events:?}"
    );
}

#[test]
fn another_resource_version_or_a_delete_hides_the_values() {
    let db = db();
    // The engine's watch.
    let mut host = SecretValuesHost::new();
    shown(&mut host, &db, Some("1"));
    assert!(host.secret_delta(&delta("applied", Some("1"))).is_empty());
    assert!(host.secret_delta(&delta("applied", None)).is_empty());
    assert!(sent(&mut host).is_empty(), "same or unknown version: kept");
    host.secret_delta(&delta("applied", Some("2")));
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
    shown(&mut host, &db, Some("2"));
    host.secret_delta(&delta("deleted", Some("2")));
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
    // Another Secret changes nothing.
    shown(&mut host, &db, Some("2"));
    let mut other = delta("deleted", Some("9"));
    other.object = serde_json::value::to_raw_value(
        &json!({"metadata": {"name": "other", "namespace": "payments", "resourceVersion": "9"}}),
    )
    .ok();
    assert!(host.secret_delta(&other).is_empty());
    assert!(sent(&mut host).is_empty());

    // The generic browser's feed.
    let mut host = SecretValuesHost::new();
    shown(&mut host, &db, Some("1"));
    host.kind_feed(&KindFeed::Upsert(Box::new(row(db.clone(), Some("1")))));
    host.kind_feed(&KindFeed::Upsert(Box::new(row(db.clone(), None))));
    host.kind_feed(&KindFeed::Upsert(Box::new(row(token(), Some("7")))));
    host.kind_feed(&KindFeed::Delete(token()));
    assert!(sent(&mut host).is_empty());
    host.kind_feed(&KindFeed::Upsert(Box::new(row(db.clone(), Some("2")))));
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
    shown(&mut host, &db, Some("2"));
    host.kind_feed(&KindFeed::Rows(vec![
        row(token(), Some("1")),
        row(db.clone(), Some("3")),
    ]));
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
    shown(&mut host, &db, Some("3"));
    host.kind_feed(&KindFeed::Delete(db.clone()));
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
    assert_eq!(host.current(), None);
}

#[test]
fn an_answer_older_than_a_version_seen_while_reading_is_not_shown() {
    let db = db();
    let mut host = SecretValuesHost::new();
    let id = read(&mut host, &db);
    // The watch delivered version 5 while the GET was on its way.
    assert!(host.secret_delta(&delta("applied", Some("5"))).is_empty());
    host.apply(SecretValuesInput {
        id,
        result: values(Some("4")),
    });
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
    assert_eq!(host.current(), None);
    // The same version seen while reading: shown.
    let id = read(&mut host, &db);
    host.kind_feed(&KindFeed::Upsert(Box::new(row(db.clone(), Some("5")))));
    host.apply(SecretValuesInput {
        id,
        result: values(Some("5")),
    });
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::SecretValuesShown { .. }]
    ));
    // A delete while reading cancels the read.
    let mut host = SecretValuesHost::new();
    read(&mut host, &db);
    assert_eq!(
        host.secret_delta(&delta("deleted", None)),
        [SecretValuesTask::Cancel]
    );
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
}

#[test]
fn a_sweep_without_the_secret_hides_its_values() {
    let db = db();
    let mut host = SecretValuesHost::new();
    shown(&mut host, &db, Some("1"));
    assert!(host.engine_swept(|key| *key == db).is_empty());
    assert!(sent(&mut host).is_empty());
    host.engine_swept(|_| false);
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::Changed));
    // A Secret the engine never held (the generic browser's) is not swept.
    let mut host = SecretValuesHost::new();
    let id = host.handle(
        &show(&db),
        &SecretValuesGate {
            engine_held: false,
            ..gate(Some(&db))
        },
    );
    let [SecretValuesTask::Read { id, .. }] = id.as_slice() else {
        panic!("{id:?}");
    };
    host.apply(SecretValuesInput {
        id: *id,
        result: values(Some("1")),
    });
    sent(&mut host);
    assert!(host.engine_swept(|_| false).is_empty());
    assert!(sent(&mut host).is_empty());
}

#[test]
fn the_end_of_the_session_hides_the_values() {
    let db = db();
    let mut host = SecretValuesHost::new();
    shown(&mut host, &db, Some("1"));
    assert!(host.session_ended().is_empty());
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::SessionEnded));
    read(&mut host, &db);
    assert_eq!(host.session_ended(), [SecretValuesTask::Cancel]);
    assert_eq!(hidden(&sent(&mut host)), Some(HideReason::SessionEnded));
    assert!(host.session_ended().is_empty());
    assert!(sent(&mut host).is_empty());
}

#[test]
fn the_host_holds_no_value() {
    let db = db();
    let mut host = SecretValuesHost::new();
    let id = read(&mut host, &db);
    host.apply(SecretValuesInput {
        id,
        result: values(Some("1")),
    });
    // Waiting in the outbox: its Debug hides the value.
    let debug = format!("{host:?}");
    assert!(debug.contains("password"), "{debug}");
    assert!(!debug.contains(WITNESS), "{debug}");
    let events = sent(&mut host);
    assert!(!format!("{events:?}").contains(WITNESS));
    assert!(matches!(
        events.as_slice(),
        [Event::SecretValuesShown { .. }]
    ));
    // Delivered: the host keeps the Secret and its version, never the value.
    let debug = format!("{host:?}");
    assert!(
        !debug.contains(WITNESS) && !debug.contains("password"),
        "{debug}"
    );
    assert!(host.outbox.is_empty());
}

#[test]
fn a_full_channel_keeps_the_values_for_the_next_step() {
    struct Full;
    impl EventSink for Full {
        fn waiting(&self) -> usize {
            64
        }
        fn try_send(&self, message: EventMessage) -> Option<EventMessage> {
            Some(message)
        }
    }
    let db = db();
    let mut host = SecretValuesHost::new();
    let id = read(&mut host, &db);
    host.apply(SecretValuesInput {
        id,
        result: values(Some("1")),
    });
    assert!(!host.flush(Generation::default(), &Full));
    assert!(matches!(
        sent(&mut host).as_slice(),
        [Event::SecretValuesShown { .. }]
    ));
}
