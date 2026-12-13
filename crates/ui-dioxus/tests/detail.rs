//! Headless renders (dioxus-ssr) of the detail view and its logs: each tab, each log
//! state, the search, the "Reprendre ↓ (n)" pill, the window of 10 000 lines, and
//! cluster text drawn as text.

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::detail::{DetailPresence, DetailTab, KeyList, LogLine, LogState};
use kd_api::{Code, Params};
use kd_catalog::Catalog;
use kd_ui_dioxus::fixture::{
    self, DETAIL_APP_CONTAINER, DETAIL_BACKOFF_MESSAGE, detail_fixture, detail_pod, detail_ui,
    external_secret_detail, log_lines, pod_detail, secret_detail, store_detail, with_logs,
};
use kd_ui_dioxus::logs::OVERSCAN_LINES;
use kd_ui_dioxus::source::{Fixture, Source, YamlAnswer};
use kd_ui_dioxus::state::{DEFAULT_LOG_VIEWPORT_HEIGHT, UiState};
use kd_ui_dioxus::ui::{App, AppContext};

/// Renders the app once, headless, on `fixture` with `ui` as the start state.
fn render(fixture: Fixture, ui: UiState) -> String {
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::french_utc(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// `text` as the renderer escapes it in a text node (askama: `< > & ' "`).
fn esc(text: &str) -> String {
    text.replace('&', "&#38;")
        .replace('<', "&#60;")
        .replace('>', "&#62;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// The log lines rendered (each a `.ll` row, its level class after it).
fn rendered_lines(html: &str) -> usize {
    count(html, "class=\"ll ")
}

/// Renders the Logs tab of the fixture Pod with this state and these lines.
fn logs_page(state: LogState, lines: Vec<LogLine>, change: impl FnOnce(&mut UiState)) -> String {
    let fixture = detail_fixture(pod_detail());
    with_logs(&fixture, state, lines);
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    change(&mut ui);
    render(fixture, ui)
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (name, value) in pairs {
        params.insert((*name).to_string(), (*value).to_string());
    }
    params
}

#[test]
fn the_detail_takes_the_place_of_the_table_with_its_header_and_tabs() {
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(html.contains("aria-label=\"Détail\""));
    assert!(!html.contains("role=\"grid\""), "no table under the detail");
    // The main bar is the breadcrumb: ← (⌘[), the list, the namespace, the name.
    assert!(html.contains("title=\"Retour (⌘[)\""));
    assert!(html.contains(">Pods</button>"));
    assert!(html.contains(">payments</button>"));
    assert!(html.contains(&format!(
        "class=\"cb-name mono\" title=\"{0}\">{0}</b>",
        fixture::DETAIL_POD
    )));
    // Logs l, Shell s, ⋯ on the right.
    assert!(html.contains(">Logs<span class=\"kbd\">l</span>"));
    assert!(html.contains("class=\"kbd\">s</span>"));
    assert!(html.contains("aria-label=\"Plus d&#39;actions\""));
    // Header: the name in mono, the status badge with the restarts, the meta line.
    assert!(html.contains(&format!(
        "id=\"detail-name\" class=\"mono\" title=\"{0}\">{0}</h2>",
        fixture::DETAIL_POD
    )));
    assert!(html.contains(">CrashLoopBackOff · 4 redémarrages<"));
    assert!(html.contains(">Pod<"));
    assert!(html.contains("<b>payments</b>"));
    assert!(html.contains(">1/2<"));
    assert!(html.contains(">4 redémarrages<"));
    // A live source shows no freshness badge.
    assert!(!html.contains("pbadge done fresh"));
    // The tabs of a Pod, in order, Overview selected; Why has its red dot (the Pod
    // fails), Events its count.
    let mut last = 0;
    for tab in [
        "Vue d&#39;ensemble</button>",
        "Pourquoi<i class=\"wdot\"",
        "Événements<span class=\"c\">2</span></button>",
        "Logs</button>",
        "YAML</button>",
    ] {
        let at = html[last..]
            .find(&format!(">{tab}"))
            .unwrap_or_else(|| panic!("tab {tab} missing or out of order"));
        last += at;
    }
    assert!(html.contains("class=\"utab on\" type=\"button\" role=\"tab\" aria-selected=\"true\""));
    assert!(
        html.contains("aria-label=\"En échec\""),
        "the dot says why it is there"
    );
    // Two columns: the related objects, the properties and the labels on the right.
    assert!(html.contains("class=\"ov\""));
    assert!(html.contains("class=\"ov-side\""));
}

#[test]
fn the_pod_summary_shows_conditions_and_every_container() {
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    for text in [
        ">Phase<",
        ">Running<",
        "Nœud <b class=\"mono\">ip-10-0-3-17.eu-west-1.compute.internal</b>",
        ">Conditions<",
        ">Initialized<",
        ">ContainersNotReady<",
        ">Conteneurs<",
        ">migrate<",
        ">init<",
        ">envoy<",
        ">sidecar<",
        ">app<",
        ">CrashLoopBackOff<",
        ">en attente<",
        ">terminé<",
        ">en cours<",
        // The images, in mono.
        ">registry.example.io/payments/api:2.14.3<",
        DETAIL_BACKOFF_MESSAGE,
        "Dernier arrêt",
        ">app=api<",
        // The related objects: the owner, the referenced Secret and its ExternalSecret,
        // the ConfigMap, the ServiceAccount and the Node.
        ">Liés<",
        ">ReplicaSet<",
        ">api-7d9f8c6b5<",
        ">Secret<",
        ">ExternalSecret<",
        ">db-credentials<",
        ">ConfigMap<",
        ">api-config<",
        ">ServiceAccount<",
        ">Node<",
        // The latest events, "Tous 2" opening the Events tab.
        ">Derniers événements<",
        ">BackOff<",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    // A related object the app knows the kind of is a link to its detail.
    assert!(
        html.contains("class=\"rlink mono\" href=\"#\" title=\"Ouvrir Secret db-credentials\"")
    );
    // The meta line ends with the age.
    assert!(html.contains("Créé il y a"));
}

#[test]
fn the_other_kinds_have_their_own_summary() {
    let external_secret = external_secret_detail();
    let key = external_secret.key.clone();
    let html = render(
        detail_fixture(external_secret),
        detail_ui(key, DetailTab::Overview),
    );
    assert!(html.contains(">ExternalSecret<"));
    assert!(html.contains(">En échec<"));
    assert!(html.contains(">SecretStore vault-backend<"));
    assert!(html.contains(">toutes les 60m<"));
    assert!(html.contains(">username<") && html.contains(">password<"));
    assert!(html.contains("avec template (corps non lu)"));
    // Its related objects: the store, the Secret it writes, the Pods that use it.
    assert!(html.contains("title=\"Ouvrir SecretStore vault-backend\""));
    assert!(html.contains("title=\"Ouvrir Secret db-credentials\""));
    assert!(html.contains(&format!("title=\"Ouvrir Pod {}\"", fixture::DETAIL_POD)));
    // A cached source shows its freshness badge.
    assert!(html.contains("pbadge done fresh"));
    assert!(html.contains("cache"));
    // An ExternalSecret has a Why tab (its red dot: it fails) and no Logs tab.
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(!html.contains(">Logs</button>"));

    let store = store_detail();
    let key = store.key.clone();
    let html = render(detail_fixture(store), detail_ui(key, DetailTab::Overview));
    assert!(html.contains(">Provider<") && html.contains(">vault<"));
    assert!(html.contains("Ready · non"));
    assert!(!html.contains(">Pourquoi"));

    let known = secret_detail(KeyList::Known(vec!["password".into(), "username".into()]));
    let key = known.key.clone();
    let html = render(
        detail_fixture(known),
        detail_ui(key.clone(), DetailTab::Overview),
    );
    assert!(html.contains(">Clés<"));
    assert!(html.contains("class=\"chip-mono\">password<"));
    assert!(!html.contains(">Logs</button>"));
    let unknown = secret_detail(KeyList::Unknown);
    let html = render(detail_fixture(unknown), detail_ui(key, DetailTab::Overview));
    assert!(html.contains(">clés inconnues<"));
}

#[test]
fn a_missing_or_deleted_object_says_so() {
    let mut missing = pod_detail();
    missing.presence = DetailPresence::NotFound;
    let html = render(
        detail_fixture(missing),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(html.contains(&esc("Objet introuvable dans l'état courant")));

    let mut deleted = pod_detail();
    deleted.presence = DetailPresence::Deleted {
        at: fixture::NOW - 60_000,
    };
    let html = render(
        detail_fixture(deleted),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(html.contains("center detail deleted"));
    assert!(html.contains(&format!("{} supprimé à", fixture::DETAIL_POD)));
}

#[test]
fn a_late_detail_of_another_object_is_never_drawn() {
    let html = render(
        detail_fixture(external_secret_detail()),
        detail_ui(detail_pod(), DetailTab::Overview),
    );
    assert!(!html.contains(">SecretStore vault-backend<"));
    assert!(html.contains(&format!(
        "id=\"detail-name\" class=\"mono\" title=\"{0}\">{0}</h2>",
        fixture::DETAIL_POD
    )));
}

#[test]
fn the_events_tab_lists_events_newest_first() {
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Events),
    );
    let back_off = html.find(">BackOff<").expect("the BackOff event");
    let pulled = html.find(">Pulled<").expect("the Pulled event");
    assert!(back_off < pulled);
    // The type of an event names its icon; a warning has the warning icon.
    assert!(html.contains("aria-label=\"Avertissement\""));
    assert!(html.contains(">17 fois<"));
    assert!(html.contains("class=\"ev warning\""));
    assert!(html.contains("class=\"evs all\""));
    // A message cut on one line is whole in its tooltip.
    assert!(
        html.contains("class=\"em\" title=\"Back-off restarting failed container app in pod\"")
    );

    let mut quiet = pod_detail();
    quiet.events.clear();
    let html = render(
        detail_fixture(quiet),
        detail_ui(detail_pod(), DetailTab::Events),
    );
    assert!(html.contains(">Aucun événement<"));
}

#[test]
fn the_relations_tab_draws_the_chain_of_the_object() {
    let chain = fixture::s1_pod_chain();
    let start = chain.start.clone();
    let mut detail = pod_detail();
    detail.key = start.clone();
    let mut fixture = detail_fixture(detail);
    fixture.data.chain = Some(Box::new(chain));
    let mut ui = detail_ui(start.clone(), DetailTab::Why);
    ui.chain.start = Some(start);
    ui.chain.request_sent = true;
    let html = render(fixture, ui);
    assert!(html.contains("class=\"chain inline\""));
    // The start, its two siblings folded: "Départ · +2 Pods".
    assert!(
        html.contains("class=\"tag start\">Départ · +2 Pods<"),
        "{html}"
    );
    // The tab is Why, with its dot (the chain has a cause).
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(html.contains("Ouvrir le"));
    assert!(
        !html.contains("class=\"chain docked\""),
        "no panel next to it"
    );
}

#[test]
fn the_yaml_tab_is_read_only_and_copies_its_own_element() {
    let mut fixture = detail_fixture(pod_detail());
    let html = render(
        detail_fixture(pod_detail()),
        detail_ui(detail_pod(), DetailTab::Yaml),
    );
    assert!(html.contains(">Chargement du YAML…<"));

    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Ready {
        key: detail_pod(),
        text: kd_api::YamlText::new(
            "apiVersion: v1\nkind: Pod\nmetadata:\n  name: <script>alert(1)</script>\n".into(),
        ),
        metadata_only: false,
    }));
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Yaml));
    assert!(html.contains(">Lecture seule<"));
    assert!(html.contains(">Copier<"));
    assert!(html.contains("id=\"detail-yaml\""));
    assert!(html.contains("<span class=\"yk\">apiVersion:</span>"));
    assert!(html.contains(&esc("<script>alert(1)</script>")));
    assert!(!html.contains("<script>"));
    assert!(!html.contains("Metadata seulement"));

    let secret = secret_detail(KeyList::Unknown);
    let key = secret.key.clone();
    let mut fixture = detail_fixture(secret);
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Ready {
        key: key.clone(),
        text: kd_api::YamlText::new("apiVersion: v1\nkind: Secret\n".into()),
        metadata_only: true,
    }));
    let html = render(fixture, detail_ui(key.clone(), DetailTab::Yaml));
    assert!(html.contains("Metadata seulement"));
    assert!(html.contains("ce compte ne peut pas lire les valeurs de ce Secret (403)"));

    // A Secret read in full: its data (base64), no note.
    let mut fixture = detail_fixture(secret_detail(KeyList::Unknown));
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Ready {
        key: key.clone(),
        text: kd_api::YamlText::new(
            "apiVersion: v1\nkind: Secret\ndata:\n  password: a2Qtd2l0bmVzcw==\n".into(),
        ),
        metadata_only: false,
    }));
    let html = render(fixture, detail_ui(key.clone(), DetailTab::Yaml));
    assert!(html.contains("<span class=\"yk\">data:</span>"));
    assert!(html.contains("a2Qtd2l0bmVzcw=="));
    assert!(!html.contains("Metadata seulement"));

    let mut fixture = detail_fixture(secret_detail(KeyList::Unknown));
    fixture.data.yaml = Some(std::sync::Arc::new(YamlAnswer::Failed {
        key: key.clone(),
        code: Code::RbacForbidden,
        params: params(&[
            (param::VERB, "get"),
            (param::RESOURCE, "secrets"),
            (param::NAMESPACE, "payments"),
        ]),
    }));
    let html = render(fixture, detail_ui(key, DetailTab::Yaml));
    assert!(html.contains("detail-state failed"));
    assert!(html.contains("get secrets"));
    assert!(html.contains(">rbac.forbidden<"));
}

#[test]
fn the_logs_toolbar_marks_init_and_sidecar_containers() {
    let html = logs_page(LogState::Streaming, log_lines(10), |_| {});
    assert!(html.contains("title=\"Conteneur\""));
    assert!(html.contains(">migrate · init<"));
    assert!(html.contains(">envoy · sidecar<"));
    assert!(html.contains(&format!(">{DETAIL_APP_CONTAINER}<")));
    // "Previous run" is on (the app container restarted and waits); the run control
    // says it is the one pressed.
    assert!(html.contains("class=\"on\" type=\"button\" aria-pressed=\"true\">Précédente<"));
    assert!(html.contains("aria-pressed=\"false\">Actuelle<"));
    // The levels with their counts (every 7th of the 10 lines is an error).
    assert!(html.contains("aria-pressed=\"true\">Tous<"));
    assert!(html.contains("<i class=\"dot bad\"></i>Erreur<span class=\"n\">1</span>"));
    // The toggles show their state: Timestamps and Follow on, Wrap off; Paused off
    // (a click pauses). Timestamps, Wrap and Follow are compact (their icon and
    // switch), their label their tooltip and their accessible name.
    assert!(html.contains(
        "class=\"tog compact on\" type=\"button\" title=\"Horodatage\" aria-label=\"Horodatage\" aria-pressed=\"true\""
    ));
    assert!(html.contains(
        "class=\"tog compact on\" type=\"button\" title=\"Suivre\" aria-label=\"Suivre\" aria-pressed=\"true\""
    ));
    assert!(html.contains(
        "class=\"tog compact\" type=\"button\" title=\"Retour à la ligne\" aria-label=\"Retour à la ligne\" aria-pressed=\"false\""
    ));
    assert!(html.contains("title=\"Pause\""));
    assert!(html.contains(">En pause<"));
    assert!(html.contains("placeholder=\"Rechercher\""));
    // Times with seconds, before the text.
    assert!(html.contains("class=\"ts\""));
}

/// Counts of four digits and more read in short on the level control ("1,4k"), the
/// exact count in the tooltip: the toolbar keeps its room for the search.
#[test]
fn level_counts_of_four_digits_read_in_short_with_the_exact_count_in_the_tooltip() {
    let fixture = detail_fixture(pod_detail());
    with_logs(&fixture, LogState::Streaming, log_lines(10_000));
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Logs));
    let catalog = Catalog::french_utc();
    // 1 428 errors and 8 572 info lines; no warning.
    let errors = format!(
        "title=\"{} lignes\"><i class=\"dot bad\"></i>Erreur<span class=\"n\">1,4k</span>",
        catalog.count(1_428)
    );
    assert!(html.contains(&errors), "{html}");
    let info = format!(
        "title=\"{} lignes\">Info<span class=\"n\">8,5k</span>",
        catalog.count(8_572)
    );
    assert!(html.contains(&info));
    // Below a thousand: the count whole, no tooltip.
    assert!(html.contains(
        "aria-pressed=\"false\"><i class=\"dot warn\"></i>Avert.<span class=\"n\">0</span>"
    ));
}

/// Renders the Logs tab of the fixture Pod reading the current run of its app container
/// (not `--previous`), with this state, these lines and `dropped` lines lost.
fn current_run_page(state: LogState, lines: Vec<LogLine>, dropped: u64) -> String {
    let fixture = detail_fixture(pod_detail());
    let target = kd_ui_dioxus::logs::target(&detail_pod(), DETAIL_APP_CONTAINER, false);
    {
        let mut buffer = fixture.data.logs.write();
        buffer.apply_lines(1, &target, lines, dropped);
        buffer.apply_state(1, &target, state);
    }
    let mut ui = detail_ui(detail_pod(), DetailTab::Logs);
    if let Some(detail) = ui.detail.as_mut() {
        detail.logs.previous = false;
    }
    render(fixture, ui)
}

#[test]
fn every_log_state_has_its_line() {
    let cases: Vec<(LogState, &str)> = vec![
        (LogState::Connecting, "Connexion au flux…"),
        (
            LogState::WaitingToStart {
                reason: Some("ContainerCreating".into()),
            },
            "Le conteneur app n&#39;a pas encore démarré (ContainerCreating)",
        ),
        (
            LogState::Paused {
                last_at: Some(fixture::NOW),
            },
            "En pause · dernière ligne à",
        ),
        (
            LogState::Cut {
                at: Some(fixture::NOW),
                code: Code::WatchUnreachable,
            },
            "Flux coupé à",
        ),
    ];
    for (state, text) in cases {
        let html = logs_page(state.clone(), Vec::new(), |_| {});
        assert!(html.contains(text), "{state:?}: {text} missing");
        assert!(
            html.contains(&esc("Aucune ligne pour l'instant")),
            "{state:?}"
        );
    }
    // The current run that ended says so and offers "Reprendre".
    let ended = current_run_page(LogState::Ended, Vec::new(), 0);
    assert!(ended.contains("Flux terminé"));
    assert!(ended.contains(">Reprendre<"));
    // A live stream draws no state line (frame A6): Paused says it ("Pause" in its
    // tooltip, a click pauses), and Follow is on.
    let live = current_run_page(LogState::Streaming, log_lines(3), 0);
    assert!(!live.contains("class=\"log-state"), "no state line");
    assert!(!live.contains("En direct"));
    assert!(live.contains("title=\"Pause\""));
    assert!(live.contains("class=\"tog compact on\""));
    // ... unless lines were dropped: then the line says it is live and how many went.
    let dropped = current_run_page(LogState::Streaming, log_lines(3), 3);
    assert!(dropped.contains("log-state live"));
    assert!(dropped.contains("En direct"));
    assert!(dropped.contains("3 lignes plus anciennes retirées (tampon plein)"));
    // A previous run is always read to its end: once ended it has every line it will
    // get, so no line, no "Reprendre", and nothing to follow or pause.
    let finished = logs_page(LogState::Ended, log_lines(3), |_| {});
    assert!(!finished.contains("class=\"log-state"), "no state line");
    assert!(!finished.contains(">Reprendre<"));
    assert!(!finished.contains("title=\"Pause\""));
    assert!(finished.contains("class=\"tog compact\""));
    assert!(finished.contains("class=\"tog paused\""));
    // A cut stream offers "Reprendre", a paused one too, a live one "Pause".
    let cut = logs_page(
        LogState::Cut {
            at: None,
            code: Code::WatchUnreachable,
        },
        Vec::new(),
        |_| {},
    );
    assert!(cut.contains("class=\"btn small resume\""));
    assert!(cut.contains(">Reprendre<"));
    assert!(cut.contains("log-state warning"));
    let paused = logs_page(LogState::Paused { last_at: None }, Vec::new(), |_| {});
    // Paused: the toggle is on, and a click resumes ("Reprendre" in its tooltip).
    assert!(paused.contains("title=\"Reprendre\""));
    assert!(!paused.contains("title=\"Pause\""));
    // The Paused toggle is on while the stream is paused.
    assert!(paused.contains("class=\"tog on paused\""));
}

#[test]
fn a_refused_log_read_names_the_permission() {
    let html = logs_page(
        LogState::Failed {
            code: Code::RbacForbidden,
            params: params(&[
                (param::VERB, "get"),
                (param::RESOURCE, "pods/log"),
                (param::NAMESPACE, "payments"),
            ]),
        },
        Vec::new(),
        |_| {},
    );
    assert!(html.contains("log-state critical"));
    assert!(html.contains("get pods/log"));
    assert!(html.contains(">rbac.forbidden<"));
    assert!(!html.contains(&esc("Aucune ligne pour l'instant")));

    let html = logs_page(
        LogState::Failed {
            code: Code::LogsNoPreviousContainer,
            params: params(&[(param::CONTAINER, DETAIL_APP_CONTAINER)]),
        },
        Vec::new(),
        |_| {},
    );
    assert!(html.contains("log-state critical"));
    assert!(html.to_lowercase().contains("précédent"));
    assert!(html.contains(">logs.no_previous_container<"));
}

#[test]
fn ten_thousand_lines_render_only_the_visible_window() {
    let html = logs_page(LogState::Streaming, log_lines(10_000), |_| {});
    let visible = (DEFAULT_LOG_VIEWPORT_HEIGHT / kd_ui_dioxus::logs::LINE_HEIGHT).ceil() as usize;
    let rendered = rendered_lines(&html);
    assert!(rendered > 0);
    assert!(
        rendered <= visible + 2 * OVERSCAN_LINES,
        "{rendered} lines rendered"
    );
    // Following: the window ends on the last line.
    assert!(html.contains("payment 9996 failed"));
    assert!(html.contains("/api/v1/orders/10000 "));
    assert!(!html.contains("/api/v1/orders/1 "));
    assert!(!html.contains("class=\"newlines\""));
}

#[test]
fn the_ring_drops_show_how_many_lines_went() {
    let fixture = detail_fixture(pod_detail());
    let target = kd_ui_dioxus::logs::target(&detail_pod(), DETAIL_APP_CONTAINER, true);
    fixture
        .data
        .logs
        .write()
        .apply_lines(1, &target, log_lines(10_050), 3);
    let html = render(fixture, detail_ui(detail_pod(), DetailTab::Logs));
    assert!(html.contains(">53 lignes plus anciennes retirées (tampon plein)<"));
}

#[test]
fn search_highlights_matches_and_counts_them() {
    let html = logs_page(LogState::Streaming, log_lines(100), |ui| {
        let logs = &mut ui.detail.as_mut().unwrap().logs;
        logs.search.draft = "ERROR".into();
        logs.search.current = 1;
        logs.scrolled_up_at = Some(100);
        logs.scroll_top = 0.0;
    });
    // 14 lines of 100 are errors (every 7th): "2 / 14", the count in its title.
    assert!(html.contains("title=\"14 résultats\""));
    assert!(html.contains(">2 / 14<"));
    assert!(html.contains("<mark>ERROR</mark>"));
    // The current match (line 14) is marked.
    let current = html.find("class=\"ll err hit\"").expect("current match");
    assert!(html[current..current + 600].contains("payment 14 failed"));
    assert_eq!(count(&html, " hit\""), 1, "one current match");

    let html = logs_page(LogState::Streaming, log_lines(10), |ui| {
        ui.detail.as_mut().unwrap().logs.search.draft = "panic".into();
    });
    assert!(html.contains("Aucun résultat pour"));
    assert!(html.contains("panic"));
    assert!(html.contains("class=\"lcount none\""));
    assert!(html.contains(">0 / 0<"));

    // The level filter combines with the search: among the error lines only.
    let html = logs_page(LogState::Streaming, log_lines(100), |ui| {
        let logs = &mut ui.detail.as_mut().unwrap().logs;
        logs.search.draft = "payment 7".into();
        logs.level = kd_ui_dioxus::logs::LevelFilter::Error;
    });
    // "payment 7" and "payment 70..77": 7 and 70 and 77 are errors (multiples of 7).
    assert!(html.contains(">1 / 3<"), "matches among the error lines");
    assert!(
        !html.contains("class=\"ll inf"),
        "the info lines are hidden"
    );
}

#[test]
fn scrolling_up_shows_the_resume_pill_with_the_new_lines() {
    let html = logs_page(LogState::Streaming, log_lines(500), |ui| {
        let logs = &mut ui.detail.as_mut().unwrap().logs;
        logs.scrolled_up_at = Some(488);
        logs.scroll_top = kd_ui_dioxus::logs::LINE_HEIGHT * 100.0;
    });
    assert!(html.contains("class=\"newlines\""));
    assert!(html.contains(">12 nouvelles lignes · reprendre<"));
    assert!(html.contains("class=\"kbd\">End</span>"));
    // The window is where the user scrolled, not at the end.
    assert!(html.contains("/api/v1/orders/101 "));
    assert!(!html.contains("/api/v1/orders/500 "));
}

#[test]
fn the_pill_counts_only_the_lines_the_level_filter_shows() {
    let line = |seq: u64, text: &str| LogLine {
        seq,
        at: None,
        text: text.to_string(),
        truncated: false,
    };
    let mut lines: Vec<LogLine> = (1..=8).map(|seq| line(seq, "ERROR boom")).collect();
    lines.extend((9..=20).map(|seq| line(seq, "INFO ok")));
    let scrolled = |level| {
        move |ui: &mut UiState| {
            let logs = &mut ui.detail.as_mut().unwrap().logs;
            logs.level = level;
            logs.scrolled_up_at = Some(8);
        }
    };
    use kd_ui_dioxus::logs::LevelFilter;
    // Every line: the twelve info lines that came in are promised.
    let html = logs_page(
        LogState::Streaming,
        lines.clone(),
        scrolled(LevelFilter::All),
    );
    assert!(html.contains(">12 nouvelles lignes · reprendre<"));
    // Errors only: none of them is shown, so none is promised; the pill only resumes.
    let html = logs_page(LogState::Streaming, lines, scrolled(LevelFilter::Error));
    assert_eq!(rendered_lines(&html), 8);
    assert!(!html.contains("nouvelles lignes"));
    assert!(html.contains("class=\"newlines\""));
    assert!(html.contains("<span>Reprendre</span>"));
}

#[test]
fn log_text_is_drawn_as_text_nodes() {
    let lines = vec![LogLine {
        seq: 1,
        at: None,
        text: "<img src=x onerror=alert(1)> & <b>bold</b>".into(),
        truncated: true,
    }];
    let html = logs_page(LogState::Streaming, lines, |_| {});
    assert!(html.contains(&esc("<img src=x onerror=alert(1)> & <b>bold</b>")));
    assert!(!html.contains("<img"));
    assert!(!html.contains("<b>bold"));
    assert!(html.contains(">ligne tronquée<"));
    for file in [
        include_str!("../src/ui/detail.rs"),
        include_str!("../src/ui/logs_tab.rs"),
    ] {
        assert!(!file.contains(concat!("dangerous_", "inner_html")));
    }
}

#[test]
fn no_catalog_key_leaks_into_the_detail() {
    let mut pages = vec![
        render(
            detail_fixture(pod_detail()),
            detail_ui(detail_pod(), DetailTab::Overview),
        ),
        render(
            detail_fixture(pod_detail()),
            detail_ui(detail_pod(), DetailTab::Events),
        ),
        logs_page(LogState::Streaming, log_lines(30), |ui| {
            let logs = &mut ui.detail.as_mut().unwrap().logs;
            logs.search.draft = "error".into();
            logs.scrolled_up_at = Some(1);
        }),
    ];
    let external_secret = external_secret_detail();
    let key = external_secret.key.clone();
    pages.push(render(
        detail_fixture(external_secret),
        detail_ui(key, DetailTab::Overview),
    ));
    for html in pages {
        for prefix in [
            "detail.",
            "logs.",
            "yaml.",
            "hint.",
            "container.",
            "condition.",
            "event_type.",
        ] {
            assert!(
                !html.contains(&format!(">{prefix}")) && !html.contains(&format!("\"{prefix}")),
                "a raw {prefix}* key is shown"
            );
        }
    }
}

#[test]
fn the_why_tab_of_an_application_and_a_certificate_draws_the_shared_why() {
    // A degraded Application: its "Why?" from its detail (no relations), the red dot of
    // the tab (its chain has a cause), "Where it comes from" under the chain.
    let key = fixture::argo_app("payments-api");
    let detail = fixture::resource_detail(key.clone(), fixture::argo_degraded_fields(), None);
    let html = render(
        detail_fixture(detail),
        detail_ui(key.clone(), DetailTab::Why),
    );
    assert!(html.contains("class=\"chain inline\""));
    assert!(html.contains("class=\"why-title\""));
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(html.contains(">D&#39;où elle vient<"));
    assert!(html.contains("class=\"node reveal crit cause\""));
    assert!(!html.contains("Aucune relation connue"));
    // Synced and healthy: one quiet line, no dot.
    let detail = fixture::resource_detail(key.clone(), fixture::argo_healthy_fields(), None);
    let html = render(detail_fixture(detail), detail_ui(key, DetailTab::Why));
    assert!(html.contains("class=\"why-quiet\""));
    assert!(!html.contains("class=\"wdot\""));
    assert!(!html.contains("class=\"trace"));
    // A Certificate whose Challenge fails.
    let key = fixture::certificate("shop-tls");
    let detail = fixture::resource_detail(
        key.clone(),
        fixture::certificate_failing_fields(),
        Some(fixture::failing_issuance(fixture::NOW)),
    );
    let html = render(detail_fixture(detail), detail_ui(key, DetailTab::Why));
    assert!(html.contains(">Pourquoi<i class=\"wdot\""));
    assert!(html.contains(">Le défi ACME de <"));
    assert!(html.contains("class=\"tag root\">Cause racine<"));
}
