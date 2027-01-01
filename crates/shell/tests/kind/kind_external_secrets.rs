//! External Secrets with its real operator (2.x, then 3.x: one job each): a resync that
//! brings a new value of the provider, and a store that fails, whose "Why?" chain names it
//! until it is repaired.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=external-secrets` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh external-secrets-2` (or `-3`; see `kind_support`).

use std::time::Duration;

use crate::kind_support;
use crate::kind_support::drive::{
    LONG, Session, apply, field, namespace, secret_value, until, wants,
};
use crate::kind_support::{chain_of, kubectl};
use kd_api::chain::{ChainDocument, ChainOutcome, TrackSeverity};
use kd_api::detail::{DetailSummary, ExternalSecretSummary};
use kd_api::{Code, Kind, ObjectKey, ProtectedAction};

/// The values the providers give.
const FIRST: &str = "kd-it-witness-eso-first-61c0";
const SECOND: &str = "kd-it-witness-eso-second-b7e4";
const REPAIRED: &str = "kd-it-witness-eso-repaired-05da";

/// The value of `key` in a Secret, `None` until the Secret is there.
fn written(namespace: &str, name: &str, key: &str) -> Option<String> {
    let there = field(namespace, &format!("secret/{name}"), "{.metadata.name}");
    (!there.is_empty()).then(|| secret_value(namespace, name, key))
}

fn wait_written(namespace: &str, name: &str, key: &str, value: &str) {
    until("the Secret with its value", LONG, || {
        (written(namespace, name, key).as_deref() == Some(value)).then_some(())
    });
}

fn external_secret(namespace: &str, name: &str) -> ObjectKey {
    ObjectKey::namespaced(Kind::ExternalSecret, namespace, name)
}

/// What the detail of an ExternalSecret says, once `wanted`.
fn summary(
    session: &mut Session,
    key: &ObjectKey,
    what: &str,
    wanted: impl Fn(&ExternalSecretSummary) -> bool,
) -> ExternalSecretSummary {
    session.detail(key, what, |view| match &view.summary {
        DetailSummary::ExternalSecret(summary) if wanted(summary) => Some(summary.clone()),
        _ => None,
    })
}

/// The chain of `start`, once `wanted`.
fn chain(
    session: &Session,
    start: &ObjectKey,
    what: &str,
    wanted: impl Fn(&ChainDocument) -> bool,
) -> ChainDocument {
    until(what, LONG, || {
        let chain = chain_of(&session.host, start);
        wanted(&chain).then_some(*chain)
    })
}

/// The kinds and names on the first track of a chain, the cause first.
fn track(chain: &ChainDocument) -> Vec<(Kind, &str)> {
    let first = chain.tracks.first().expect("a track");
    first
        .nodes
        .iter()
        .map(|id| {
            let node = chain.nodes.iter().find(|node| node.id == *id);
            let object = &node.expect("a node of the chain").object;
            (object.kind, object.name.as_str())
        })
        .collect()
}

fn resync(session: &mut Session, key: &ObjectKey) {
    session.act(ProtectedAction::Resync {
        object: key.clone(),
    });
}

/// The store that gives `value`, as its owner writes it.
fn fake_store(namespace: &str, value: &str) {
    apply(&format!(
        "apiVersion: external-secrets.io/v1\n\
         kind: SecretStore\n\
         metadata: {{name: vault, namespace: {namespace}}}\n\
         spec: {{provider: {{fake: {{data: [{{key: db/password, value: {value}}}]}}}}}}\n"
    ));
}

#[test]
fn a_resync_brings_the_new_value_of_the_provider() {
    let test = "a_resync_brings_the_new_value_of_the_provider";
    if !wants(test, "external-secrets") {
        return;
    }
    let ns = "kd-it-eso-resync";
    namespace(ns);
    fake_store(ns, FIRST);
    apply(&format!(
        "apiVersion: external-secrets.io/v1\n\
         kind: ExternalSecret\n\
         metadata: {{name: db, namespace: {ns}}}\n\
         spec:\n\
         \x20 refreshInterval: 1h\n\
         \x20 secretStoreRef: {{kind: SecretStore, name: vault}}\n\
         \x20 target: {{name: db}}\n\
         \x20 data: [{{secretKey: password, remoteRef: {{key: db/password}}}}]\n"
    ));
    wait_written(ns, "db", "password", FIRST);

    let key = external_secret(ns, "db");
    let mut session = Session::start();
    let before = summary(&mut session, &key, "the first sync", |summary| {
        summary.refresh_time.is_some()
    });
    assert_eq!(before.target_secret, "db");
    assert_eq!(before.data_keys, ["password"]);
    assert_eq!(before.refresh_interval_ms, Some(3_600_000));
    let healthy = chain(&session, &key, "a healthy chain", |chain| {
        chain.outcome == ChainOutcome::NoAnomaly
    });
    assert!(
        healthy
            .tracks
            .iter()
            .all(|track| track.severity != TrackSeverity::Error)
    );

    // The provider changes: nothing moves before the hour, or the button. The time of the last
    // sync has seconds: the next one is another second.
    fake_store(ns, SECOND);
    std::thread::sleep(Duration::from_secs(2));
    let popup = session.popup(
        ProtectedAction::Resync {
            object: key.clone(),
        },
        |_| true,
    );
    let notes = popup.write.as_ref().map(|facts| facts.notes.len());
    assert_eq!(notes, Some(0), "it has a periodic refresh");
    assert_eq!(written(ns, "db", "password").as_deref(), Some(FIRST));
    kind_support::drive::assert_applied(&session.press(popup.request));
    wait_written(ns, "db", "password", SECOND);
    let after = summary(&mut session, &key, "the second sync", |summary| {
        summary.refresh_time > before.refresh_time
    });
    assert_eq!(after.data_keys, ["password"]);
    session.end(&[FIRST, SECOND]);
}

#[test]
fn a_store_that_fails_is_the_cause_until_it_is_repaired() {
    let test = "a_store_that_fails_is_the_cause_until_it_is_repaired";
    if !wants(test, "external-secrets") {
        return;
    }
    // The store reads the Secrets of another namespace with a ServiceAccount that has no
    // right there.
    let (ns, source) = ("kd-it-eso-fails", "kd-it-eso-source");
    namespace(ns);
    namespace(source);
    apply(&format!(
        "apiVersion: v1\n\
         kind: Secret\n\
         metadata: {{name: db, namespace: {source}}}\n\
         stringData: {{password: {REPAIRED}}}\n\
         ---\n\
         apiVersion: v1\n\
         kind: ServiceAccount\n\
         metadata: {{name: reader, namespace: {ns}}}\n\
         ---\n\
         apiVersion: external-secrets.io/v1\n\
         kind: SecretStore\n\
         metadata: {{name: source, namespace: {ns}}}\n\
         spec:\n\
         \x20 provider:\n\
         \x20   kubernetes:\n\
         \x20     remoteNamespace: {source}\n\
         \x20     server: {{caProvider: {{type: ConfigMap, name: kube-root-ca.crt, key: ca.crt}}}}\n\
         \x20     auth: {{serviceAccount: {{name: reader}}}}\n\
         ---\n\
         apiVersion: external-secrets.io/v1\n\
         kind: ExternalSecret\n\
         metadata: {{name: db, namespace: {ns}}}\n\
         spec:\n\
         \x20 refreshInterval: 1h\n\
         \x20 secretStoreRef: {{kind: SecretStore, name: source}}\n\
         \x20 target: {{name: db}}\n\
         \x20 data: [{{secretKey: password, remoteRef: {{key: db, property: password}}}}]\n\
         ---\n\
         apiVersion: v1\n\
         kind: Pod\n\
         metadata: {{name: api, namespace: {ns}}}\n\
         spec:\n\
         \x20 terminationGracePeriodSeconds: 0\n\
         \x20 containers:\n\
         \x20   - name: api\n\
         \x20     image: __IMAGE__\n\
         \x20     command: [sleep, '86400']\n\
         \x20     env: [{{name: PASSWORD, valueFrom: {{secretKeyRef: {{name: db, key: password}}}}}}]\n"
    ));
    let ready = |object: &str| {
        field(
            ns,
            object,
            "{.status.conditions[?(@.type==\"Ready\")].status}",
        )
    };
    for object in ["secretstore/source", "externalsecret/db"] {
        until(object, LONG, || (ready(object) == "False").then_some(()));
    }

    // From the Pod down to the store.
    let key = external_secret(ns, "db");
    let pod = ObjectKey::namespaced(Kind::Pod, ns, "api");
    let mut session = Session::start();
    let failing = chain(&session, &pod, "the chain of the Pod", |chain| {
        chain
            .tracks
            .first()
            .is_some_and(|track| track.nodes.len() == 4)
    });
    assert_eq!(failing.outcome, ChainOutcome::Anomaly);
    assert_eq!(failing.tracks[0].rule, Code::RuleSecretMissing);
    assert_eq!(
        track(&failing),
        [
            (Kind::SecretStore, "source"),
            (Kind::ExternalSecret, "db"),
            (Kind::Secret, "db"),
            (Kind::Pod, "api"),
        ]
    );
    assert_eq!(failing.fixes[0].code, Code::FixInspectStore);
    let failing = chain(&session, &key, "the chain of the ExternalSecret", |chain| {
        chain
            .tracks
            .first()
            .is_some_and(|track| track.nodes.len() == 2)
    });
    assert_eq!(failing.tracks[0].rule, Code::RuleStoreNotReady);
    assert_eq!(
        track(&failing),
        [(Kind::SecretStore, "source"), (Kind::ExternalSecret, "db")]
    );

    // Its owner gives the right; the store is looked at again when it changes.
    kubectl(&[
        "-n",
        source,
        "create",
        "role",
        "reader",
        "--verb=get,list,watch",
        "--resource=secrets",
    ]);
    let account = format!("--serviceaccount={ns}:reader");
    kubectl(&[
        "-n",
        source,
        "create",
        "rolebinding",
        "reader",
        "--role=reader",
        &account,
    ]);
    kubectl(&["-n", ns, "annotate", "secretstore/source", "looked-at=1"]);
    until("the store", LONG, || {
        (ready("secretstore/source") == "True").then_some(())
    });
    resync(&mut session, &key);
    wait_written(ns, "db", "password", REPAIRED);
    for start in [&key, &pod] {
        chain(&session, start, "a healthy chain", |chain| {
            chain.outcome == ChainOutcome::NoAnomaly
        });
    }
    session.end(&[REPAIRED]);
}
