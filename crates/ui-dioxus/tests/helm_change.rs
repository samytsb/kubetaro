//! The changes of a Helm release on screen, rendered headless with dioxus-ssr: the editor of
//! an upgrade, what it changes, its popup, the roll back, the change that runs and how it
//! ended.
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_api::Code;
use kd_api::codes::param;
use kd_api::edit::EditDraft;
use kd_api::helm_change::{
    ChangeGoal, ChangeProblem, ChangeStep, HelmProgram, KeptChart, OperationState,
};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::helm::{WITNESS, detail_over_list, list, release};
use kd_ui_dioxus::fixture::helm_change::{
    LATEST, action, operation, page, rollback, rollback_review, said, upgrade, upgrade_review,
    values, versions, view,
};
use kd_ui_dioxus::protected::fixture::{confirmation, popup_open};
use kd_ui_dioxus::release_changes::{ChangeUi, SourceKind, Wanted, changed_lines};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

type Page = (Fixture, UiState);

fn render_in(name: &str, (fixture, mut ui): Page, locale: Locale) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    ui.window = WINDOW;
    ui.language = locale;
    let context = AppContext {
        source: Source::fixture(fixture),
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
    for key in ["kinds.helm.", "release_change.", "[?"] {
        assert!(!html.contains(key), "{name} shows the key of a text");
    }
    dump_page_at(name, &html, &catalog, WINDOW);
    html
}

/// Renders the page in both lights, and gives the day one.
fn render(name: &str, page: impl Fn() -> Page) -> String {
    let (fixture, mut ui) = page();
    ui.light.system = Light::Night;
    render_in(&format!("{name}-night"), (fixture, ui), Locale::Fr);
    render_in(name, page(), Locale::Fr)
}

/// The buttons of `html` that hold `label`, each up to its end.
fn button<'h>(html: &'h str, label: &str) -> &'h str {
    html.split("<button")
        .skip(1)
        .map(|part| part.split("</button>").next().unwrap_or(part))
        .find(|part| part.contains(label))
        .unwrap_or_else(|| panic!("no button {label}"))
}

fn with_helm((fixture, ui): Page) -> Page {
    fixture.releases.draw_program(HelmProgram::Found);
    (fixture, ui)
}

fn type_values(change: &mut ChangeUi) {
    let after = values()
        .replace("2026.12.3", "2026.12.4")
        .replace("replicas: 4", "replicas: 6");
    change.draft.lines = changed_lines(&values(), &after);
    change.draft.text = std::sync::Arc::new(EditDraft::new(after));
}

fn editor(problem: Option<ChangeProblem>) -> Page {
    with_helm(page(upgrade(ChangeStep::Editing { problem }), |change| {
        type_values(change);
        change.versions = versions();
        change.draft.source = SourceKind::Repository;
        change.draft.picked = Some(("example/web-service".to_string(), "4.3.0".to_string()));
    }))
}

fn reviewed(goal: ChangeGoal) -> Page {
    let (review, wanted) = match goal {
        ChangeGoal::Upgrade => (upgrade_review(), upgrade as fn(ChangeStep) -> _),
        ChangeGoal::Rollback { .. } => (rollback_review(), rollback as fn(ChangeStep) -> _),
    };
    with_helm(page(
        wanted(ChangeStep::Reviewed(std::sync::Arc::new(review))),
        |_| {},
    ))
}

fn popup(goal: ChangeGoal, flux: bool) -> Page {
    let (mut fixture, ui) = reviewed(goal);
    let mut review = match goal {
        ChangeGoal::Upgrade => upgrade_review(),
        ChangeGoal::Rollback { .. } => rollback_review(),
    };
    review.flux = flux;
    let step = ChangeStep::Reviewed(std::sync::Arc::new(review));
    fixture
        .releases
        .draw_view(view(goal, step, KeptChart::Whole));
    fixture.data.protected.confirmation = Some(Box::new(confirmation(1, action(goal, false))));
    (fixture, popup_open(ui, 1))
}

fn overview(goal: ChangeGoal, state: OperationState) -> Page {
    let (fixture, ui) = with_helm(detail_over_list(None));
    fixture.releases.draw_operation(operation(goal, state));
    (fixture, ui)
}

#[test]
fn the_actions_come_with_helm_and_their_absence_says_why() {
    let html = render("helm-actions", || with_helm(detail_over_list(None)));
    assert!(!button(&html, "Mettre à jour…").contains("disabled"));
    assert!(!button(&html, "Revenir en arrière…").contains("disabled"));
    assert!(!html.contains("installez helm"));
    // Nothing until it was looked for, then the sentence.
    let html = render("helm-looking", || detail_over_list(None));
    assert!(!html.contains("Mettre à jour…") && !html.contains("installez helm"));
    let html = render("helm-missing", || {
        let (fixture, ui) = detail_over_list(None);
        fixture.releases.draw_program(HelmProgram::Missing);
        (fixture, ui)
    });
    assert!(!html.contains("Mettre à jour…"));
    assert!(html.contains("installez helm"));
    // The list has no bar: the menu of a row does.
    let html = render("helm-list-found", || with_helm(list()));
    assert!(!html.contains("installez helm"));
}

#[test]
fn the_editor_holds_the_whole_values_and_the_versions() {
    let html = render("helm-upgrade-editor", || editor(None));
    assert!(html.contains("Préparer la révision 15"));
    assert!(html.contains("remplacent toutes celles de la révision 14"));
    assert!(html.contains("2 lignes modifiées"));
    assert!(html.contains("Garder web-service 4.2.1"));
    for text in [
        "4.4.0",
        "la plus récente",
        "en place",
        "example/web-service",
    ] {
        assert!(html.contains(text), "{text}");
    }
    assert!(button(&html, "4.3.0").contains("aria-pressed=\"true\""));
    assert!(!button(&html, "Voir ce qui change").contains("disabled"));
    // The page has the place of the tabs, and its own buttons that of the bar.
    assert!(!html.contains("role=\"tablist\""));
    assert!(!html.contains("Mettre à jour…"));
}

/// The button that `helm repo update` dims keeps the focus: disabled, it would leave the page
/// with no key that works.
#[test]
fn the_button_that_reads_the_versions_again_is_dimmed_and_not_disabled() {
    let html = render("helm-upgrade-versions-again", || {
        let (fixture, mut ui) = editor(None);
        if let Some(change) = ui
            .detail
            .as_mut()
            .and_then(|detail| detail.release.change.as_mut())
        {
            change.versions.reads = true;
        }
        (fixture, ui)
    });
    let again = button(&html, "Actualiser");
    assert!(again.contains("aria-disabled=\"true\""), "{again}");
    assert!(!again.contains(" disabled"), "{again}");
}

#[test]
fn a_chart_with_dependencies_has_to_come_from_elsewhere() {
    let page = || {
        let kept = KeptChart::Depends(vec!["redis".to_string(), "postgresql".to_string()]);
        let step = ChangeStep::Editing { problem: None };
        with_helm(page(view(ChangeGoal::Upgrade, step, kept), |change| {
            assert_eq!(change.draft.source, SourceKind::Repository);
            change.draft.source = SourceKind::Address;
            change.draft.reference = "oci://registry.example.io/charts/web-service".to_string();
            change.draft.version = "4.3.0".to_string();
        }))
    };
    let html = render("helm-upgrade-depends", page);
    assert!(html.contains("ce chart dépend de redis, postgresql"));
    assert!(button(&html, "Garder web-service 4.2.1").contains("disabled"));
    assert!(html.contains("oci://registry.example.io/charts/web-service"));
}

#[test]
fn nothing_is_simulated_before_a_chart_is_chosen() {
    let step = || ChangeStep::Editing { problem: None };
    let html = render("helm-upgrade-nothing-picked", || {
        with_helm(page(upgrade(step()), |change| {
            change.draft.source = SourceKind::Repository;
            change.versions = versions();
        }))
    });
    assert!(button(&html, "Voir ce qui change").contains("disabled"));
    let html = render("helm-upgrade-local", || {
        with_helm(page(upgrade(step()), |change| {
            change.draft.source = SourceKind::Local;
            change.draft.path = Some("/work/charts/web-service".into());
        }))
    });
    assert!(html.contains("/work/charts/web-service"));
    assert!(!button(&html, "Voir ce qui change").contains("disabled"));
}

#[test]
fn a_refused_simulation_keeps_what_was_typed() {
    let answer = "Error: UPGRADE FAILED: values don't meet the specifications of the schema";
    let html = render("helm-upgrade-refused", || {
        editor(Some(ChangeProblem::Said(Some(said(answer)))))
    });
    assert!(html.contains("meet the specifications of the schema"));
    assert!(html.contains("2 lignes modifiées"));
    let html = render("helm-upgrade-changed", || {
        editor(Some(ChangeProblem::Changed))
    });
    let reload = button(&html, "Recharger");
    assert!(!reload.contains("disabled"), "{reload}");
    // Offline nothing would be read, and what was typed would go.
    let html = render("helm-upgrade-changed-offline", || {
        let (mut fixture, ui) = editor(Some(ChangeProblem::Changed));
        fixture.status.connection.unreachable = true;
        (fixture, ui)
    });
    let reload = button(&html, "Recharger");
    assert!(reload.contains("aria-disabled=\"true\""), "{reload}");
    assert!(reload.contains("title=\"Hors ligne"), "{reload}");
    let html = render("helm-upgrade-checking", || {
        with_helm(page(upgrade(ChangeStep::Checking), type_values))
    });
    let check = button(&html, "Simulation par helm…");
    assert!(check.contains("aria-disabled=\"true\""), "{check}");
    assert!(!check.contains(" disabled"), "it keeps the focus: {check}");
    assert!(html.contains("readonly"));
}

/// The account may not read the Secret of the release: the page says what to check, once.
#[test]
fn a_refused_secret_shows_the_command_to_check() {
    let command = "kubectl auth can-i get secrets --namespace=shop --context=staging";
    let refused = ChangeProblem::Unread {
        code: Code::RevealForbidden,
        params: [
            (param::NAMESPACE, "shop"),
            (param::NAME, "sh.helm.release.v1.web.v14"),
            (param::COMMAND, command),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .into(),
    };
    for (name, change) in [
        ("helm-upgrade-unread", upgrade as fn(ChangeStep) -> _),
        ("helm-rollback-unread", rollback),
    ] {
        let html = render(name, || {
            with_helm(page(change(ChangeStep::Failed(refused.clone())), |_| {}))
        });
        assert!(html.contains("Lecture du Secret shop/sh.helm.release.v1.web.v14 refusée (403)"));
        assert_eq!(html.matches(command).count(), 1, "{name}");
        button(&html, "Copier la commande");
        button(&html, "Recharger");
    }
}

#[test]
fn what_changes_is_shown_object_by_object_without_a_secret() {
    let html = render("helm-upgrade-review", || reviewed(ChangeGoal::Upgrade));
    assert!(html.contains("Ce qui change avec la révision 15"));
    for text in [
        "3 modifiés",
        "1 ajouté",
        "1 supprimé",
        "2 autres objets ne changent pas",
        "spec.template.spec.containers[web].image",
        "1 valeur masquée",
        "checkout-api-legacy",
        "avant la mise à jour",
        "checkout-api-migrate",
    ] {
        assert!(html.contains(text), "{text}");
    }
    // The first object is unfolded, the others are not.
    let objects = html.split("hu-objs").nth(1).expect("the objects");
    assert_eq!(objects.matches("aria-expanded=\"true\"").count(), 1);
    assert!(!html.contains("data.LOG_LEVEL"));
    assert!(!html.contains(WITNESS));
    assert!(!button(&html, "Mettre à jour…").contains("disabled"));
}

#[test]
fn a_roll_back_shows_the_revisions_and_what_changes() {
    let html = render("helm-rollback", || {
        reviewed(ChangeGoal::Rollback { to: 12 })
    });
    assert!(html.contains("Revenir à la révision 12"));
    assert!(html.contains("sous le numéro 15"));
    assert!(html.contains("Vers quelle révision"));
    assert!(html.contains("4.1.3"));
    assert!(html.contains("database.password"));
    assert!(!html.contains(WITNESS));
    // The one in place cannot be chosen.
    let current = html
        .split("<button")
        .find(|part| part.contains("helm-rev") && part.contains("en place"))
        .expect("the current revision");
    assert!(current.contains("disabled"));
    let html = render("helm-rollback-failed", || {
        with_helm(page(
            rollback(ChangeStep::Failed(ChangeProblem::Pending)),
            |_| {},
        ))
    });
    assert!(html.contains("Vers quelle révision"));
    assert!(html.contains("Recharger"));
    assert!(button(&html, "Revenir à la révision 12…").contains("aria-disabled=\"true\""));
}

#[test]
fn a_release_with_one_revision_has_nothing_to_go_back_to() {
    let html = render("helm-rollback-only", || {
        let (mut fixture, mut ui) = with_helm(detail_over_list(None));
        if let Some(detail) = fixture.data.detail.as_mut()
            && let kd_api::detail::DetailSummary::Resource(shown) = &mut detail.summary
            && let Some(history) = shown.release.as_mut()
        {
            history.history.truncate(1);
        }
        let table = ui.active_table();
        kd_ui_dioxus::release_changes::start(
            &mut ui,
            table,
            release(),
            Wanted::Rollback { to: None },
        );
        (fixture, ui)
    });
    assert!(html.contains("aucune révision plus ancienne vers laquelle revenir"));
}

#[test]
fn the_popup_says_what_is_replaced_and_what_the_chart_runs() {
    let html = render("helm-upgrade-popup", || popup(ChangeGoal::Upgrade, false));
    let dialog = html.split("protected-confirm").nth(1).expect("the popup");
    for text in [
        "Mettre à jour la release checkout-api",
        "Release",
        "checkout-api",
        "4.2.1",
        "4.3.0",
        "3 modifiés",
        "Job checkout-api-migrate",
        "Revenir à la révision 14 si la mise à jour échoue",
    ] {
        assert!(dialog.contains(text), "{text}");
    }
    assert!(!dialog.contains("Flux"));
    assert!(!html.contains(WITNESS));
    let html = render("helm-rollback-popup", || {
        popup(ChangeGoal::Rollback { to: 12 }, true)
    });
    let dialog = html.split("protected-confirm").nth(1).expect("the popup");
    assert!(dialog.contains("Flux"));
    assert!(!dialog.contains("si la mise à jour échoue"));
    // The change is no longer the one prepared: it cannot be confirmed.
    let html = render("helm-popup-gone", || {
        let (fixture, ui) = popup(ChangeGoal::Upgrade, false);
        fixture.releases.forget();
        (fixture, ui)
    });
    let dialog = html.split("protected-confirm").nth(1).expect("the popup");
    assert!(button(dialog, "Mettre à jour").contains("disabled"));
}

#[test]
fn a_change_that_runs_dims_the_actions() {
    let html = render("helm-running", || {
        overview(ChangeGoal::Upgrade, OperationState::Running)
    });
    assert!(html.contains("Mise à jour vers la révision 15"));
    assert!(button(&html, "Mettre à jour…").contains("aria-disabled=\"true\""));
    assert!(button(&html, "Revenir en arrière…").contains("aria-disabled=\"true\""));
    assert_eq!(html.contains("Arrêter…"), cfg!(unix));
    // `helm rollback` cannot be stopped.
    let html = render("helm-rolling-back", || {
        overview(ChangeGoal::Rollback { to: 12 }, OperationState::Running)
    });
    assert!(!html.contains("Arrêter…"));
    let html = render("helm-stop-asked", || {
        let (fixture, mut ui) = overview(ChangeGoal::Upgrade, OperationState::Running);
        if let Some(detail) = ui.detail.as_mut() {
            detail.release.stop_asked = Some(7);
        }
        (fixture, ui)
    });
    assert_eq!(html.contains("Laisser finir"), cfg!(unix));
}

#[test]
fn a_failure_keeps_what_helm_said_and_offers_the_revision_before() {
    let answer = "Error: UPGRADE FAILED: cannot patch \"checkout-api\" with kind Deployment: \
                  admission webhook \"policy.example.io\" denied the request: the image must \
                  come from registry.example.io";
    let failed = |reverted| OperationState::Failed {
        problem: ChangeProblem::Said(Some(said(answer))),
        reverted,
    };
    let page = |reverted| {
        let (mut fixture, ui) = overview(ChangeGoal::Upgrade, failed(reverted));
        if let Some(detail) = fixture.data.detail.as_mut()
            && let kd_api::detail::DetailSummary::Resource(shown) = &mut detail.summary
            && let Some(history) = shown.release.as_mut()
            && let Some(mut last) = history.latest().cloned()
        {
            last.revision = LATEST + 1;
            last.status = "failed".to_string();
            history.history.insert(0, last);
        }
        (fixture, ui)
    };
    let html = render("helm-failed", || page(false));
    assert!(html.contains("La mise à jour vers la révision 15 a échoué"));
    assert!(html.contains("must come from registry.example.io"));
    assert!(html.contains("Revenir à la révision 14…"));
    assert!(html.contains("Fermer"));
    let html = render("helm-failed-reverted", || page(true));
    assert!(!html.contains("Revenir à la révision 14…"));
    let html = render("helm-stopped", || {
        overview(ChangeGoal::Upgrade, OperationState::Stopped)
    });
    assert!(html.contains("Fermer"));
}

#[test]
fn every_language_has_its_pages() {
    for locale in Locale::ALL {
        let goals = [ChangeGoal::Upgrade, ChangeGoal::Rollback { to: 12 }];
        for (name, goal) in ["upgrade", "rollback"].into_iter().zip(goals) {
            render_in(
                &format!("helm-{name}-popup-{locale}"),
                popup(goal, true),
                locale,
            );
            render_in(
                &format!("helm-{name}-running-{locale}"),
                overview(goal, OperationState::Running),
                locale,
            );
        }
        render_in(
            &format!("helm-editor-{locale}"),
            editor(Some(ChangeProblem::Offline)),
            locale,
        );
    }
}
