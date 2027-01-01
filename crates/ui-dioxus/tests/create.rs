//! "Créer depuis un YAML…" on screen, rendered headless with dioxus-ssr in French: its two
//! entries, the editor (empty, checking, blocked, refused), the popup with its objects, the
//! creation under way, what is left after a stop, and the question about the text.

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::connection::ConnectionState;
use kd_api::create::{
    CreateConfirmation, CreateObject, CreateProblem, CreateProgress, CreateReport, CreateStep,
    DefaultedNamespace,
};
use kd_api::detail::DetailTab;
use kd_api::edit::{EditCause, EditDraft};
use kd_api::{Code, Event, Params};
use kd_catalog::Catalog;
use kd_tokens::room::Light;
use kd_ui_dioxus::create::CreateUi;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::group::popup_open;
use kd_ui_dioxus::fixture::{detail_ui, resource_detail};
use kd_ui_dioxus::protected::fixture::{CONTEXT, IDENTITY, deployment, live_fixture};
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

const TEXT: &str = "apiVersion: apps/v1
kind: Deployment
metadata:
  name: api
  namespace: shop
spec:
  replicas: 2
  selector:
    matchLabels:
      app: api
  template:
    metadata:
      labels:
        app: api
    spec:
      containers:
        - name: api
          image: registry.example.com/shop/api:2.4.0
---
apiVersion: v1
kind: Service
metadata:
  name: api
spec:
  selector:
    app: api
  ports:
    - port: 80
      targetPort: 8080
---
apiVersion: v1
kind: Namespace
metadata:
  name: shop
";

fn object(kind: &str, version: &str, namespace: Option<&str>, name: &str) -> CreateObject {
    CreateObject {
        kind_name: kind.to_string(),
        api_version: version.to_string(),
        namespace: namespace.map(str::to_string),
        name: name.to_string(),
        generated: false,
        line: 1,
        unchecked: false,
    }
}

fn at(line: u32, object: CreateObject) -> CreateObject {
    CreateObject { line, ..object }
}

/// The three objects of [`TEXT`], in the order they are created.
fn objects() -> Vec<CreateObject> {
    let mut api = object("Deployment", "apps/v1", Some("shop"), "api");
    api.unchecked = true;
    vec![
        at(29, object("Namespace", "v1", None, "shop")),
        api,
        at(20, object("Service", "v1", Some("payments"), "api")),
    ]
}

/// The detail of a Deployment under the editor, which holds `text`.
fn editing(text: &str) -> (Fixture, UiState) {
    let key = deployment();
    let mut ui = detail_ui(key.clone(), DetailTab::Overview);
    ui.protected.create = Some(CreateUi {
        draft: EditDraft::new(text.to_string()).into(),
        ..CreateUi::default()
    });
    (live_fixture(resource_detail(key, Vec::new(), None)), ui)
}

/// The popup of `objects`.
fn asking(objects: Vec<CreateObject>) -> (Fixture, UiState) {
    let (mut fixture, ui) = editing(TEXT);
    let defaulted = (objects.len() > 1).then(|| DefaultedNamespace {
        namespace: "payments".to_string(),
        objects: 1,
    });
    fixture
        .data
        .protected
        .apply_create(Event::CreateConfirmationRequired {
            confirmation: Box::new(CreateConfirmation {
                request: 7,
                context: CONTEXT.to_string(),
                identity: IDENTITY.to_string(),
                objects,
                defaulted,
            }),
        });
    (fixture, ui)
}

/// The editor on screen: from its class to the end of the page.
fn editor(html: &str) -> &str {
    &html[html.find("dialog create").expect("the editor")..]
}

fn params<const N: usize>(pairs: [(&str, &str); N]) -> Params {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn problem(object: CreateObject, code: Code, more: Params) -> CreateProblem {
    let mut params = params([("kind", &object.kind_name), ("name", &object.name)]);
    if let Some(namespace) = &object.namespace {
        params.insert(param::NAMESPACE.to_string(), namespace.clone());
    }
    params.extend(more);
    CreateProblem {
        line: Some(object.line),
        object: Some(object),
        code,
        params,
        causes: Vec::new(),
    }
}

const CAN_I: &str = "kubectl auth can-i create deployments.apps --namespace=shop";

fn refused_by_the_role() -> CreateProblem {
    problem(
        object("Deployment", "apps/v1", Some("shop"), "api"),
        Code::CreateForbidden,
        params([(param::USER, IDENTITY), (param::COMMAND, CAN_I)]),
    )
}

#[test]
fn the_entries_are_in_the_palette_and_in_the_foot_menu() {
    let (fixture, mut ui) = editing("");
    ui.protected.create = None;
    ui.more_menu = true;
    let html = page("create-menu", fixture, ui);
    let menu = &html[html.find("more-menu").expect("the menu")..];
    in_order(
        menu,
        &[
            "Créer depuis un YAML…",
            "Réglages de l'assistant…",
            "Historique Prometheus…",
            "Rapport de diagnostic…",
        ],
    );

    let (fixture, mut ui) = editing("");
    ui.protected.create = None;
    kd_ui_dioxus::palette::open_palette(&mut ui, kd_ui_dioxus::palette::PaletteMode::Search);
    ui.palette.query = "yaml".to_string();
    let html = page("create-palette", fixture, ui);
    let palette = &html[html.find("class=\"palette").expect("the palette")..];
    in_order(palette, &["Créer depuis un YAML…"]);
}

#[test]
fn the_editor_opens_empty_and_checks_a_text() {
    let (fixture, ui) = editing("");
    let html = page("create-empty", fixture, ui);
    let shown = editor(&html);
    in_order(shown, &["Créer depuis un YAML", "Contexte", CONTEXT]);
    in_order(shown, &["Annuler", "Vérifier…"]);
    assert!(shown.contains("Collez un ou plusieurs manifestes, séparés par ---"));
    assert!(button(shown, "Vérifier…").contains("disabled"));

    let (fixture, ui) = editing(TEXT);
    let html = page("create-text", fixture, ui);
    let shown = editor(&html);
    assert!(!button(shown, "Vérifier…").contains("disabled"));
    in_order(shown, &["registry.example.com/shop/api:2.4.0", "Vérifier…"]);

    let (mut fixture, mut ui) = editing(TEXT);
    let create = ui.protected.create.as_mut().expect("the editor");
    create.checking = Some(0);
    fixture.data.protected.create.progress = Some(CreateProgress {
        step: CreateStep::Check,
        done: 1,
        total: 3,
    });
    let html = page("create-checking", fixture, ui);
    let shown = editor(&html);
    in_order(shown, &["Vérifiés : 1 sur 3", "Annuler", "Vérification…"]);
    let check = button(shown, "Vérification…");
    assert!(check.contains("aria-disabled=\"true\""), "{check}");
    assert!(!check.contains(" disabled"), "it keeps the focus: {check}");
    assert!(shown.contains("readonly"));

    // Without the cluster the text can be written, not checked.
    let (mut fixture, ui) = editing(TEXT);
    fixture.status.connection.state = ConnectionState::Offline;
    let html = page("create-offline", fixture, ui);
    let check = button(editor(&html), "Vérifier…");
    assert!(check.contains("aria-disabled=\"true\"") && check.contains("create-check-reason"));
}

#[test]
fn every_problem_says_its_line_and_what_to_do() {
    let (mut fixture, ui) = editing(TEXT);
    let mut invalid = problem(
        at(20, object("Service", "v1", Some("shop"), "api")),
        Code::CreateInvalid,
        Params::new(),
    );
    invalid.causes = vec![EditCause {
        field: Some("spec.ports[0].port".to_string()),
        reason: Some("FieldValueInvalid".to_string()),
        message: Some("Invalid value: 0: must be between 1 and 65535, inclusive".to_string()),
    }];
    let exists = problem(
        at(29, object("Namespace", "v1", None, "shop")),
        Code::CreateExists,
        Params::new(),
    );
    fixture.data.protected.apply_create(Event::CreateRejected {
        problems: vec![refused_by_the_role(), invalid, exists],
    });
    let html = page("create-refused", fixture, ui);
    let shown = editor(&html);
    in_order(
        shown,
        &[
            "3 problèmes, rien n'a été créé",
            "Ligne 1</span> Création",
            &format!(" de Deployment shop/api refusée (403) pour {IDENTITY}"),
            CAN_I,
            "Copier la commande",
            "Ligne 20<",
            "Le cluster refuse Service shop/api",
            "spec.ports[0].port",
            "must be between 1 and 65535",
            "Ligne 29<",
            "Namespace shop existe déjà : il n'a pas été modifié",
            "l'éditer dans son onglet YAML",
            "Vérifier…",
        ],
    );
    // The whole command, once: none that is cut before the resource.
    assert_eq!(shown.matches("can-i create").count(), 1);
    // What describes the field is the sentence, not the alert around it: WebKitGTK reads
    // nothing of an element with that role.
    let described = "<p id=\"create-problems\" class=\"fail-title\">3 problèmes";
    assert!(shown.contains(described));
    // The text stays, and can be checked again.
    assert!(shown.contains("registry.example.com/shop/api:2.4.0"));
    assert!(!button(shown, "Vérifier…").contains("disabled"));
}

/// What the network cut is not checked again by itself.
#[test]
fn a_check_that_the_network_cut_promises_no_new_try() {
    let (mut fixture, ui) = editing(TEXT);
    let service = object("Service", "v1", Some("shop"), "api");
    fixture.data.protected.apply_create(Event::CreateRejected {
        problems: vec![problem(service, Code::WatchUnreachable, Params::new())],
    });
    let html = page("create-cut", fixture, ui);
    assert!(editor(&html).contains("Serveur injoignable"), "{html}");
    assert!(!html.contains("Nouvelle tentative"));
}

#[test]
fn the_popup_lists_what_will_be_created_in_order() {
    let (fixture, ui) = asking(objects());
    let ui = popup_open(&fixture, ui);
    let html = page("create-popup", fixture, ui);
    let shown = popup(&html);
    in_order(
        shown,
        &[
            "Créer 3 objets",
            "Contexte",
            CONTEXT,
            "Identité",
            IDENTITY,
            "Type",
            "Objets",
            "Namespace",
            "shop",
            "Deployment",
            "shop/",
            "api",
            "Service",
            "payments/",
            "api",
            "Ils sont créés un par un, dans cet ordre.",
            "1 objet n'indique pas de namespace : il va dans payments",
            "1 objet n'est pas encore vérifié",
            "Annuler",
            "Créer",
        ],
    );
    assert!(!button(shown, "Créer").contains("disabled"));

    // The network goes away under it.
    let (mut fixture, ui) = asking(objects());
    fixture.status.connection.unreachable = true;
    let ui = popup_open(&fixture, ui);
    let html = page("create-popup-offline", fixture, ui);
    let create = button(popup(&html), "Créer");
    assert!(create.contains("aria-disabled=\"true\""), "{create}");
    assert!(create.contains("title=\"Hors ligne"), "{create}");
    assert!(!button(popup(&html), "Annuler").contains("disabled"));

    let (fixture, ui) = asking(vec![object("Deployment", "apps/v1", Some("shop"), "api")]);
    let ui = popup_open(&fixture, ui);
    let html = page("create-popup-one", fixture, ui);
    let shown = popup(&html);
    in_order(shown, &["Créer Deployment api", "Annuler", "Créer"]);
    assert!(!shown.contains("un par un"), "nothing to say of an order");
}

#[test]
fn the_popup_counts_then_a_stop_gives_the_text_back() {
    let (mut fixture, ui) = asking(objects());
    fixture
        .data
        .protected
        .apply_create(Event::CreateProgressed {
            progress: CreateProgress {
                step: CreateStep::Create,
                done: 1,
                total: 3,
            },
        });
    let ui = popup_open(&fixture, ui);
    let html = page("create-sending", fixture, ui);
    let shown = popup(&html);
    in_order(shown, &["Créer 3 objets", "1 sur 3", "Arrêter", "Créer"]);
    assert!(button(shown, "Créer").contains("disabled"));

    let (mut fixture, ui) = editing(TEXT);
    let mut left = objects();
    let service = left.pop().expect("the Service");
    left.pop();
    fixture.data.protected.apply_create(Event::CreateFinished {
        report: Box::new(CreateReport {
            request: 7,
            created: left,
            stopped: Some(refused_by_the_role()),
            not_sent: vec![service],
        }),
    });
    let html = page("create-stopped", fixture, ui);
    in_order(
        editor(&html),
        &[
            "La création s'est arrêtée avant la fin",
            "refusée (403)",
            "Créés : Namespace shop. Retirez-les du texte",
            "Pas envoyés : Service api",
            "Vérifier…",
        ],
    );
}

#[test]
fn a_text_is_not_dropped_without_a_question() {
    let (fixture, mut ui) = editing(TEXT);
    let create = ui.protected.create.as_mut().expect("the editor");
    create.leaving = true;
    let html = page("create-leaving", fixture, ui);
    let shown = &html[html.find("dialog leave-edit").expect("the question")..];
    in_order(
        shown,
        &[
            "Abandonner ce texte ?",
            "Le YAML à créer sera perdu : l'app ne le garde pas.",
            "Abandonner",
            "Continuer l'édition",
        ],
    );

    // A switch of context asks too, and says what goes.
    let (fixture, mut ui) = editing(TEXT);
    ui.live.confirm_switch = fixture.contexts.first().map(|context| context.name.clone());
    let html = page("create-switch", fixture, ui);
    let shown = &html[html.find("confirm-switch").expect("the question")..];
    in_order(shown, &["Le YAML à créer sera perdu"]);
}

#[test]
fn a_toast_says_what_was_created() {
    for (created, text) in [
        (objects(), "3 objets créés"),
        (objects().split_off(2), "Créé : Service api"),
    ] {
        let (mut fixture, mut ui) = editing(TEXT);
        ui.protected.create = None;
        fixture.data.protected.apply_create(Event::CreateFinished {
            report: Box::new(CreateReport {
                request: 7,
                created,
                stopped: None,
                not_sent: Vec::new(),
            }),
        });
        let html = page("create-toast", fixture, ui);
        let toast = &html[html.find("class=\"toast").expect("the toast")..];
        in_order(toast, &[text]);
    }
}
