use kd_api::Code;

use super::*;
use crate::fixture::NOW;
use crate::fixture::deletion::{
    application_held, argo_controller, claim_held, just_asked, metrics_api, namespace_left,
    namespace_undiscovered, pod_lost, postgres, read,
};

fn state(state: &DeletionState, key: &ObjectKey, expanded: bool) -> WhyState {
    let input = DeletionInput { key, state };
    let context = Some("kind-dev");
    deletion_chain(&Catalog::french_utc(), input, expanded, true, context, NOW)
}

fn draw_with(deletion: Deletion, expanded: bool) -> WhyChain {
    let key = deletion.object.clone();
    match state(&read(deletion), &key, expanded) {
        WhyState::Shown(chain) => *chain,
        other => panic!("no chain: {other:?}"),
    }
}

fn draw(deletion: Deletion) -> WhyChain {
    draw_with(deletion, false)
}

fn plain_spaces(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn title(chain: &WhyChain) -> String {
    let parts: Vec<&str> = (chain.header.headline.iter())
        .map(|segment| segment.text.as_str())
        .collect();
    plain_spaces(&parts.concat())
}

/// Each step, cause first, then its edge.
fn way(chain: &WhyChain) -> Vec<String> {
    (chain.lines.iter())
        .map(|line| match line {
            WhyLine::Node(node) => format!("{} {}", node.kind, node.name),
            WhyLine::Edge(edge) => format!("← {}", edge.label),
            WhyLine::Group(group) => group.summary.clone(),
        })
        .collect()
}

fn notes(chain: &WhyChain) -> Vec<String> {
    let notes = chain.notes.iter();
    notes.map(|note| plain_spaces(&note.text)).collect()
}

/// The finalizers that nothing else explains: no controller, no Pod.
fn silent() -> Deletion {
    let mut deletion = application_held();
    deletion
        .blocks
        .retain(|block| block.what == Keeps::Finalizer);
    deletion
}

#[test]
fn a_claim_waits_for_its_pod_and_the_pod_opens() {
    let chain = draw(claim_held());
    assert_eq!(
        way(&chain),
        [
            "Pod payments/postgres-0",
            "← attend la fin de",
            "Finalizer kubernetes.io/pvc-protection",
            "← retenu par",
            "PersistentVolumeClaim payments/data-postgres-0",
        ]
    );
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    assert!(!chain.header.probable);
    let open = chain.open.as_ref().expect("the Pod opens");
    assert_eq!(open.target, postgres());
    // A finalizer is not an object: Enter on its step opens nothing of its own.
    let finalizer = chain.lines.iter().find_map(|line| match line {
        WhyLine::Node(node) if node.kind == "Finalizer" => Some(node),
        _ => None,
    });
    assert_eq!(finalizer.expect("its step").object, None);
}

#[test]
fn a_namespace_names_what_remains_and_folds_the_rest() {
    let mut deletion = namespace_left();
    if let Keeps::ObjectsLeft { left } = &mut deletion.blocks[0].what {
        let mut more = left.objects[2].clone();
        more.key.name = "redis-1".to_string();
        left.objects.push(more);
        left.total = Some(6);
    }
    let named = |lines: &[String]| {
        let named = lines.iter().filter(|line| line.contains(" checkout-old/"));
        named.count()
    };
    let folded = way(&draw(deletion.clone()));
    assert_eq!(named(&folded), 3);
    assert!(
        folded.contains(&"+3 autres objets".to_string()),
        "{folded:?}"
    );
    assert_eq!(
        folded.last().map(String::as_str),
        Some("Namespace checkout-old")
    );
    // The one the cluster named; the two others are only counted.
    assert_eq!(named(&way(&draw_with(deletion, true))), 4);
    // Its own finalizer is no step.
    assert!(!folded.iter().any(|line| line.starts_with("Finalizer")));
}

#[test]
fn what_is_broken_is_red_and_what_is_guessed_is_probable() {
    let api = draw(namespace_undiscovered());
    assert_eq!(api.header.gravity, Some(Gravity::Critical));
    assert!(!api.header.probable);
    assert_eq!(api.open.expect("it opens").target, metrics_api());
    let controller = draw(application_held());
    assert_eq!(controller.header.gravity, Some(Gravity::Critical));
    assert!(controller.header.probable, "another copy may do the work");
    assert_eq!(controller.cause().expect("a cause").tone, Tone::Probable);
    assert_eq!(controller.open.expect("it opens").target, argo_controller());
    let node = draw(pod_lost());
    assert_eq!(node.header.gravity, Some(Gravity::Critical));
    assert_eq!(
        title(&node),
        "Le Node worker-2 ne répond plus : rien ne dit que postgres-0 est arrêté"
    );
}

/// "Cause racine" has the tone of its step: red only when something is broken.
#[test]
fn what_only_waits_has_an_amber_cause() {
    let tag = |deletion| {
        let chain = draw(deletion);
        let cause = chain.cause().expect("a cause");
        (cause.tone, cause.tags[0].class)
    };
    let mut held = silent();
    held.blocks[0].certain = true;
    for waits in [claim_held(), namespace_left(), held] {
        assert_eq!(tag(waits), (Tone::Warning, HELD_CAUSE));
    }
    assert_eq!(tag(pod_lost()), (Tone::Critical, "root"));
}

#[test]
fn finalizers_that_nothing_explains_are_the_cause_themselves() {
    let chain = draw(silent());
    assert_eq!(chain.header.gravity, Some(Gravity::Attention));
    assert!(chain.open.is_none(), "a finalizer is not an object");
    assert_eq!(
        way(&chain).last().map(String::as_str),
        Some("Application argocd/checkout")
    );
    // Nothing keeps it that the app can see: said, without a cause.
    let mut nothing = silent();
    nothing.blocks.clear();
    nothing.finalizers.clear();
    let chain = draw(nothing);
    assert!(chain.cause().is_none());
    assert!(title(&chain).contains("checkout"), "{}", title(&chain));
}

/// Before 2 minutes: the same steps, but no cause, no severity.
#[test]
fn nothing_is_a_cause_before_it_is_late() {
    for deletion in [
        claim_held(),
        namespace_undiscovered(),
        application_held(),
        pod_lost(),
    ] {
        let late = way(&draw(deletion.clone()));
        let chain = draw(just_asked(deletion));
        assert_eq!(way(&chain), late);
        assert_eq!(chain.header.gravity, None);
        assert!(chain.cause().is_none() && chain.header.cause.is_none());
        assert!(chain.outcome.is_some());
    }
}

#[test]
fn a_refused_step_says_the_right_with_its_namespace() {
    let forbidden = |resource: &str| ChainRead::Forbidden {
        verb: "list".to_string(),
        resource: resource.to_string(),
    };
    let mut deletion = namespace_left();
    deletion.unread = vec![
        forbidden("externalsecrets.external-secrets.io"),
        forbidden("apiservices.apiregistration.k8s.io"),
        ChainRead::Failed {
            code: Code::WatchError,
        },
    ];
    let before = way(&draw(namespace_left()));
    let chain = draw(deletion);
    assert_eq!(way(&chain), before, "the rest stays");
    assert_eq!(notes(&chain).len(), 3, "{:?}", notes(&chain));
    let copied = plain_spaces(&chain.markdown());
    assert!(
        copied.contains("externalsecrets.external-secrets.io --namespace checkout-old"),
        "{copied}"
    );
    assert!(
        !copied.contains("apiservices.apiregistration.k8s.io --namespace"),
        "{copied}"
    );
}

/// The objects of the kind it defines are in any namespace: it has none itself.
#[test]
fn the_objects_of_a_definition_are_asked_for_in_every_namespace() {
    let forbidden = |resource: &str| ChainRead::Forbidden {
        verb: "list".to_string(),
        resource: resource.to_string(),
    };
    let mut deletion = silent();
    let kind = Kind::Resource(kd_api::resources::ResourceId::of(
        "apiextensions.k8s.io",
        "customresourcedefinitions",
    ));
    deletion.object = ObjectKey::cluster(kind, "widgets.example.com");
    deletion.kind_name = "CustomResourceDefinition".to_string();
    deletion.resource = "customresourcedefinitions.apiextensions.k8s.io".to_string();
    deletion.unread = vec![forbidden("widgets.example.com"), forbidden("nodes")];
    let copied = draw(deletion).markdown();
    for command in [
        "`kubectl auth can-i list widgets.example.com --all-namespaces --context=kind-dev`",
        "`kubectl auth can-i list nodes --context=kind-dev`",
    ] {
        assert!(copied.contains(command), "{command} in {copied}");
    }
}

/// "remain" holds the name of this Namespace: only the name is in mono.
#[test]
fn a_name_inside_a_word_of_the_title_is_no_name() {
    let mut deletion = namespace_left();
    deletion.object.name = "main".to_string();
    let key = deletion.object.clone();
    let state = read(deletion);
    let input = DeletionInput {
        key: &key,
        state: &state,
    };
    let catalog = Catalog::english_utc();
    let WhyState::Shown(chain) = deletion_chain(&catalog, input, false, false, None, NOW) else {
        panic!("a chain");
    };
    assert_eq!(title(&chain), "4 objects remain in main");
    let headline = &chain.header.headline;
    let mono = headline.iter().filter(|segment| segment.mono);
    assert_eq!(mono.count(), 1, "{headline:?}");
    let last = headline.last().expect("the name");
    assert!(last.mono && last.text == "main", "{headline:?}");
}

#[test]
fn before_and_after_the_reading() {
    let key = claim_held().object;
    assert!(matches!(
        state(&DeletionState::Reading, &key, false),
        WhyState::Waiting { .. }
    ));
    assert!(matches!(
        state(&DeletionState::Gone, &key, false),
        WhyState::Empty(_)
    ));
}

/// "Copier la chaîne": the cause, the times and the steps, in Markdown.
#[test]
fn the_copy_says_since_when_and_what_keeps_it() {
    let copied = plain_spaces(&draw(claim_held()).markdown());
    for part in [
        "data-postgres-0",
        "Suppression demandée",
        "il y a 2d14h",
        "Pod `payments/postgres-0` · Cause racine",
        "kubernetes.io/pvc-protection",
        "kind-dev",
    ] {
        assert!(copied.contains(part), "{part} in {copied}");
    }
}
