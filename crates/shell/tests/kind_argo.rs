//! The Applications of a real Argo CD (its core install), deployed from the public repository
//! of this project at the commit under test (`tests/kind/argo`): the comparison, the
//! refresh, the sync, what an Application deploys and deployed, the way back to a version
//! with and without its prune, the refusal while Argo CD syncs by itself, and an Application
//! with several sources.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=argo-cd` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh argo-cd` (see `kind_support`), with the repository and
//! its commit in `KD_IT_ARGO_REPO` and `KD_IT_ARGO_REVISION`.

mod kind_support;

use kd_api::application::ApplicationDepth;
use kd_api::resources::argo::{applications, columns};
use kd_api::{Code, ConfirmationRequest, Event, ObjectKey, ProtectedAction};
use kind_support::drive::{
    LONG, Session, apply, assert_applied, field, kubectl_with, namespace, object, resource, until,
    wants,
};
use kind_support::kubectl;

fn given(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

/// One source of an Application: a folder of `tests/kind/argo`.
fn source(folder: &str) -> String {
    format!(
        "{{repoURL: \"{}\", targetRevision: \"{}\", path: tests/kind/argo/{folder}}}",
        given("KD_IT_ARGO_REPO"),
        given("KD_IT_ARGO_REVISION")
    )
}

/// Creates the Application `name` in a namespace of the same name; its key.
fn application(name: &str, sources: &str) -> ObjectKey {
    namespace(name);
    apply(&format!(
        "apiVersion: argoproj.io/v1alpha1\n\
         kind: Application\n\
         metadata: {{name: {name}, namespace: argocd}}\n\
         spec:\n\
         \x20 project: kd-it\n\
         \x20 destination: {{server: 'https://kubernetes.default.svc', namespace: {name}}}\n\
         \x20 {sources}\n"
    ));
    object("argoproj.io", "applications", "argocd", name)
}

/// Changes the spec of the Application `key` as its owner would.
fn change(key: &ObjectKey, spec: &str) {
    let patch = format!("{{\"spec\": {spec}}}");
    let args = [
        "-n",
        "argocd",
        "patch",
        "applications.argoproj.io",
        &key.name,
        "--type=merge",
        "--patch-file=/dev/stdin",
    ];
    kubectl_with(&args, &patch);
}

/// The value the ConfigMap `name` of the Application holds; empty: it is not there.
fn deployed(key: &ObjectKey, name: &str) -> String {
    field(&key.name, &format!("configmap/{name}"), "{.data.version}")
}

fn wait_deployed(key: &ObjectKey, name: &str, version: &str) {
    until(&format!("{name} at {version:?}"), LONG, || {
        (deployed(key, name) == version).then_some(())
    });
}

/// How many operations Argo CD ran is not kept: when the last one started.
fn last_operation(key: &ObjectKey) -> String {
    field(
        "argocd",
        &format!("applications.argoproj.io/{}", key.name),
        "{.status.operationState.startedAt}",
    )
}

/// What the Application deploys and deployed, once `wanted`.
fn depth(
    session: &mut Session,
    key: &ObjectKey,
    what: &str,
    wanted: impl Fn(&ApplicationDepth) -> bool,
) -> ApplicationDepth {
    session.detail(key, what, |view| {
        let depth = resource(view)?.application.as_deref()?;
        wanted(depth).then(|| depth.clone())
    })
}

/// Compared with its source, which has `count` objects.
fn compared(session: &mut Session, key: &ObjectKey, count: usize) -> ApplicationDepth {
    depth(session, key, "the comparison", |depth| {
        depth.compared_at.is_some() && depth.resources.len() == count
    })
}

/// The popup of a sync, once the Application was read.
fn sync(session: &mut Session, key: &ObjectKey) -> ConfirmationRequest {
    let action = ProtectedAction::Sync {
        object: key.clone(),
        prune: false,
    };
    session.popup(action, |request| {
        let facts = request.write.as_ref();
        facts.is_some_and(|facts| facts.sync.is_some())
    })
}

/// Syncs the Application and waits for its version number `count`.
fn synced(session: &mut Session, key: &ObjectKey, count: usize) -> ApplicationDepth {
    let request = sync(session, key);
    assert_applied(&session.press(request.request));
    depth(session, key, "the version", |depth| {
        depth.versions.len() == count
    })
}

/// The popup that goes back to `version`, once the Application was read.
fn back(session: &mut Session, key: &ObjectKey, version: u64, prune: bool) -> ConfirmationRequest {
    let ready = |request: &ConfirmationRequest| {
        let facts = request.write.as_ref();
        facts.is_some_and(|facts| facts.application.is_some())
    };
    let action = ProtectedAction::RollBackApplication {
        object: key.clone(),
        version,
        prune: false,
    };
    let request = session.popup(action, ready);
    if !prune {
        return request;
    }
    // Off when the popup opens: the user ticks it.
    session.tick(request.request, true)
}

#[test]
fn an_application_is_synced_and_goes_back_to_a_version() {
    let test = "an_application_is_synced_and_goes_back_to_a_version";
    if !wants(test, "argo-cd") {
        return;
    }
    let shop = application("kd-it-shop", &format!("source: {}", source("one")));
    let mut session = Session::start();
    session.open_kind(applications());
    session.wait_cell(&shop, columns::SYNC, "OutOfSync");

    // Compared, never deployed.
    let before = compared(&mut session, &shop, 1);
    let settings = &before.resources[0];
    assert_eq!(
        (settings.kind.as_str(), settings.name.as_str()),
        ("ConfigMap", "settings")
    );
    assert_eq!(settings.namespace.as_deref(), Some("kd-it-shop"));
    assert_eq!(settings.sync.as_deref(), Some("OutOfSync"));
    assert!(settings.key.is_some(), "it opens in the app");
    assert_eq!(before.other_cluster, None);
    assert!(!before.auto_sync && before.versions.is_empty());

    // A refresh: Argo CD compares again, and takes the request away.
    let refresh = ProtectedAction::Refresh {
        object: shop.clone(),
        hard: false,
    };
    let request = session.popup(refresh, |_| true);
    let request = session.tick(request.request, true);
    assert_eq!(request.action.option(), Some(true));
    assert_applied(&session.press(request.request));
    depth(&mut session, &shop, "a newer comparison", |depth| {
        depth.compared_at > before.compared_at
    });
    let asked = "{.metadata.annotations.argocd\\.argoproj\\.io/refresh}";
    let name = format!("applications.argoproj.io/{}", shop.name);
    assert_eq!(field("argocd", &name, asked), "");

    // A sync: the popup says from where, then the first version.
    let request = sync(&mut session, &shop);
    let facts = request.write.and_then(|facts| facts.sync).expect("facts");
    assert_eq!(facts.sources.len(), 1);
    let revision = given("KD_IT_ARGO_REVISION");
    assert_eq!(facts.sources[0].target.as_deref(), Some(&*revision));
    assert_eq!(facts.sources[0].compared.as_deref(), Some(&*revision));
    assert_eq!(facts.prunable_count(), 0);
    assert_eq!(deployed(&shop, "settings"), "", "nothing before the button");
    assert_applied(&session.press(request.request));
    wait_deployed(&shop, "settings", "one");
    // The detail is open: it follows the Application by itself.
    let first = session.follow(&shop, "the version just deployed", |view| {
        let depth = resource(view)?.application.as_deref()?;
        (depth.versions.len() == 1).then(|| depth.clone())
    });
    let one = &first.versions[0];
    assert!(one.current && !one.automated);
    assert_eq!(one.by.as_deref(), Some("kubernetes-admin"));
    assert_eq!(one.sources[0].revision.as_deref(), Some(&*revision));
    assert_eq!(one.sources[0].path.as_deref(), Some("tests/kind/argo/one"));
    session.wait_cell(&shop, columns::SYNC, "Synced");
    session.wait_cell(&shop, columns::HEALTH, "Healthy");

    // The source moves on: one object changed, one new.
    change(&shop, "{\"source\": {\"path\": \"tests/kind/argo/two\"}}");
    let ahead = compared(&mut session, &shop, 2);
    assert!(
        ahead
            .resources
            .iter()
            .all(|resource| resource.sync.as_deref() == Some("OutOfSync")),
        "{ahead:#?}"
    );
    let second = synced(&mut session, &shop, 2);
    wait_deployed(&shop, "settings", "two");
    wait_deployed(&shop, "only-in-two", "two");
    assert!(
        second.versions[0].id > second.versions[1].id,
        "newest first"
    );
    assert!(second.versions[0].current && !second.versions[1].current);

    // Back to the first version, without the prune: what is newer stays.
    let request = back(&mut session, &shop, one.id, false);
    let way = request
        .write
        .and_then(|facts| facts.application)
        .expect("the way back");
    assert_eq!((way.from.id, way.to.id), (second.versions[0].id, one.id));
    assert_eq!(deployed(&shop, "settings"), "two");
    assert_applied(&session.press(request.request));
    wait_deployed(&shop, "settings", "one");
    let third = depth(&mut session, &shop, "the version that came back", |depth| {
        depth.versions.len() == 3
    });
    assert_eq!(
        third.versions[0].sources[0].path.as_deref(),
        Some("tests/kind/argo/one")
    );
    assert_eq!(deployed(&shop, "only-in-two"), "two", "not pruned");
    // The source of the Application did not move: it is ahead again.
    let name = format!("applications.argoproj.io/{}", shop.name);
    let path = field("argocd", &name, "{.spec.source.path}");
    assert_eq!(path, "tests/kind/argo/two");

    // The version in place has no way back.
    let same = ProtectedAction::RollBackApplication {
        object: shop.clone(),
        version: third.versions[0].id,
        prune: false,
    };
    let answer = refused(&mut session, same);
    assert_eq!(answer, Code::WriteRevisionCurrent);

    // With the prune: what the version did not have goes.
    synced(&mut session, &shop, 4);
    wait_deployed(&shop, "settings", "two");
    let request = back(&mut session, &shop, one.id, true);
    assert_eq!(request.action.option(), Some(true));
    assert_applied(&session.press(request.request));
    wait_deployed(&shop, "settings", "one");
    wait_deployed(&shop, "only-in-two", "");

    // While Argo CD syncs by itself, neither the app nor Argo CD goes back.
    change(&shop, "{\"syncPolicy\": {\"automated\": {}}}");
    wait_deployed(&shop, "settings", "two");
    depth(&mut session, &shop, "the automatic sync", |depth| {
        depth.auto_sync && depth.versions.first().is_some_and(|last| last.automated)
    });
    let operation = last_operation(&shop);
    let again = ProtectedAction::RollBackApplication {
        object: shop.clone(),
        version: one.id,
        prune: false,
    };
    assert_eq!(refused(&mut session, again), Code::WriteAutoSync);
    assert_eq!(last_operation(&shop), operation, "nothing was sent");
    assert_eq!(deployed(&shop, "settings"), "two");
    session.end(&[]);
}

/// Why `action` cannot be: its popup reads the Application first, then goes.
fn refused(session: &mut Session, action: ProtectedAction) -> Code {
    let mut answer = session.ask(action);
    if matches!(answer, Event::ConfirmationRequired { .. }) {
        answer = session.next("the refusal", LONG, |event| {
            matches!(
                event,
                Event::ConfirmationRequired { .. }
                    | Event::ActionUnavailable { .. }
                    | Event::WriteFailed { .. }
            )
        });
    }
    match answer {
        Event::ActionUnavailable { code, .. } | Event::WriteFailed { code, .. } => code,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn an_application_with_several_sources_goes_back_with_all_of_them() {
    let test = "an_application_with_several_sources_goes_back_with_all_of_them";
    if !wants(test, "argo-cd") {
        return;
    }
    let several = |first: &str| format!("[{}, {}]", source(first), source("extra"));
    let key = application("kd-it-several", &format!("sources: {}", several("one")));
    let mut session = Session::start();
    session.open_kind(applications());
    compared(&mut session, &key, 2);

    let request = sync(&mut session, &key);
    let facts = request.write.and_then(|facts| facts.sync).expect("facts");
    assert_eq!(facts.sources.len(), 2);
    assert_applied(&session.press(request.request));
    let first = depth(&mut session, &key, "the first version", |depth| {
        depth.versions.len() == 1
    });
    let paths: Vec<_> = first.versions[0]
        .sources
        .iter()
        .map(|source| source.path.as_deref().unwrap_or_default())
        .collect();
    assert_eq!(paths, ["tests/kind/argo/one", "tests/kind/argo/extra"]);
    let revision = given("KD_IT_ARGO_REVISION");
    assert!(
        first.versions[0]
            .sources
            .iter()
            .all(|source| source.revision.as_deref() == Some(&*revision))
    );

    let json = |folder: &str| {
        serde_json::json!({
            "repoURL": given("KD_IT_ARGO_REPO"),
            "targetRevision": revision,
            "path": format!("tests/kind/argo/{folder}"),
        })
    };
    let sources = serde_json::json!({"sources": [json("two"), json("extra")]});
    change(&key, &sources.to_string());
    compared(&mut session, &key, 3);
    synced(&mut session, &key, 2);
    wait_deployed(&key, "settings", "two");

    let request = back(&mut session, &key, first.versions[0].id, false);
    let way = request
        .write
        .and_then(|facts| facts.application)
        .expect("the way back");
    assert_eq!((way.from.sources.len(), way.to.sources.len()), (2, 2));
    assert_applied(&session.press(request.request));
    wait_deployed(&key, "settings", "one");
    assert_eq!(deployed(&key, "extra"), "extra");
    let third = depth(&mut session, &key, "the version that came back", |depth| {
        depth.versions.len() == 3
    });
    assert_eq!(third.versions[0].sources.len(), 2);
    let state = kubectl(&[
        "-n",
        "argocd",
        "get",
        "applications.argoproj.io",
        &key.name,
        "-o",
        "jsonpath={.status.operationState.phase}",
    ]);
    assert_eq!(state, "Succeeded");
    session.end(&[]);
}
