//! The creation from a text without threads: the dry runs one after the other, one popup,
//! then the creations one after the other, and a report that accounts for every object.

use kd_api::create::{CreateConfirmation, CreateReport, CreateStep};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};

use super::*;
use crate::live_runtime::create_target::resolve;

fn kinds() -> KindList {
    let kind = |group: &str, plural: &str, name: &str, namespaced: bool| {
        let id = ResourceId::of(group, plural);
        ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: name.to_string(),
            group: group.to_string(),
            version: "v1".to_string(),
            plural: plural.to_string(),
            namespaced,
            can_list: true,
            can_watch: true,
            category: KindCategory::Workloads,
            dedicated_page: false,
        }
    };
    KindList {
        kinds: vec![
            kind("", "namespaces", "Namespace", false),
            kind("", "configmaps", "ConfigMap", true),
            kind("", "secrets", "Secret", true),
            kind("apps", "deployments", "Deployment", true),
            kind(
                "apiextensions.k8s.io",
                "customresourcedefinitions",
                "CustomResourceDefinition",
                false,
            ),
        ],
        ..KindList::default()
    }
}

fn config_map(name: &str) -> String {
    format!("---\napiVersion: v1\nkind: ConfigMap\nmetadata: {{name: {name}}}\n")
}

fn review(host: &mut ProtectedHost, text: &str, gate: &Gate<'_>) {
    host.review_create(resolve(&kinds(), Some("payments"), text), gate);
}

/// The one request the host wants sent now: its id, the name of its object, its dry run.
fn next(host: &mut ProtectedHost, gate: &Gate<'_>) -> Option<(u64, String, bool)> {
    let tasks = host.pump_create(gate);
    match tasks.as_slice() {
        [] => None,
        [
            ProtectedTask::Create {
                id,
                target,
                dry_run,
            },
        ] => Some((*id, target.shown.name.clone(), *dry_run)),
        other => panic!("one at a time: {other:?}"),
    }
}

fn answer(host: &mut ProtectedHost, id: u64, dry_run: bool, result: EditResult) {
    host.apply(if dry_run {
        ProtectedInput::EditCheck { id, result }
    } else {
        ProtectedInput::Write { id, result }
    });
}

fn refused(code: Code) -> EditResult {
    EditResult::Failed {
        code,
        params: Params::new(),
        causes: Vec::new(),
    }
}

/// The events but the progress.
fn news(host: &mut ProtectedHost) -> Vec<Event> {
    let mut events = sent(host);
    events.retain(|event| !matches!(event, Event::CreateProgressed { .. }));
    events
}

/// Checks `text` with every dry run accepted, and returns the popup.
fn popup(host: &mut ProtectedHost, text: &str, gate: &Gate<'_>) -> CreateConfirmation {
    review(host, text, gate);
    while let Some((id, _, dry_run)) = next(host, gate) {
        assert!(dry_run, "nothing is created before the button");
        assert!(host.pump_create(gate).is_empty(), "one at a time");
        answer(host, id, true, EditResult::Accepted);
    }
    match news(host).as_slice() {
        [Event::CreateConfirmationRequired { confirmation }] => (**confirmation).clone(),
        other => panic!("{other:?}"),
    }
}

fn confirm(host: &mut ProtectedHost, request: u64, gate: &Gate<'_>) {
    let command = Command::ConfirmCreate { request };
    assert!(is_protected_command(&command) && !is_protected_stop_command(&command));
    assert!(host.handle(&command, gate).is_empty(), "the pump sends");
}

fn report(host: &mut ProtectedHost) -> CreateReport {
    match news(host).as_slice() {
        [Event::CreateFinished { report }] => (**report).clone(),
        other => panic!("{other:?}"),
    }
}

/// The codes of the problems of the one refusal, with the lines.
fn problems(host: &mut ProtectedHost) -> Vec<(Code, Option<u32>)> {
    match news(host).as_slice() {
        [Event::CreateRejected { problems }] => problems
            .iter()
            .map(|problem| (problem.code, problem.line))
            .collect(),
        other => panic!("{other:?}"),
    }
}

fn names(objects: &[kd_api::create::CreateObject]) -> Vec<&str> {
    objects.iter().map(|object| object.name.as_str()).collect()
}

#[test]
fn the_objects_are_created_one_after_the_other_once_confirmed() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    // The Namespace goes first, wherever it stands; its objects cannot be checked.
    let text = format!(
        "{}---\napiVersion: apps/v1\nkind: Deployment\nmetadata: {{name: api, namespace: \
         shop}}\n---\napiVersion: v1\nkind: Namespace\nmetadata: {{name: shop, namespace: x}}\n",
        config_map("a")
    );
    let shown = popup(&mut host, &text, &gate);
    assert_eq!(names(&shown.objects), ["shop", "a", "api"]);
    let places: Vec<_> = shown
        .objects
        .iter()
        .map(|object| (object.namespace.as_deref(), object.unchecked))
        .collect();
    assert_eq!(
        places,
        [
            (None, false),
            (Some("payments"), false),
            (Some("shop"), true)
        ]
    );
    let defaulted = shown.defaulted.expect("one names no namespace");
    assert_eq!(
        (defaulted.namespace.as_str(), defaulted.objects),
        ("payments", 1)
    );
    assert_eq!(shown.context, CONTEXT);

    confirm(&mut host, shown.request, &gate);
    let mut created = Vec::new();
    while let Some((id, name, dry_run)) = next(&mut host, &gate) {
        assert!(!dry_run);
        // The button pressed twice, and no second request before the answer.
        confirm(&mut host, shown.request, &gate);
        assert!(host.pump_create(&gate).is_empty());
        created.push(name);
        answer(&mut host, id, false, EditResult::Accepted);
        let events = sent(&mut host);
        assert!(
            matches!(events.as_slice(), [Event::CreateProgressed { progress }]
                if progress.step == CreateStep::Create
                    && progress.done as usize == created.len()
                    && progress.total == 3),
            "{events:?}"
        );
    }
    assert_eq!(created, ["shop", "a", "api"]);
    let report = report(&mut host);
    assert!(report.is_complete());
    assert_eq!(names(&report.created), ["shop", "a", "api"]);
    assert!(!host.create_runs());
}

#[test]
fn the_dry_runs_say_every_refusal_and_open_no_popup() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    let text = config_map("a") + &config_map("b") + &config_map("c");
    review(&mut host, &text, &gate);
    for result in [
        refused(Code::CreateExists),
        EditResult::Accepted,
        refused(Code::CreateForbidden),
    ] {
        let (id, _, dry_run) = next(&mut host, &gate).expect("a dry run");
        assert!(dry_run);
        answer(&mut host, id, true, result);
    }
    assert_eq!(next(&mut host, &gate), None);
    assert_eq!(
        problems(&mut host),
        [
            (Code::CreateExists, Some(2)),
            (Code::CreateForbidden, Some(10)),
        ]
    );
    // The cluster cannot be asked: said once, for no object.
    review(&mut host, &text, &gate);
    let (id, ..) = next(&mut host, &gate).expect("a dry run");
    answer(&mut host, id, true, refused(Code::WatchUnreachable));
    assert_eq!(next(&mut host, &gate), None);
    assert_eq!(problems(&mut host), [(Code::WatchUnreachable, None)]);
}

#[test]
fn a_refusal_stops_the_creation_and_the_report_says_what_is_left() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    let text = config_map("a") + &config_map("b") + &config_map("c");
    let shown = popup(&mut host, &text, &gate);
    confirm(&mut host, shown.request, &gate);
    let (id, ..) = next(&mut host, &gate).expect("a creation");
    answer(&mut host, id, false, EditResult::Accepted);
    let (id, ..) = next(&mut host, &gate).expect("a creation");
    answer(&mut host, id, false, refused(Code::CreateExists));
    assert_eq!(next(&mut host, &gate), None);
    let stopped = report(&mut host);
    assert_eq!(names(&stopped.created), ["a"]);
    assert_eq!(names(&stopped.not_sent), ["c"]);
    let problem = stopped.stopped.expect("what stopped it");
    assert_eq!(problem.code, Code::CreateExists);
    assert_eq!(
        problem.object.map(|object| object.name).as_deref(),
        Some("b")
    );

    // The session ends with nothing sent for the object: it is not refused, not sent.
    let shown = popup(&mut host, &text, &gate);
    confirm(&mut host, shown.request, &gate);
    let (id, ..) = next(&mut host, &gate).expect("a creation");
    answer(&mut host, id, false, refused(Code::ProtectedOffline));
    assert_eq!(next(&mut host, &gate), None);
    let offline = report(&mut host);
    assert_eq!(names(&offline.not_sent), ["a", "b", "c"]);
    assert_eq!(
        offline
            .stopped
            .map(|problem| (problem.code, problem.object)),
        Some((Code::ProtectedOffline, None))
    );
}

#[test]
fn cancel_forgets_the_popup_and_stops_before_the_next_object() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    assert!(is_protected_stop_command(&Command::CancelCreate));
    let text = config_map("a") + &config_map("b");

    // During the check: its answer opens nothing.
    review(&mut host, &text, &gate);
    let (id, ..) = next(&mut host, &gate).expect("a dry run");
    host.handle(&Command::CancelCreate, &gate);
    answer(&mut host, id, true, EditResult::Accepted);
    assert_eq!(next(&mut host, &gate), None);
    assert!(sent(&mut host).is_empty());

    // The popup: its number confirms nothing any more, nor after another popup.
    let shown = popup(&mut host, &text, &gate);
    host.handle(&Command::CancelCreate, &gate);
    confirm(&mut host, shown.request, &gate);
    assert_eq!(problems(&mut host), [(Code::ProtectedRequestStale, None)]);
    assert_eq!(next(&mut host, &gate), None);

    // While it creates: what is sent ends, the rest is not sent.
    let shown = popup(&mut host, &text, &gate);
    confirm(&mut host, shown.request, &gate);
    let (id, ..) = next(&mut host, &gate).expect("a creation");
    host.handle(&Command::CancelCreate, &gate);
    assert_eq!(next(&mut host, &gate), None);
    answer(&mut host, id, false, EditResult::Accepted);
    assert_eq!(next(&mut host, &gate), None);
    let stopped = report(&mut host);
    assert_eq!(names(&stopped.created), ["a"]);
    assert_eq!(names(&stopped.not_sent), ["b"]);
    assert_eq!(stopped.stopped, None);
    assert!(!stopped.is_complete());
}

/// Another identity, even one that comes and goes, stops for good.
#[test]
fn a_creation_stays_with_its_session() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let other = IdentityStatus::Confirmed {
        user: "mallory".to_string(),
        groups: Vec::new(),
    };
    let elsewhere = live(&other, CONTEXT);
    let offline = Gate {
        connected: false,
        ..live(&identity, CONTEXT)
    };
    let mut host = ProtectedHost::new();
    let text = config_map("a") + &config_map("b");

    review(&mut host, &text, &offline);
    assert_eq!(problems(&mut host), [(Code::ProtectedOffline, None)]);

    let shown = popup(&mut host, &text, &gate);
    confirm(&mut host, shown.request, &elsewhere);
    assert_eq!(problems(&mut host), [(Code::ProtectedRequestStale, None)]);

    let shown = popup(&mut host, &text, &gate);
    confirm(&mut host, shown.request, &gate);
    let (id, ..) = next(&mut host, &gate).expect("a creation");
    host.watch_group(&elsewhere);
    host.watch_group(&gate);
    answer(&mut host, id, false, EditResult::Accepted);
    assert_eq!(next(&mut host, &gate), None);
    let stopped = report(&mut host);
    assert_eq!(names(&stopped.created), ["a"]);
    assert_eq!(names(&stopped.not_sent), ["b"]);
    assert_eq!(
        stopped.stopped.map(|problem| problem.code),
        Some(Code::ProtectedRequestStale)
    );
}

/// Every reason is said, with its line, and nothing is sent.
#[test]
fn a_text_that_cannot_be_created_as_written_sends_nothing() {
    let identity = confirmed();
    let gate = live(&identity, CONTEXT);
    let mut host = ProtectedHost::new();
    let definition = "---\napiVersion: apiextensions.k8s.io/v1\nkind: CustomResourceDefinition\n\
                      metadata: {name: shops.acme.io}\nspec: {group: acme.io, names: {kind: \
                      Shop}}\n";
    let text = config_map("a")
        + &config_map("a")
        + definition
        + "---\napiVersion: acme.io/v1\nkind: Shop\nmetadata: {name: s}\n---\napiVersion: \
           acme.io/v1\nkind: Shelf\nmetadata: {name: s}\n---\napiVersion: v1\nkind: Secret\n\
           metadata: {name: s, namespace: ../x}\n";
    review(&mut host, &text, &gate);
    assert_eq!(next(&mut host, &gate), None);
    assert_eq!(
        problems(&mut host),
        [
            (Code::CreateDuplicate, Some(6)),
            (Code::CreateDefinitionFirst, Some(15)),
            (Code::CreateUnknownKind, Some(19)),
            (Code::ProtectedInvalidTarget, Some(23)),
        ]
    );
    review(&mut host, "", &gate);
    assert_eq!(problems(&mut host), [(Code::CreateEmpty, None)]);

    // No namespace in the context either: `default`.
    host.review_create(resolve(&kinds(), None, &config_map("a")), &gate);
    let (id, ..) = next(&mut host, &gate).expect("a dry run");
    answer(&mut host, id, true, EditResult::Accepted);
    next(&mut host, &gate);
    match news(&mut host).as_slice() {
        [Event::CreateConfirmationRequired { confirmation }] => {
            assert_eq!(
                confirmation.objects[0].namespace.as_deref(),
                Some("default")
            );
        }
        other => panic!("{other:?}"),
    }
}
