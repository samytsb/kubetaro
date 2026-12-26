//! The dialog "Incident report…", rendered headless with dioxus-ssr: its text, its parts, what
//! it says before the text is pasted, and the buttons that open it (Y1 to Y9 of
//! `docs/behaviour.md`); then a report over the live host and the in-process fake cluster.
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::changes::ChangeQuery;
use kd_api::detail::{DetailStatus, DetailTab};
use kd_api::reach::BreakKind;
use kd_api::rows::Severity;
use kd_api::{Command, Kind, ObjectKey};
use kd_catalog::incident::Length;
use kd_catalog::{Catalog, Locale};
use kd_shell::testkit::{Scenario, secret_witness, start_live_in_process};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::incident::{crash, denied, incident_ui, incident_view};
use kd_ui_dioxus::fixture::reach::{data, serve, service, stopped, to_service, wrong_label};
use kd_ui_dioxus::fixture::scaling;
use kd_ui_dioxus::fixture::{
    detail_fixture, detail_pod, detail_ui, issue_list, issues_ui, issues_view, pod_detail,
    resource_detail,
};
use kd_ui_dioxus::incident::{Around, IncidentUi, Said, Subject, write};
use kd_ui_dioxus::protected::fixture::live_fixture;
use kd_ui_dioxus::source::{Fixture, HostData, Source};
use kd_ui_dioxus::state::{UiState, WindowSize};
use kd_ui_dioxus::ui::{App, AppContext};

const WINDOW: WindowSize = WindowSize {
    width: 1440.0,
    height: 900.0,
};

const SMALL: WindowSize = WindowSize {
    width: 1100.0,
    height: 700.0,
};

/// Renders the page twice, as the clock does each second.
fn render_in(
    name: &str,
    fixture: Fixture,
    mut ui: UiState,
    locale: Locale,
    window: WindowSize,
) -> String {
    let catalog = Catalog::french_utc().with_locale(locale);
    ui.window = window;
    ui.language = locale;
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: catalog.clone(),
        preferences: None,
        initial: ui,
        downloads: Some(std::env::temp_dir()),
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    dom.mark_all_dirty();
    dom.render_immediate_to_vec();
    assert_eq!(dioxus_ssr::render(&dom), html, "{name}, drawn again");
    assert!(
        !html.contains("incident."),
        "{name} shows the key of a text"
    );
    dump_page_at(name, &html, &catalog, window);
    html
}

/// The page `name` in French, in both lights, with plain spaces.
fn page(name: &str, fixture: impl Fn() -> Fixture, ui: &UiState) -> String {
    let mut night = ui.clone();
    night.light.system = Light::Night;
    let night_name = format!("{name}-night");
    render_in(&night_name, fixture(), night, Locale::Fr, WINDOW);
    render_in(name, fixture(), ui.clone(), Locale::Fr, WINDOW).replace(['\u{a0}', '\u{202f}'], " ")
}

/// The dialog of `report`, over the page of the problems.
fn dialog(name: &str, report: IncidentUi) -> String {
    let html = page(name, incident_view, &incident_ui(report));
    let start = html.find("dialog incident").expect("the dialog");
    html[start..].to_string()
}

/// `html` without its tags, its entities read back.
fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for char in html.chars() {
        match char {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(char),
            _ => {}
        }
    }
    [
        ("&#39;", "'"),
        ("&#34;", "\""),
        ("&#60;", "<"),
        ("&#62;", ">"),
        ("&#38;", "&"),
    ]
    .iter()
    .fold(out, |out, (entity, char)| out.replace(entity, char))
}

/// The element of `html` that starts at `from`, to its closing `tag`.
fn element<'a>(html: &'a str, from: &str, tag: &str) -> &'a str {
    let start = html.find(from).unwrap_or_else(|| panic!("{from} missing"));
    let inside = &html[start..];
    let open = inside.find('>').expect("its start") + 1;
    let end = inside.find(tag).expect("its end");
    &inside[open..end]
}

// ---------------------------------------------------------------- the dialog

#[test]
fn the_text_shown_is_the_text_that_is_copied() {
    let catalog = Catalog::french_utc();
    for (name, mut report) in [
        ("incident-crash", crash(&catalog)),
        ("incident-denied", denied(&catalog)),
    ] {
        report.notes = "Retour à la 2.3.9 lancé à 21:45. <b>Équipe</b> prévenue.".to_string();
        let html = dialog(name, report.clone());
        let written = write(&catalog, &report).written.text;
        let written = written.replace(['\u{a0}', '\u{202f}'], " ");
        assert_eq!(
            plain(element(&html, "id=\"incident-text\"", "</pre>")),
            written,
            "{name}"
        );
        assert!(html.contains("Copier le rapport") && html.contains("Enregistrer en .md"));
    }
}

#[test]
fn each_part_has_its_box_and_what_it_holds() {
    let catalog = Catalog::french_utc();
    let mut report = crash(&catalog);
    report.without.insert("events");
    let html = dialog("incident-without-events", report);
    let parts = &html[html.find("inc-parts").expect("the parts")..];
    let parts = &parts[..parts.find("inc-safe").expect("their end")];
    assert_eq!(parts.matches("role=\"checkbox\"").count(), 7);
    assert_eq!(parts.matches("aria-checked=\"true\"").count(), 6);
    let said = plain(parts);
    for line in [
        "Résuméétat, durée, cause, objets",
        "Pourquoi1 étape",
        "Ce qui a changé juste avant2 changements",
        "Événements2 avertissements",
        "Logs20 lignes sur 40, exécution précédente",
        "CPU et mémoire6 mesures",
        "Ce que l'app n'a pas vu1 point",
    ] {
        assert!(said.contains(line), "{line} missing in {said}");
    }
    assert!(!parts.contains("s miss"));
    assert!(!element(&html, "id=\"incident-text\"", "</pre>").contains("### Événements"));

    // A part that should say more is marked.
    let html = dialog("incident-denied-parts", denied(&catalog));
    assert_eq!(html.matches("class=\"s miss\"").count(), 2);
    assert!(plain(&html).contains("Logsle conteneur n'a pas démarré"));
}

#[test]
fn what_is_hidden_is_counted_and_never_called_a_guarantee() {
    let catalog = Catalog::french_utc();
    let hidden = dialog("incident-hidden", crash(&catalog));
    assert!(hidden.contains("<mark>[REDACTED]</mark>"));
    let hidden = plain(element(&hidden, "class=\"inc-safe\"", "</div>"));
    assert!(hidden.contains("1 valeur ressemblait à un secret : elle est masquée."));
    let clean = dialog("incident-clean", denied(&catalog));
    assert!(!clean.contains("<mark>"));
    let clean = plain(element(&clean, "class=\"inc-safe\"", "</div>"));
    assert!(clean.contains("Aucune valeur masquée."));
    for text in [hidden, clean] {
        assert!(
            text.contains("Le masquage n'est pas une garantie"),
            "{text}"
        );
        assert!(text.contains("Rien n'est envoyé."), "{text}");
    }
}

#[test]
fn the_full_report_and_a_small_window() {
    let mut report = crash(&Catalog::french_utc());
    report.length = Length::Full;
    let html = dialog("incident-full", report.clone());
    assert!(html.contains("class=\"on\" type=\"button\" aria-pressed=\"true\">Complet"));
    assert!(html.contains("DEBUG tariff 1 read"));
    let ui = incident_ui(report);
    render_in("incident-small", incident_view(), ui, Locale::Fr, SMALL);
}

#[test]
fn the_dialog_says_what_the_buttons_did() {
    let catalog = Catalog::french_utc();
    let said = |name: &str, said: Option<Said>| {
        let report = IncidentUi {
            said,
            ..crash(&catalog)
        };
        let html = dialog(name, report);
        plain(element(
            &html[html.find("dialog-actions").expect("the buttons")..],
            "<span",
            "</span>",
        ))
    };
    assert!(said("incident-size", None).ends_with(" lignes"));
    assert_eq!(
        said("incident-copied", Some(Said::Copied)),
        "Copié dans le presse-papiers"
    );
    assert_eq!(
        said(
            "incident-not-saved",
            Some(Said::NotSaved("No space left on device".to_string()))
        ),
        "Impossible d'enregistrer le rapport : No space left on device"
    );
}

/// Without a downloads folder there is nowhere to save: the text is still copied.
#[test]
fn without_a_downloads_folder_there_is_no_save_button() {
    let catalog = Catalog::french_utc();
    let context = AppContext {
        source: Source::fixture(incident_view()),
        catalog: catalog.clone(),
        preferences: None,
        initial: incident_ui(crash(&catalog)),
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    assert!(html.contains("Copier le rapport"));
    assert!(!html.contains("Enregistrer en .md"));
}

#[test]
fn the_dialog_speaks_every_language() {
    for locale in Locale::ALL {
        let catalog = Catalog::french_utc().with_locale(locale);
        for (name, report) in [("crash", crash(&catalog)), ("denied", denied(&catalog))] {
            let name = format!("incident-{name}-{}", locale.code());
            let html = render_in(&name, incident_view(), incident_ui(report), locale, WINDOW);
            assert!(html.contains("dialog incident"), "{name}");
        }
    }
}

// ---------------------------------------------------------------- where it opens from

#[test]
fn a_problem_and_an_object_that_fails_offer_it() {
    let html = page("incident-button", issues_view, &issues_ui());
    let links = element(&html, "class=\"inc-links\"", "</div>");
    let said = plain(links);
    assert!(said.contains("Ce qui a changé juste avant"), "{said}");
    assert!(said.contains("Rapport d'incident…"), "{said}");

    let ui = detail_ui(detail_pod(), DetailTab::Overview);
    let failing = |severity: Severity| {
        move || {
            let mut detail = pod_detail();
            if let DetailStatus::Pod { severity: held, .. } = &mut detail.header.status {
                *held = severity;
            }
            detail_fixture(detail)
        }
    };
    let html = page("incident-button-detail", failing(Severity::Failing), &ui);
    assert!(html.contains("class=\"inc-links\""));
    let html = page("incident-no-button", failing(Severity::Healthy), &ui);
    assert!(
        !html.contains("inc-links"),
        "nothing fails: nothing to report"
    );
}

/// The two buttons of the Overview of `start`, once an open problem has it as its cause or not.
fn buttons_of(start: &ObjectKey, cause: bool, answer: impl Fn(&mut Fixture)) -> String {
    let mut fixture = live_fixture(resource_detail(start.clone(), Vec::new(), None));
    answer(&mut fixture);
    if cause {
        let mut list = issue_list();
        list.open[0].cause.key = start.clone();
        fixture.data.issues = Some(Box::new(list));
    }
    let ui = detail_ui(start.clone(), DetailTab::Overview);
    let html = render_in("incident-buttons", fixture, ui, Locale::Fr, WINDOW);
    plain(element(&html, "class=\"inc-links\"", "</div>"))
}

/// Nobody records since when a request stops at a Service, nor since when a scale-up stops: the
/// report alone is there. When an open problem has the object as its cause, that problem has a
/// start, and what changed before it shows too, whatever the "Why?" of the object follows.
#[test]
fn the_cause_of_a_problem_keeps_what_changed_before_it() {
    let web = service("web");
    let stops = |fixture: &mut Fixture| {
        serve(fixture);
        let breaks = vec![stopped(BreakKind::NoPodSelected)];
        fixture.data.reach = Some(data(to_service(wrong_label("web"), breaks)));
    };
    let road = scaling::no_room();
    let orders = road.start.clone();
    let lacks_pods = |fixture: &mut Fixture| {
        scaling::serve(fixture);
        fixture.data.scaling = Some(scaling::data(road.clone()));
    };
    for cause in [false, true] {
        for links in [
            buttons_of(&web, cause, stops),
            buttons_of(&orders, cause, lacks_pods),
        ] {
            assert!(links.contains("Rapport d'incident…"), "{links}");
            assert_eq!(
                links.contains("Ce qui a changé juste avant"),
                cause,
                "{links}"
            );
        }
    }
}

// ---------------------------------------------------------------- over the live host

/// The report of the store refused, over the host and the fake cluster: the real answers, one
/// question, no request of a Secret, and none of its values in the text.
#[test]
fn a_live_report_reads_no_secret_and_holds_no_value_of_one() {
    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(Duration::from_secs(30)));
    let generation = kd_shell::generation_of(&live.host.pods().load());
    let events = live.host.events();
    let mut data = HostData::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    let wait = |data: &mut HostData, done: &mut dyn FnMut(&HostData) -> bool| {
        while !done(data) {
            assert!(Instant::now() < deadline, "the host did not answer");
            if let Some(message) = events.recv_timeout(Duration::from_millis(50)) {
                data.apply(message, live.host.pods().load().context_gen);
            }
        }
    };
    live.host
        .send(generation, Command::SubscribeIssues)
        .expect("the problems");
    wait(&mut data, &mut |data| {
        data.issues
            .as_ref()
            .is_some_and(|list| !list.open.is_empty())
    });

    let catalog = Catalog::french_utc();
    let list = data.issues.clone().expect("the problems");
    let kind_name = |kind: Kind| kind.as_str().to_string();
    let around = Around {
        catalog: &catalog,
        now: live.host.now(),
        context: None,
        issues: Some(&list),
        kind_name: &kind_name,
    };
    let subject = Subject::of_issue(&around, &list.open[0], None, None);
    let mut ui = UiState {
        incident: Some(Box::new(IncidentUi::new(subject))),
        ..UiState::default()
    };
    let before = live.cluster.requests().len();
    let (ask, _) = kd_ui_dioxus::incident::due(None, 0, ui.incident.as_deref()).expect("asked");
    live.host.send(generation, ask).expect("the report");
    let query: ChangeQuery = kd_ui_dioxus::incident::changes_wanted(&ui).expect("its changes");
    data.changes_sent = Some((0, query.clone()));
    let command = Command::SubscribeChanges { query };
    live.host.send(generation, command).expect("the changes");
    wait(&mut data, &mut |data| {
        let next = kd_ui_dioxus::incident::followed(&ui, data, &live.host.usage().load());
        if let Some(next) = next {
            ui.incident = Some(Box::new(next));
        }
        let report = ui.incident.as_deref().expect("the report");
        report.facts.is_some() && report.changes.is_some()
    });

    let mut report = *ui.incident.expect("the report");
    report.length = Length::Full;
    let text = write(&catalog, &report).written.text;
    let requests = live.cluster.requests();
    let asked: Vec<&str> = requests[before..]
        .iter()
        .map(|call| call.path.as_str())
        .collect();
    assert!(
        !asked.iter().any(|path| path.contains("/secrets/")),
        "{asked:?}"
    );
    assert!(asked.iter().filter(|path| path.ends_with("/log")).count() <= 1);
    let witness = secret_witness("", "");
    assert!(!text.contains(witness.trim_end_matches('-')), "{text}");
    assert!(text.contains("### Événements\n- "), "{text}");
    live.shutdown().expect("the live host stops");
}
