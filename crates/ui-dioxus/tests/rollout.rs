//! The versions of a Deployment and its rollback on screen, rendered headless with
//! dioxus-ssr in French: the "Versions" section of the detail (read, being read, refused,
//! paused, managed by Argo CD), the popup while it reads and with what changes, the bar and
//! the answers of the host.

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::detail::{ConditionState, ConditionView, DetailSummary, DetailTab};
use kd_api::edit::{EditChange, EditChangeKind};
use kd_api::protected::ProtectedAction;
use kd_api::rollout::{ArgoTracking, RollbackFacts, RolloutHistory, RolloutRevision, RolloutState};
use kd_api::time::UnixMillis;
use kd_api::{Code, Event, Params};
use kd_catalog::Catalog;
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::{NOW, detail_ui, resource_detail};
use kd_ui_dioxus::protected::fixture::{
    CONTEXT, IDENTITY, deployment, live_fixture, popup_open, write_confirmation,
};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

/// The page `name`, drawn twice as the clock does. Written in both modes for a look at it
/// when `KD_DIOXUS_DUMP_DIR` is set. Returned with plain spaces before the French colons.
fn page(name: &str, fixture: Fixture, ui: UiState) -> String {
    let source = Source::fixture(fixture);
    let draw = |name: &str, light: Light| {
        let catalog = Catalog::french_utc();
        let mut ui = ui.clone();
        ui.window = WINDOW;
        ui.light.system = light;
        let context = AppContext {
            source: source.clone(),
            catalog: catalog.clone(),
            preferences: None,
            initial: ui,
            downloads: None,
        };
        let mut dom = VirtualDom::new(App).with_root_context(context);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        dom.mark_all_dirty();
        dom.render_immediate_to_vec();
        assert_eq!(dioxus_ssr::render(&dom), html, "{name}, drawn again");
        dump_page_at(name, &html, &catalog, WINDOW);
        html
    };
    draw(&format!("{name}-night"), Light::Night);
    draw(name, Light::Day).replace(['\u{a0}', '\u{202f}'], " ")
}

/// `text` as the renderer escapes it in a text node.
fn esc(text: &str) -> String {
    text.replace('&', "&#38;").replace('\'', "&#39;")
}

fn in_order(text: &str, parts: &[&str]) {
    let mut last = 0;
    for part in parts {
        let part = esc(part);
        let at = text[last..]
            .find(&part)
            .unwrap_or_else(|| panic!("{part} missing or out of order in {}", &text[last..]));
        last += at + part.len();
    }
}

/// The tag of the button whose text is `label`.
fn button<'a>(html: &'a str, label: &str) -> &'a str {
    let label = esc(label);
    let at = html
        .find(&format!("{label}<"))
        .unwrap_or_else(|| panic!("no {label:?} in the page"));
    let start = html[..at].rfind("<button").expect("a button");
    &html[start..at]
}

/// The popup on screen: from its first class to the end of the page.
fn popup(html: &str) -> &str {
    &html[html.find("protected-confirm").expect("the popup")..]
}

const DAY: UnixMillis = 24 * 60 * 60 * 1000;

fn days_ago(days: i64) -> UnixMillis {
    NOW - days * DAY
}

fn image(tag: &str) -> String {
    format!("registry.example.com/checkout/api:{tag}")
}

/// The images of `from` and `to`, as a change of the template.
fn image_change(from: &str, to: &str) -> EditChange {
    EditChange {
        path: "spec.containers[api].image".to_string(),
        kind: EditChangeKind::Changed,
        before: Some(format!("\"{}\"", image(from))),
        after: Some(format!("\"{}\"", image(to))),
        masked: false,
    }
}

fn memory_change() -> EditChange {
    EditChange {
        path: "spec.containers[api].resources.limits.memory".to_string(),
        kind: EditChangeKind::Changed,
        before: Some("\"512Mi\"".to_string()),
        after: Some("\"256Mi\"".to_string()),
        masked: false,
    }
}

fn version(revision: u64, tag: &str, days: i64, changes: Vec<EditChange>) -> RolloutRevision {
    RolloutRevision {
        revision,
        replica_set: format!("api-{revision}"),
        created_at: days_ago(days),
        images: vec![image(tag)],
        changes,
        ..RolloutRevision::default()
    }
}

/// Four versions: the fourth runs, the third is still rolling away.
fn history() -> RolloutHistory {
    let mut current = version(4, "2.4.0", 1, Vec::new());
    current.current = true;
    (current.pods, current.ready) = (3, 1);
    current.change_cause = Some("release 2.4".to_string());
    let mut third = version(3, "2.3.1", 9, vec![image_change("2.4.0", "2.3.1")]);
    (third.pods, third.ready) = (2, 2);
    RolloutHistory {
        uid: "u-api".to_string(),
        revisions: vec![
            current,
            third,
            version(
                2,
                "2.3.0",
                20,
                vec![image_change("2.4.0", "2.3.0"), memory_change()],
            ),
        ],
        ..RolloutHistory::default()
    }
}

/// The detail of the Deployment with its versions in `state`.
fn detail(state: Option<RolloutState>) -> Fixture {
    let mut detail = resource_detail(deployment(), Vec::new(), None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.kind_name = "Deployment".to_string();
        summary.api_version = "apps/v1".to_string();
        summary.conditions = vec![ConditionView {
            condition_type: "Available".to_string(),
            status: ConditionState::True,
            reason: Some("MinimumReplicasAvailable".to_string()),
            message: Some("Deployment has minimum availability.".to_string()),
            last_transition_at: Some(days_ago(40)),
        }];
    }
    let mut fixture = live_fixture(detail);
    if let Some(state) = state {
        kd_ui_dioxus::rollout::apply(
            &mut fixture.data.rollout,
            Event::RolloutUpdated {
                deployment: deployment(),
                state,
            },
        );
    }
    fixture
}

fn read(history: RolloutHistory) -> Option<RolloutState> {
    Some(RolloutState::Read { history })
}

fn ui() -> UiState {
    detail_ui(deployment(), DetailTab::Overview)
}

/// The section, from its title to the end of the page.
fn section(html: &str) -> &str {
    &html[html.find("versions-part").expect("the versions")..]
}

fn rollback(revision: Option<u64>) -> ProtectedAction {
    ProtectedAction::Rollback {
        object: deployment(),
        revision,
    }
}

/// The popup of a rollback over the detail; `facts`: what the host read.
fn popup_page(name: &str, revision: Option<u64>, facts: Option<RollbackFacts>) -> String {
    let mut confirmation = write_confirmation(31, rollback(revision), "Deployment", Vec::new());
    confirmation.write.as_mut().expect("the facts").rollback = facts.map(Box::new);
    let mut fixture = detail(read(history()));
    fixture.data.protected.confirmation = Some(Box::new(confirmation));
    page(name, fixture, popup_open(ui(), 31))
}

fn facts() -> RollbackFacts {
    RollbackFacts {
        from: Some(4),
        to: 2,
        replica_set: "api-2".to_string(),
        created_at: days_ago(20),
        images: vec![image("2.3.0")],
        changes: vec![image_change("2.4.0", "2.3.0"), memory_change()],
        more: 0,
        argo_cd: None,
    }
}

#[test]
fn the_detail_lists_the_versions_and_offers_the_way_back() {
    let mut ui = ui();
    kd_ui_dioxus::rollout::toggle(&mut ui.rollout, &deployment(), 2);
    let html = page("rollout-versions", detail(read(history())), ui);
    in_order(
        section(&html),
        &[
            "Versions",
            "<b>4</b>",
            "actuelle",
            "1/3 Pods",
            "registry.example.com/checkout/api:2.4.0",
            "release 2.4",
            "<b>3</b>",
            "2/2 Pods",
            "1 changement",
            "aria-label=\"Revenir à la version 3…\"",
            "Revenir à cette version…",
            "<b>2</b>",
            "aucun Pod",
            "aria-expanded=\"true\"",
            "2 changements",
            "aria-label=\"Revenir à la version 2…\"",
            "Ce que change un retour à la version 2",
            "spec.containers[api].image",
            "spec.containers[api].resources.limits.memory",
            "256Mi",
        ],
    );
    let versions = section(&html);
    // Not the class of the notice of a new version, whose look would come with it.
    assert_eq!(versions.matches("class=\"rver").count(), 3);
    assert!(!versions.contains("class=\"version\""), "{versions}");
    assert_eq!(
        versions.matches(&esc("Revenir à cette version…")).count(),
        2
    );
    assert!(!button(versions, "Revenir à cette version…").contains("disabled"));
    // The bar goes back to the version before, after the restart.
    in_order(
        &html,
        &["Redémarrer…", "Revenir en arrière…", "Éditer", "Supprimer…"],
    );
}

#[test]
fn argo_cd_and_a_paused_rollout_are_said_before_the_versions() {
    let mut managed = history();
    managed.argo_cd = Some(ArgoTracking {
        application: Some("shop".to_string()),
    });
    managed.more = 3;
    let html = page("rollout-argo", detail(read(managed)), ui());
    in_order(
        section(&html),
        &[
            "Argo CD gère ce Deployment (Application shop) : il remettra la version de Git",
            "<b>4</b>",
            "3 versions plus anciennes ne sont pas affichées",
        ],
    );

    let mut paused = history();
    paused.paused = true;
    let html = page("rollout-paused", detail(read(paused)), ui());
    let versions = section(&html);
    in_order(
        versions,
        &[
            "Son déploiement est en pause",
            "kubectl rollout resume deployment/",
        ],
    );
    let back = button(versions, "Revenir à cette version…");
    assert!(
        back.contains("aria-disabled=\"true\"")
            && back.contains("aria-describedby=\"rollout-paused\"")
    );
    // On the words, not on the note: WebKitGTK reads nothing of an element with that role.
    assert!(versions.contains("<span id=\"rollout-paused\">Son déploiement est en pause"));
}

#[test]
fn the_versions_are_read_refused_or_none() {
    let html = page("rollout-reading", detail(None), ui());
    assert!(section(&html).contains(&esc("Lecture des versions…")));

    let html = page(
        "rollout-none",
        detail(read(RolloutHistory::default())),
        ui(),
    );
    assert!(section(&html).contains(&esc("Aucune version n'est gardée")));

    let command = format!(
        "kubectl auth can-i list replicasets.apps --namespace=payments --context={CONTEXT}"
    );
    let params: Params = [
        (param::KIND, "ReplicaSet"),
        (param::NAMESPACE, "payments"),
        (param::NAME, "api"),
        (param::USER, IDENTITY),
        (param::COMMAND, &command),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .collect();
    let failed = RolloutState::Failed {
        code: Code::ReadForbidden,
        params,
    };
    let html = page("rollout-forbidden", detail(Some(failed)), ui());
    in_order(
        section(&html),
        &[
            "Les versions ne peuvent pas être lues",
            " <code class=\"banner-code\">read.forbidden<",
            &command,
            "Copier la commande",
        ],
    );
}

#[test]
fn the_popup_reads_the_version_then_says_what_changes() {
    let html = popup_page("rollback-reading", None, None);
    let reading = popup(&html);
    in_order(
        reading,
        &[
            "Revenir en arrière : Deployment",
            "Version",
            "…",
            "Images",
            "Remettre le modèle de Pod de la version précédente (kubectl rollout undo)",
            "Changements",
            "Lecture des versions…",
        ],
    );
    assert!(button(reading, "Revenir en arrière").contains("disabled"));
    assert!(!button(reading, "Annuler").contains("disabled"));

    let html = popup_page("rollback", Some(2), Some(facts()));
    let ready = popup(&html);
    in_order(
        ready,
        &[
            "<code class=\"before\">4</code>",
            "<code class=\"after\">2</code>",
            "registry.example.com/checkout/api:2.3.0",
            "kubectl rollout undo --to-revision=2",
            "Changements",
            "spec.containers[api].image",
            "spec.containers[api].resources.limits.memory",
            "Le nombre de réplicas ne change pas.",
        ],
    );
    assert!(!ready.contains("Argo CD"));
    let submit = button(ready, "Revenir en arrière");
    assert!(submit.contains("btn primary") && !submit.contains("disabled"));

    let mut managed = facts();
    managed.argo_cd = Some(ArgoTracking { application: None });
    let html = popup_page("rollback-argo", Some(2), Some(managed));
    in_order(
        popup(&html),
        &[
            "write-notes",
            "Argo CD gère ce Deployment : il remettra la version de Git",
            "Annuler",
        ],
    );
}

#[test]
fn the_answers_never_leave_the_action_off() {
    let mut fixture = detail(read(history()));
    fixture.data.protected.apply(Event::WriteApplied {
        action: rollback(Some(2)),
        kind_name: "Deployment".to_string(),
        job: None,
    });
    let html = page("rollback-toast", fixture, ui());
    assert!(html.contains("Retour en arrière demandé : Deployment"));

    let params = |revision: &str| -> Params {
        [
            (param::KIND, "Deployment"),
            (param::NAMESPACE, "payments"),
            (param::NAME, "api"),
            (param::REVISION, revision),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
    };
    for (code, params) in [
        (Code::WriteRevisionGone, params("2")),
        (Code::WriteRevisionCurrent, params("2")),
        (Code::WriteRolloutPaused, params("2")),
        (Code::WriteConflict, params("2")),
    ] {
        let mut fixture = detail(read(history()));
        fixture.data.protected.apply(Event::ActionUnavailable {
            action: rollback(Some(2)),
            code,
            params: params.clone(),
        });
        let html = page("rollback-refused", fixture, ui());
        let message = Catalog::french_utc()
            .message(code, &params, NOW)
            .replace(['\u{a0}', '\u{202f}'], " ");
        assert!(html.contains(&esc(&message)), "{code}: {message}");
        assert!(!button(&html, "Revenir en arrière…").contains("disabled"));
        assert!(!button(section(&html), "Revenir à cette version…").contains("disabled"));
    }
}
