//! The ApplicationSets of a real Argo CD: one that makes its Applications, those that cannot
//! (a repository that does not answer, a template that lacks a parameter, a project that does
//! not exist), one that matches nothing, and one that goes step by step.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=argo-cd` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh argo-cd`, which turns the progressive syncs on (see
//! `kind_support`), with the repository and its commit in `KD_IT_ARGO_REPO` and
//! `KD_IT_ARGO_REVISION`.

mod kind_support;

use kd_api::application_set::{APPLICATION_SETS, ApplicationSetDepth, SetWhy, StepState};
use kd_api::rows::Severity;
use kd_api::{ObjectKey, ProtectedAction, ResourceId};
use kind_support::drive::{
    LONG, Session, apply, assert_applied, field, namespace, object, resource, until, wants,
};
use serde_json::{Value, json};

const GROUP: &str = "argoproj.io";

/// What somebody typed where the app must not show it: in an element, in an address.
const ELEMENT_WITNESS: &str = "kd-it-witness-set-element-4d18";
const ADDRESS_WITNESS: &str = "kd-it-witness-set-address-b3f0";

fn given(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

/// The template of the Applications: one ConfigMap, in the namespace of their name.
fn template() -> Value {
    json!({
        "metadata": {"name": "{{.name}}", "labels": {"env": "{{.env}}"}},
        "spec": {
            "project": "kd-it",
            "source": {
                "repoURL": given("KD_IT_ARGO_REPO"),
                "targetRevision": given("KD_IT_ARGO_REVISION"),
                "path": "tests/kind/argo/one",
            },
            "destination": {
                "server": "https://kubernetes.default.svc",
                "namespace": "{{.name}}",
            },
            "syncPolicy": {"automated": {}},
        },
    })
}

/// An element of a list for the Application `name`.
fn element(name: &str, env: &str) -> Value {
    json!({"name": name, "env": env, "password": ELEMENT_WITNESS})
}

/// Creates the ApplicationSet `name`; its key.
fn set(name: &str, generator: &Value, template: &Value, strategy: Option<Value>) -> ObjectKey {
    let mut set = json!({
        "apiVersion": "argoproj.io/v1alpha1",
        "kind": "ApplicationSet",
        "metadata": {"name": name, "namespace": "argocd"},
        "spec": {
            "goTemplate": true,
            "goTemplateOptions": ["missingkey=error"],
            "generators": [generator],
            "template": template,
        },
    });
    if let Some(strategy) = strategy {
        set["spec"]["strategy"] = strategy;
    }
    apply(&set.to_string());
    object(GROUP, APPLICATION_SETS, "argocd", name)
}

/// What the app says of it, once `wanted`.
fn depth(
    session: &mut Session,
    key: &ObjectKey,
    what: &str,
    wanted: impl Fn(&ApplicationSetDepth) -> bool,
) -> ApplicationSetDepth {
    session.detail(key, what, |view| {
        let depth = resource(view)?.application_set.as_deref()?;
        wanted(depth).then(|| depth.clone())
    })
}

/// The version of the ConfigMap an Application deployed; empty: none.
fn deployed(name: &str) -> String {
    field(name, "configmap/settings", "{.data.version}")
}

#[test]
fn an_application_set_makes_its_applications_or_says_why_not() {
    let test = "an_application_set_makes_its_applications_or_says_why_not";
    if !wants(test, "argo-cd") {
        return;
    }
    let names = ["kd-it-set-one", "kd-it-set-two"];
    for name in names {
        namespace(name);
    }
    let elements: Vec<Value> = names.iter().map(|name| element(name, "dev")).collect();
    let list = |elements: &[Value]| json!({"list": {"elements": elements}});
    let shops = set("shops", &list(&elements), &template(), None);

    let mut session = Session::start();
    let made = depth(&mut session, &shops, "its two Applications", |depth| {
        depth.applications.len() == 2
            && depth.applications.iter().all(|application| {
                application.sync.as_deref() == Some("Synced")
                    && application.severity() == Severity::Healthy
            })
    });
    assert_eq!((made.why, made.message.as_deref()), (None, None));
    assert!(made.listed && made.more == 0 && made.steps.is_empty() && !made.steps_off);
    assert_eq!(made.project.as_deref(), Some("kd-it"));
    let [generator] = made.generators.as_slice() else {
        panic!("{:#?}", made.generators);
    };
    assert_eq!(
        (generator.kind.as_str(), generator.elements),
        ("list", Some(2))
    );
    for (application, name) in made.applications.iter().zip(names) {
        assert_eq!(application.name, name);
        let key = object(GROUP, "applications", "argocd", name);
        assert_eq!(application.key.as_ref(), Some(&key));
        assert_eq!(deployed(name), "one");
    }

    // A repository that does not answer. Its address holds a password.
    let git = json!({"git": {
        "repoURL": format!("https://reader:{ADDRESS_WITNESS}@kd-it.invalid/shop.git"),
        "revision": "main",
        "directories": [{"path": "apps/*"}],
    }});
    let mut lacks = template();
    lacks["metadata"]["name"] = json!("{{.nobody_gives_it}}");
    let mut nowhere = template();
    nowhere["spec"]["project"] = json!("kd-it-nobody-made-it");
    let one = [element("kd-it-set-never", "dev")];
    for (name, generator, template, why) in [
        ("no-repository", &git, &template(), SetWhy::Generator),
        ("no-parameter", &list(&one), &lacks, SetWhy::Template),
        ("no-project", &list(&one), &nowhere, SetWhy::Invalid),
    ] {
        let key = set(name, generator, template, None);
        let read = depth(&mut session, &key, name, |depth| {
            depth.why.is_some_and(SetWhy::fails)
        });
        assert_eq!(read.why, Some(why), "{name}: {read:#?}");
        assert!(read.message.is_some() && read.since.is_some(), "{read:#?}");
        assert!(read.applications.is_empty(), "{read:#?}");
    }
    let never = field(
        "argocd",
        "applications.argoproj.io/kd-it-set-never",
        "{.kind}",
    );
    assert_eq!(never, "", "none of them made an Application");

    // Nothing is wrong, and nothing is made.
    let empty = set("matches-nothing", &list(&[]), &template(), None);
    let read = depth(&mut session, &empty, "nothing to make", |depth| {
        depth.why == Some(SetWhy::Empty)
    });
    assert!(read.message.is_none() && read.applications.is_empty());
    session.end(&[ELEMENT_WITNESS, ADDRESS_WITNESS]);
}

#[test]
fn an_application_set_goes_step_by_step() {
    let test = "an_application_set_goes_step_by_step";
    if !wants(test, "argo-cd") {
        return;
    }
    let (first, last) = ("kd-it-steps-dev", "kd-it-steps-prod");
    for name in [first, last] {
        namespace(name);
    }
    let step = |env: &str| json!({"matchExpressions": [{"key": "env", "operator": "In", "values": [env]}]});
    // The last step takes no Application by itself: somebody syncs them.
    let mut by_hand = step("prod");
    by_hand["maxUpdate"] = json!(0);
    let strategy = json!({
        "type": "RollingSync",
        "rollingSync": {"steps": [step("dev"), by_hand]},
    });
    let elements = json!({"list": {"elements": [element(first, "dev"), element(last, "prod")]}});
    let key = set("steps", &elements, &template(), Some(strategy));

    let mut session = Session::start();
    let read = depth(&mut session, &key, "the second step", |depth| {
        depth.why == Some(SetWhy::Waiting) && depth.current_step() == Some(2)
    });
    assert!(!read.steps_off, "{read:#?}");
    let steps: Vec<_> = read
        .steps
        .iter()
        .map(|step| (step.labels.join(" "), step.at_a_time.as_deref()))
        .collect();
    assert_eq!(
        steps,
        [
            ("env in (dev)".to_string(), None),
            ("env in (prod)".to_string(), Some("0")),
        ]
    );
    let of = |name: &str| {
        let mut applications = read.applications.iter();
        let found = applications.find(|application| application.name == name);
        let found = found.unwrap_or_else(|| panic!("no {name}: {read:#?}"));
        (found.step, found.state)
    };
    assert_eq!(of(first), (Some(1), Some(StepState::Healthy)));
    assert_eq!(of(last), (Some(2), Some(StepState::Waiting)));
    assert_eq!(
        (deployed(first).as_str(), deployed(last)),
        ("one", String::new())
    );

    // Synced from the app, the last one is done, and so are the steps.
    let application = object(GROUP, "applications", "argocd", last);
    session.open_kind(ResourceId::of(GROUP, "applications"));
    session.wait_row(&application);
    let sync = ProtectedAction::Sync {
        object: application,
        prune: false,
    };
    let popup = session.popup(sync, |request| {
        let facts = request.write.as_ref();
        facts.is_some_and(|facts| facts.sync.is_some())
    });
    assert_applied(&session.press(popup.request));
    until("the last one is deployed", LONG, || {
        (deployed(last) == "one").then_some(())
    });
    let read = depth(&mut session, &key, "the end of the steps", |depth| {
        depth.why.is_none() && depth.current_step().is_none()
    });
    assert_eq!(read.applications.len(), 2);
    session.end(&[ELEMENT_WITNESS]);
}
