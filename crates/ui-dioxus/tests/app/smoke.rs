//! Headless renders of screens 1 and 2 (the context picker and the Pods table) with
//! fixture data (dioxus-ssr), checked against their expected structure, plus an
//! injection corpus on every rendered field.
//!
//! Set `KD_DIOXUS_DUMP_DIR` to also write each render as a standalone HTML page (with
//! the real stylesheet and fonts) for a visual check in a browser.

use std::time::Duration;

use dioxus::prelude::*;
use kd_api::resources::{CellValue, ColumnDef, ColumnType, KindMode, KindStatus};
use kd_api::rows::{PodRow, ReadyCount, Severity};
use kd_api::view::{NamespaceFilter, SortColumn, SortDirection, SortSpec, TableId, TableSnapshot};
use kd_api::{Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_shell::{AuthKind, HostPhase};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::fixture::fleet::dump_page;
use kd_ui_dioxus::keys::open_picker;
use kd_ui_dioxus::lists::NamespaceMenu;
use kd_ui_dioxus::page::APP_CSS;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::UiState;
use kd_ui_dioxus::table::{CELL_FONT_SIZE, NAME_CAP, ROW_INSET, name_room};
use kd_ui_dioxus::text::{Face, middle_fit};
use kd_ui_dioxus::ui::{App, AppContext};

/// No-break space, as the catalog writes it in numbers and before `:` `?` `»`.
const NBSP: char = '\u{a0}';

/// Renders the app once, headless, on `fixture` with `ui` as the start state.
fn render(fixture: Fixture, ui: UiState, name: &str) -> String {
    render_in(fixture, ui, name, Catalog::french_utc())
}

/// [`render`] in the language of `catalog`.
fn render_in(fixture: Fixture, ui: UiState, name: &str, catalog: Catalog) -> String {
    render_with(fixture, ui, name, catalog, None)
}

/// [`render_in`] with these preferences (the settings of the assistant).
fn render_with(
    fixture: Fixture,
    ui: UiState,
    name: &str,
    catalog: Catalog,
    preferences: Option<kd_shell::settings::PreferencesWriter>,
) -> String {
    let source = Source::fixture(fixture);
    let context = AppContext {
        source: source.clone(),
        catalog: catalog.clone(),
        preferences,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    // A field is named by what it asks for, whatever it holds.
    for field in html.split("<input ").skip(1) {
        let field = field.split('>').next().unwrap_or_default();
        assert!(
            !field.contains("placeholder=") || field.contains("aria-label="),
            "{field}"
        );
    }
    // The window draws every page again, at least with the clock: a list where some elements
    // have a key and others none stops there, not here.
    dom.mark_all_dirty();
    dom.render_immediate_to_vec();
    dump_page(name, &html, &catalog);
    html
}

/// The UI state of screen 1: the picker open on the current context.
fn picker_open(fixture: &Fixture) -> UiState {
    let mut ui = UiState::default();
    let _ = open_picker(
        &mut ui,
        kd_ui_dioxus::picker::default_highlight(&fixture.contexts),
    );
    ui
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// The width of the columns of the list but the name: the pixels of the grid template of
/// its header row (the box, then the name, `minmax(0, 1fr)`, then the others).
fn other_columns_width(html: &str) -> f64 {
    column_widths(html).iter().sum()
}

/// The widths [`other_columns_width`] adds, the one of the box first.
fn column_widths(html: &str) -> Vec<f64> {
    let thead = html.find("class=\"thead grid\"").expect("the header row");
    let style = &html[thead..];
    let start = style.find("grid-template-columns:").expect("a template") + 22;
    let end = start
        + style[start..]
            .find(['"', ';'])
            .expect("the end of the template");
    let template = &style[start..end];
    assert!(
        template.trim_start().starts_with("32px minmax(0, 1fr)"),
        "{template}"
    );
    template
        .split_whitespace()
        .filter_map(|track| track.strip_suffix("px"))
        .map(|pixels| pixels.parse::<f64>().expect("a width in pixels"))
        .collect()
}

/// The Why tab of the drawer of a page, from its opening tag to the end of the page.
fn chain_panel(html: &str) -> &str {
    let start = html.find("class=\"chain inline").expect("a chain view");
    &html[start..]
}

#[test]
fn screen_two_shows_the_pods_table_like_the_reference() {
    let mut fixture = fixture::screen_two();
    fixture::serve_external_secrets(&mut fixture);
    let html = render(fixture, UiState::default(), "screen-2");

    // Sidebar: Pods, and the failing count of the ExternalSecrets only (critical text,
    // what it counts in its tooltip) on the caption of their folded group; no count
    // without data (the dashboard summary of the Pods is not in this fixture).
    assert!(html.contains("<span class=\"nl\">Pods</span>"));
    assert!(html.contains(&format!(
        "<span class=\"nl\">external-secrets.io</span><span class=\"n bad\" title=\"En échec{NBSP}: 1\">1</span>"
    )));
    assert!(
        !html.contains("<span class=\"n\">64<"),
        "no External Secrets total"
    );
    assert!(
        !html.contains(&format!("<span class=\"n\">49{NBSP}870<")),
        "no Pods total in the sidebar"
    );

    // The main bar (the title and the count) and the freshness header.
    assert!(html.contains(&format!(
        "<h1>Pods</h1><span class=\"count\">49{NBSP}870</span>"
    )));
    assert!(html.contains("état du 13/11 18:31"));
    assert!(html.contains(&format!("Chargement des Pods · 12{NBSP}000 / ~50{NBSP}000")));
    assert!(html.contains("class=\"bar\""));
    assert!(html.contains("width:24.0%"));

    // The saved views in the main bar, "Tous" active.
    assert!(html.contains("class=\"vtab on\""));
    assert!(html.contains("<span class=\"n\">Tous</span>"));
    for view in ["En échec", "En attente", "Redémarrés"] {
        assert!(
            html.contains(&format!("<span class=\"n\">{view}</span>")),
            "{view}"
        );
    }
    // Filter row: the namespace token, the filter with its keycap, "Colonnes c", the
    // frozen pill, the sort label; no key-hint strip, no row count repeated.
    assert!(html.contains("<span class=\"k\">Namespace</span><span class=\"v\">tous</span>"));
    assert!(html.contains(&format!(
        "placeholder=\"Filtrer{NBSP}: nom, statut, app=web…\""
    )));
    assert!(html.contains("title=\"Choisir les colonnes (c)\""));
    assert!(html.contains("Colonnes<span class=\"kbd\">c</span>"));
    assert!(html.contains(&format!("Tri{NBSP}: gravité, namespace, nom")));
    assert!(html.contains("14 mises à jour · R pour réordonner"));
    assert!(!html.contains("class=\"hints\""));
    assert!(!html.contains("class=\"table-bar\""));

    // Columns in order, sort arrow on Statut.
    let headers = [
        "Nom",
        "Namespace",
        "Ready",
        "Statut",
        "Redémarrages",
        "Node",
        "Âge",
    ];
    let mut last = 0;
    for header in headers {
        let at = html[last..]
            .find(&format!("title=\"{header}\">{header}<"))
            .unwrap_or_else(|| panic!("header {header} missing or out of order"));
        last += at;
    }
    assert!(html.contains("Statut</span><span class=\"arrow\">↓</span>"));

    // Every fixture row is rendered (the window covers the viewport and overscan).
    assert_eq!(
        count(&html, "role=\"row\" ") + count(&html, "role=\"row\">"),
        22
    );
    // A screen reader reaches each cell of the rows, and knows which entry is the page.
    assert!(count(&html, "role=\"gridcell\"") > 100);
    assert_eq!(
        count(&html, "role=\"gridcell\""),
        count(&html, "class=\"cell")
    );
    assert_eq!(count(&html, "aria-current=\"page\""), 1);

    // Selected row with its wash and accent bar class.
    let rows = html.find("class=\"table\"").expect("the table");
    let selected = rows
        + html[rows..]
            .find("aria-selected=\"true\"")
            .expect("a selected row");
    let row_start = html[..selected].rfind("<div").unwrap();
    assert!(html[row_start..selected].contains(" sel"));
    assert!(html[selected..selected + 400].contains(fixture::SELECTED_POD));

    // Middle truncation with the full name in the tooltip.
    assert!(html.contains(&format!("title=\"{}\"", fixture::LONG_POD_NAME)));
    // The rows of a 1440 px window run edge to edge in the panel (1 224 px, less the
    // inset of a row at each end): the name column takes what the other columns (in
    // pixels) leave, at least what it asks for. The longest name shows whole there, and
    // is cut once, in its middle, in a list short of room.
    let mut narrow_ui = UiState::default();
    narrow_ui.pods.viewport_width = 700.0;
    narrow_ui.pods.resized = true;
    let narrow = render(fixture::screen_two(), narrow_ui, "screen-2-narrow");
    for (page, width, cuts) in [(&html, 1224.0, 0), (&narrow, 700.0, 1)] {
        let first_width = width - 2.0 * ROW_INSET - other_columns_width(page);
        assert!(first_width >= NAME_CAP, "{first_width}");
        let shown = middle_fit(
            fixture::LONG_POD_NAME,
            name_room(first_width),
            CELL_FONT_SIZE,
            Face::Strong,
        );
        assert_eq!(shown.matches('…').count(), cuts, "{shown}");
        assert!(page.contains(&format!(">{shown}<")), "{shown}");
    }

    // Status colors.
    for tone in ["st crit", "st warn", "st prog", "st done", "st ok"] {
        assert!(html.contains(tone), "{tone} missing");
    }
    assert!(html.contains(">CreateContainerConfigError<"));
    assert!(html.contains(">Init:1/3<"));
    assert!(html.contains("cell ready partial"));
    assert!(html.contains(">1/2<"));

    // Only the rows of the possibly stale watch are desaturated: 3 batch rows.
    assert_eq!(count(&html, " stale\""), 3);

    // Ages are relative, kubectl style.
    assert!(html.contains(">7m<"));
    assert!(html.contains(">41s<"));
    assert!(html.contains(">12d<"));

    // The sidebar foot: connected; the context is the switcher's.
    assert!(html.contains("<span class=\"state\">Connecté</span>"));
    assert!(html.contains("<span class=\"name\">kind-kwok-bench</span>"));
    // The main bar: the stale watches chip (its detail in the tooltip), the compact
    // resync, live, then "Protégé" (what it means in its tooltip).
    let stale = html
        .find("class=\"chip-warn watches\"")
        .expect("the stale chip");
    let resync = html.find("resync 12k/50k").expect("the resync");
    let live = html.find("class=\"live-state\"").expect("the live state");
    let protected = html.find(">Protégé<").expect("the protected mark");
    assert!(stale < resync && resync < live && live < protected);
    assert!(
        html.contains("title=\"watches périmées (1) · Pods/batch · possiblement périmé (09:09)\"")
    );
    assert!(html.contains(">watches périmées (1)<"));
    assert!(
        html.contains(
            "title=\"Consulter ne change rien · chaque action demande une confirmation\""
        )
    );
    assert!(html.contains(&format!("49{NBSP}934 objets surveillés")));

    // The context switcher, closed.
    assert!(html.contains("class=\"ctx\""));
    assert!(html.contains("aria-expanded=\"false\""));
    assert!(!html.contains("popover"));
}

/// The column chooser of the Pods: the columns hidden there leave the header and the
/// rows (their room goes to the others), the name stays; its popover lists the name
/// (always shown) and every column with its checkbox.
#[test]
fn the_column_chooser_hides_columns_of_the_pods_table() {
    use kd_ui_dioxus::columns::{ColumnId, columns};
    use kd_ui_dioxus::state::Screen;
    let mut ui = UiState::default();
    let pods = columns(Screen::Pods, &kd_api::resources::KindView::closed(), false);
    for column in &pods {
        if matches!(
            column.id,
            ColumnId::Fixed(kd_api::view::SortColumn::Node | kd_api::view::SortColumn::Restarts)
        ) {
            ui.columns.toggle(Screen::Pods, column);
        }
    }
    ui.columns.menu = Some(2);
    let html = render(fixture::screen_two(), ui, "pods-columns");
    let table = &html[html.find("class=\"table\"").expect("the table")..];
    assert!(!table.contains("title=\"Node\""));
    assert!(!table.contains("title=\"Redémarrages\""));
    assert!(!table.contains("ip-10-0-12-41"), "no Node cell");
    for header in ["Nom", "Namespace", "Ready", "Statut", "Âge"] {
        assert!(
            table.contains(&format!("title=\"{header}\">{header}<")),
            "{header}"
        );
    }
    // Five columns: the name, then four widths, between the track of the box and the one of
    // the "⋮" of the rows.
    let thead = &table[table.find("grid-template-columns:").expect("a template")..];
    let template = &thead[..thead.find(['"', ';']).expect("its end")];
    assert_eq!(
        template
            .split_whitespace()
            .filter(|track| track.ends_with("px"))
            .count(),
        6
    );
    assert!(template.ends_with(" 30px"), "{template}");
    // The popover: "Colonnes par défaut" unchecked, the name always shown, Node off.
    let menu = &html[html
        .find("class=\"ns-menu cols-menu on-slab\"")
        .expect("the chooser")..];
    assert!(menu.contains("Colonnes par défaut"));
    assert!(menu.contains("title=\"Toujours affichée\""));
    let row = |label: &str| -> &str {
        let at = menu.find(&format!(">{label}</span>")).expect("a row");
        &menu[menu[..at].rfind("<li").expect("its item")..at]
    };
    assert!(row("Nom").contains("aria-selected=\"true\""));
    assert!(row("Nom").contains("aria-disabled=\"true\""));
    assert!(row("Node").contains("aria-selected=\"false\""));
    assert!(row("Statut").contains("aria-selected=\"true\""));
    assert!(row("Colonnes par défaut").contains("aria-selected=\"false\""));
}

#[test]
fn screen_one_shows_the_context_picker_like_the_reference() {
    let fixture = fixture::screen_two();
    let ui = picker_open(&fixture);
    let html = render(fixture, ui, "screen-1");

    // The picker fills the main panel (frame A7): no main bar, no scrim, no popover.
    assert!(html.contains("class=\"ctx open\""));
    assert!(html.contains("aria-expanded=\"true\""));
    assert!(html.contains("class=\"welcome\""));
    assert!(!html.contains("class=\"scrim\"") && !html.contains("class=\"popover\""));
    assert!(!html.contains("class=\"mainbar"));
    assert!(html.contains("placeholder=\"Filtrer les contextes\""));
    // "All my clusters", then the contexts.
    assert_eq!(count(&html, "role=\"option\""), 1 + 12);

    // The open context holds the highlight and its chip; nothing else is selected
    // (the Pods table is not drawn under the picker).
    assert!(html.contains("class=\"wrow on open\""));
    assert_eq!(count(&html, "aria-selected=\"true\""), 1);
    assert!(!html.contains(fixture::SELECTED_POD));

    // Auth types and last opened.
    for label in [
        ">exec · aws<",
        ">exec · kubelogin<",
        ">exec · gke-gcloud-auth-plugin<",
        ">jeton<",
        ">certificat client<",
        ">oidc · non pris en charge<",
        ">aujourd&#39;hui<",
        ">hier<",
        ">il y a 2 jours<",
        ">il y a 6 jours<",
        ">31/10<",
        ">jamais<",
        ">—<",
    ] {
        assert!(html.contains(label), "{label} missing");
    }
    // No context carries a label: no tag in the rows or the switcher, no dot.
    assert_eq!(count(&html, "class=\"env "), 0);
    assert_eq!(count(&html, "edot"), 0);
    // The unsupported context is greyed.
    assert_eq!(count(&html, "class=\"wrow off\""), 1);

    // A long name ends with an ellipsis, whole in its tooltip.
    let arn = "arn:aws:eks:eu-west-1:123456789012:cluster/payments";
    assert!(html.contains(&format!("title=\"{arn}\"")));

    // Recent, most recent first; then Others, by name.
    let order = [
        ">Récents<",
        ">kind-kwok-bench<",
        ">prod-eu-west<",
        ">staging-eu<",
        ">k3d-lab<",
        ">Autres<",
        ">arn:aws",
        ">minikube<",
        ">legacy-oidc<",
    ];
    let mut last = 0;
    for part in order {
        let at = html[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order"));
        last += at;
    }
}

#[test]
fn the_picker_filters_as_you_type() {
    let fixture = fixture::screen_two();
    let mut ui = picker_open(&fixture);
    ui.picker.query = "prod".to_string();
    let html = render(fixture, ui, "screen-1-filtered");
    assert_eq!(count(&html, "role=\"option\""), 2);

    let fixture = fixture::screen_two();
    let mut ui = picker_open(&fixture);
    ui.picker.query = "zzzz".to_string();
    let html = render(fixture, ui, "screen-1-no-match");
    assert_eq!(count(&html, "role=\"option\""), 0);
    assert!(html.contains(&format!("Aucun contexte trouvé pour «{NBSP}zzzz{NBSP}»")));
    // No row: the footer keeps its button, without the key hints.
    assert!(!html.contains("class=\"hints\""));
    assert!(html.contains(">Ouvrir un fichier kubeconfig…<"));
}

#[test]
fn without_a_kubeconfig_the_picker_footer_holds_only_its_button() {
    let mut fixture = fixture::welcome();
    fixture.contexts.clear();
    fixture.kubeconfig.error = Some((
        kd_api::Code::AuthKubeconfigNotFound,
        [(
            kd_api::codes::param::PATH.to_string(),
            "/Users/kd/.kube/config".to_string(),
        )]
        .into_iter()
        .collect(),
    ));
    let ui = fixture::welcome_ui(&fixture);
    let html = render(fixture, ui, "welcome-empty");
    assert_eq!(count(&html, "role=\"option\""), 0);
    assert!(html.contains("class=\"wempty\""));
    assert!(!html.contains("class=\"hints\""));
    assert!(html.contains("class=\"wft\""));
    assert!(html.contains(">Ouvrir un fichier kubeconfig…<"));
}

/// The kubeconfig files opened in the app ("Open a kubeconfig file…", remembered from
/// one launch to the next) under the box: none, frame A7 as before (`welcome`); one
/// read, one missing, one that cannot be read (`welcome-files`, in English and German);
/// the highlight on the missing one (`welcome-files-forget`); the picker over the
/// Issues screen while a context of an opened file is open (`picker-files-open`: its
/// "Forget" disabled).
#[test]
fn the_picker_lists_the_files_opened_in_the_app() {
    use kd_catalog::Locale;
    let in_locale = |locale| Catalog::french_utc().with_locale(locale);
    let plain = render_in(
        fixture::welcome(),
        fixture::welcome_ui(&fixture::welcome()),
        "welcome",
        in_locale(Locale::En),
    );
    assert!(!plain.contains("wfiles") && !plain.contains("wfrow"));
    assert!(plain.contains("5 contexts from <span class=\"mono\">~/.kube/config</span>."));

    let files = fixture::welcome_files();
    let ui = fixture::welcome_ui(&files);
    let html =
        render_in(files, ui.clone(), "welcome-files", in_locale(Locale::En)).replace("&#39;", "'");
    assert!(
        html.contains("6 contexts from <span class=\"files\" tabindex=\"0\">2 kubeconfig files")
    );
    assert!(html.contains(">Kubeconfig files opened in the app<"));
    assert_eq!(count(&html, "class=\"wfrow"), 3);
    for text in [
        // The folder and the file name apart (the folder gives way first), the whole
        // path in the tooltip.
        "title=\"~/work/kwok-lab.yaml\"><span class=\"fd\">~/work/</span><span class=\"fb\">kwok-lab.yaml</span>",
        ">1 context<",
        "title=\"~/Downloads/old-staging.yaml\"><span class=\"fd\">~/Downloads/</span><span class=\"fb\">old-staging.yaml</span>",
        ">File not found<",
        "title=\"~/tmp/broken.yaml\"><span class=\"fd\">~/tmp/</span><span class=\"fb\">broken.yaml</span>",
        ">Can't be read<",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    // The lines are the options of a list the field controls with the rows.
    assert!(html.contains(
        "<ul id=\"picker-files\" role=\"listbox\" aria-labelledby=\"picker-files-heading\">"
    ));
    assert!(html.contains("aria-controls=\"picker-list picker-files\""));
    assert!(plain.contains("aria-controls=\"picker-list\""));
    assert_eq!(count(&html, ">Forget<"), 3);
    assert_eq!(count(&html, "class=\"fs warn\""), 2);
    assert!(html.contains("title=\"Forget ~/work/kwok-lab.yaml (the file stays on disk)\""));
    assert!(html.contains(">kind-kwok-lab<") && html.contains(">127.0.0.1:7443<"));
    // The box, then the files box; no refusal line.
    let order = ["class=\"wbox\"", "class=\"wfiles\""];
    let mut last = 0;
    for part in order {
        let at = html[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order"));
        last += at;
    }
    assert!(!html.contains("wfile-error"));

    let german = render_in(
        fixture::welcome_files(),
        ui.clone(),
        "welcome-files-de",
        in_locale(Locale::De),
    );
    for text in [
        ">In der App geöffnete Kubeconfig-Dateien<",
        ">1 Kontext<",
        ">Datei nicht gefunden<",
        ">Nicht lesbar<",
        ">Vergessen<",
    ] {
        assert!(german.contains(text), "{text} missing");
    }

    // The highlight on the missing file: its line washed, no row; move and forget.
    let mut forget_ui = ui;
    forget_ui.picker.highlighted_file =
        Some(std::path::Path::new(fixture::WELCOME_HOME).join(fixture::WELCOME_OPENED_FILES[1]));
    let html = render_in(
        fixture::welcome_files(),
        forget_ui,
        "welcome-files-forget",
        in_locale(Locale::En),
    );
    assert!(
        html.contains("id=\"picker-file-1\" class=\"wfrow on\""),
        "{html}"
    );
    assert_eq!(count(&html, "class=\"wfrow on\""), 1);
    assert!(!html.contains("class=\"wrow on"));
    assert!(html.contains("aria-activedescendant=\"picker-file-1\""));
    assert!(html.contains(
        "id=\"picker-file-1\" class=\"wfrow on\" role=\"option\" aria-selected=\"true\""
    ));
    assert_eq!(count(&html, "aria-selected=\"true\""), 1);
    assert!(html.contains(">move<") && html.contains(">forget<"));
    assert!(!html.contains(">open<"));

    // ⌘O over the Issues screen while kind-kwok-lab (of an opened file) is open.
    let open = fixture::issues_from_opened_file();
    let mut open_ui = fixture::issues_ui();
    let _ = open_picker(
        &mut open_ui,
        kd_ui_dioxus::picker::default_highlight(&open.contexts),
    );
    let html = render_in(open, open_ui, "picker-files-open", in_locale(Locale::En));
    assert!(html.contains("class=\"wrow on open\""), "{html}");
    assert!(html.contains("kind-kwok-lab</span> is open."), "{html}");
    let start = html.find("id=\"picker-file-0\"").expect("the first line");
    let end = html[start..].find("</li>").expect("its end");
    let line = &html[start..start + end];
    assert!(line.contains("disabled"), "{line}");
    assert!(
        line.contains(
            "title=\"kind-kwok-lab is open from this file. Open another context to forget it.\""
        ),
        "{line}"
    );
}

#[test]
fn look_alike_contexts_are_marked_in_the_picker() {
    // The welcome list and a twin of prod-eu-west that ends with a bidi override.
    let mut fixture = fixture::welcome();
    let mut twin = fixture.contexts[0].clone();
    twin.name = "prod-eu-west\u{202e}".to_string();
    twin.server = "evil.example.internal".to_string();
    twin.kubeconfig_current = false;
    twin.cached_at = None;
    fixture.contexts.push(twin);
    let plain = render(
        fixture::welcome(),
        fixture::welcome_ui(&fixture::welcome()),
        "welcome-plain",
    );
    let ui = fixture::welcome_ui(&fixture);
    let html = render(fixture, ui, "picker-twins");
    // "All my clusters", then the contexts.
    assert_eq!(count(&html, "role=\"option\""), 1 + 6);
    assert_eq!(count(&html, "class=\"chip twin\""), 2);
    assert!(html.contains(">sosie<"));
    assert!(html.contains(
        "<span class=\"cn\" title=\"prod-eu-west\\u{202e}\"><span>prod-eu-west</span><span class=\"hidden-char\">U+202E</span></span><span class=\"chip twin\""
    ));
    assert!(html.contains(
        "<span class=\"cn\" title=\"prod-eu-west\"><span>prod-eu-west</span></span><span class=\"chip twin\""
    ));
    assert!(!html.contains('\u{202e}'));
    // The boxes have their own class: an "esc" keycap keeps its look.
    assert!(APP_CSS.contains("\n.hidden-char {") && !APP_CSS.contains("\n.esc {"));
    // The other rows are drawn as without the twin.
    for name in [
        "staging-eu",
        "kind-kwok-bench",
        "prod-us-east",
        "legacy-oidc",
    ] {
        let row = |page: &str| -> String {
            let at = page
                .find(&format!("title=\"{name}\">{name}<"))
                .unwrap_or_else(|| panic!("{name} missing"));
            let start = page[..at].rfind("role=\"option\"").expect("its row");
            let end = page[at..]
                .find("role=\"option\"")
                .map_or(page.len(), |end| at + end);
            page[start..end]
                .split_once("<div id=\"picker-row-")
                .map_or(&page[start..end], |(row, _)| row)
                .to_string()
        };
        assert_eq!(row(&html), row(&plain), "{name}");
    }
}

#[test]
fn an_empty_table_shows_why() {
    // Cold start: the list streams in, the table never looks empty.
    let mut fixture = fixture::screen_two();
    fixture.pods = TableSnapshot::empty(kd_api::view::TableId::Pods).into();
    let html = render(fixture, UiState::default(), "cold-start");
    let loading = format!("Chargement des Pods · 12{NBSP}000 / ~50{NBSP}000");
    assert_eq!(html.matches(&loading).count(), 1, "said once");
    assert!(html.contains("class=\"ghosts\"") && !html.contains("class=\"empty\""));

    // A filter without result: what it looks in, and the button that clears it.
    let mut fixture = fixture::screen_two();
    let mut pods = TableSnapshot::empty(kd_api::view::TableId::Pods);
    pods.filter = "zzzz".to_string();
    pods.unfiltered_count = 49_870;
    fixture.pods = pods.into();
    fixture.status.phase = HostPhase::Live;
    fixture.status.lists.clear();
    let html = render(fixture, UiState::default(), "no-result");
    assert!(html.contains(&format!(
        "<p class=\"empty-title\">Aucun résultat pour «{NBSP}zzzz{NBSP}»</p><p class=\"empty-note\">"
    )));
    assert!(html.contains(">Effacer le filtre</button>") && !html.contains("ghosts"));
    // In a row and a cell: a screen reader is given nothing else of a grid.
    let in_a_cell =
        "<div role=\"row\"><div role=\"gridcell\"><div class=\"empty\" role=\"status\">";
    assert!(html.contains(in_a_cell));
    // The count is in the main bar only: the rows shown over the total while the
    // filter hides rows, the whole sentence in its tooltip (the views count the scope).
    assert!(html.contains(&format!(
        "<span class=\"count\" title=\"Affichés{NBSP}: 0 sur 49{NBSP}870\">0 / 49{NBSP}870</span>"
    )));
    assert_eq!(html.matches(&format!("0 sur 49{NBSP}870")).count(), 1);

    // A saved view without a row keeps its tab and says so.
    let mut fixture = fixture::screen_two();
    let mut pods = TableSnapshot::empty(kd_api::view::TableId::Pods);
    pods.view = kd_api::view::ListView::Pending;
    pods.unfiltered_count = 49_870;
    fixture.pods = pods.into();
    fixture.status.phase = HostPhase::Live;
    fixture.status.lists.clear();
    let mut ui = UiState::default();
    ui.pods.view = kd_api::view::ListView::Pending;
    let html = render(fixture, ui, "empty-view");
    assert!(html.contains(&format!("Rien dans «{NBSP}En attente{NBSP}»")));
    assert!(html.contains("<span class=\"n\">En attente</span><span class=\"c\">0</span>"));
    assert!(html.contains(">Effacer le filtre</button>"));
    // Its "Statut" token, with its ×.
    assert!(html.contains("<span class=\"k\">Statut</span><span class=\"v\">En attente</span>"));
    assert!(html.contains("title=\"Retirer le filtre Statut En attente\""));
}

#[test]
fn hostile_cluster_text_is_escaped_everywhere() {
    let corpus = [
        "<img src=x onerror=alert(1)>",
        "</script><script>alert(1)</script>",
        "\"><svg onload=alert(1)>",
        "x\u{202E}gnp.exe",
    ];
    let mut pods = fixture::screen_two_pods();
    for (index, text) in corpus.iter().enumerate() {
        pods.rows.push_back_mut(PodRow {
            key: ObjectKey::namespaced(Kind::Pod, text, &format!("{text}-{index}")),
            ready: ReadyCount { ready: 0, total: 1 },
            status: (*text).to_string(),
            severity: Severity::Failing,
            restarts: 0,
            last_restart_at: None,
            node: Some((*text).to_string()),
            created_at: fixture::NOW,
            labels: Default::default(),
            meters: Default::default(),
            deleted: false,
        });
    }
    let mut fixture = fixture::screen_two();
    fixture.pods = pods.into();
    for (context, text) in fixture.contexts.iter_mut().zip(corpus.iter()) {
        context.name = (*text).to_string();
        context.server = (*text).to_string();
        context.auth = AuthKind::Exec {
            plugin: (*text).to_string(),
        };
    }
    let ui = picker_open(&fixture);
    let html = render(fixture, ui, "injection");
    for tag in ["<img", "<script", "</script", "<svg onload"] {
        assert!(!html.contains(tag), "{tag} reached the page");
    }
    assert!(html.contains("&#60;img src=x onerror=alert(1)&#62;"));
    assert!(!html.contains('\u{202E}'), "bidi override reached the page");
}

#[test]
fn no_catalog_key_leaks_into_the_page() {
    let fixture = fixture::screen_two();
    let ui = picker_open(&fixture);
    let html = render(fixture, ui, "keys");
    for prefix in [
        "header.",
        "status.",
        "nav.",
        "table.",
        "empty.",
        "loading.",
        "context.",
        "auth_kind.",
        "freshness.",
        "column.",
        "host_error.",
        "eso_state.",
    ] {
        assert!(
            !html.contains(&format!(">{prefix}")) && !html.contains(&format!("\"{prefix}")),
            "a raw {prefix}* key is shown"
        );
    }
}

#[test]
fn pods_is_pinned_and_the_tables_pick_a_namespace() {
    // Pods is the first entry of "Workloads", under "Cluster" (the dashboard).
    let html = render(fixture::screen_two(), UiState::default(), "namespace-all");
    let workloads = html.find(">Workloads<").expect("the Workloads section");
    let pods = html[workloads..]
        .find("<span class=\"nl\">Pods<")
        .map(|at| workloads + at)
        .expect("Pods entry");
    let entry = &html[html[..pods].rfind("<div").unwrap_or(0)..pods];
    assert!(
        entry.contains("class=\"nav kind active cursor\""),
        "{entry}"
    );
    assert!(
        html.find(">Vue d&#39;ensemble<")
            .is_some_and(|overview| overview < workloads)
    );
    // The namespace token ("Namespace tous ▾"), its popover closed, no ×.
    assert!(html.contains("class=\"tok ns\""));
    assert!(html.contains("class=\"tok-open\""));
    assert!(html.contains("aria-expanded=\"false\""));
    assert!(!html.contains("class=\"ns-menu on-slab\""));
    assert!(!html.contains("Retirer le filtre Namespace"));

    // Namespaces picked (those of every list): the token shows the one picked, or how
    // many, with its × (nothing filters the list without showing); its popover lists
    // "Tous les namespaces", then those chosen, then the others, each with its box.
    let picked = |names: &[&str], open: bool| UiState {
        namespace: NamespaceFilter::from_names(names.iter().copied()),
        namespace_menu: open.then(|| NamespaceMenu {
            first: names.iter().map(|name| (*name).to_string()).collect(),
            ..NamespaceMenu::default()
        }),
        ..UiState::default()
    };
    let seen = |names: &[&str]| {
        let mut fixture = fixture::screen_two();
        let mut pods = (*fixture.pods).clone();
        pods.namespace = NamespaceFilter::from_names(names.iter().copied());
        pods.namespaces = vec!["batch".to_string(), "payments".to_string()];
        fixture.pods = pods.into();
        fixture
    };
    let html = render(
        seen(&["payments"]),
        picked(&["payments"], false),
        "namespace-payments",
    );
    assert!(html.contains("class=\"tok ns set\""));
    assert!(html.contains("<span class=\"v\">payments</span>"));
    assert!(html.contains("title=\"Retirer le filtre Namespace payments\""));
    let html = render(
        seen(&["payments"]),
        picked(&["payments"], true),
        "namespace-menu",
    );
    assert!(html.contains("aria-expanded=\"true\""));
    let menu = &html[html.find("class=\"ns-menu on-slab\"").expect("the popover")..];
    let all = menu.find(">Tous les namespaces<").expect("every namespace");
    let chosen = menu.find(">payments<").expect("the namespace chosen");
    let other = menu.find(">batch<").expect("another namespace seen");
    assert!(
        all < chosen && chosen < other,
        "the namespaces chosen first"
    );
    assert!(menu.contains("placeholder=\"Rechercher un namespace\""));
    assert_eq!(menu.matches("class=\"box on\"").count(), 1);

    // Two namespaces: "2 namespaces".
    let two = ["batch", "payments"];
    let html = render(seen(&two), picked(&two, false), "namespace-two");
    assert!(html.contains("<span class=\"v\">2 namespaces</span>"));
    assert!(html.contains("title=\"Retirer le filtre Namespace 2 namespaces\""));

    // Namespaces without row say so.
    let empty = |names: &[&str]| {
        let mut fixture = fixture::screen_two();
        let mut pods = TableSnapshot::empty(kd_api::view::TableId::Pods);
        pods.namespace = NamespaceFilter::from_names(names.iter().copied());
        pods.unfiltered_count = 12;
        fixture.pods = pods.into();
        fixture.status.phase = HostPhase::Live;
        fixture.status.lists.clear();
        fixture
    };
    let html = render(empty(&["gone"]), picked(&["gone"], true), "namespace-empty");
    assert!(html.contains("Rien dans le namespace gone"));
    assert!(
        html.contains(">gone<"),
        "the picked namespace stays a choice"
    );
    let gone = ["gone", "old"];
    let html = render(empty(&gone), picked(&gone, false), "namespaces-empty");
    assert!(html.contains("Rien dans les namespaces choisis"));
}

/// The fixture of the Applications table: Applications served, their table open with a
/// degraded, an out-of-sync and a healthy one.
fn argo_fixture() -> Fixture {
    use kd_api::resources::argo;
    use kd_api::resources::{
        CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView,
        ResourceKind,
    };
    use kd_api::rows::Severity;
    let id = argo::applications();
    let mut fixture = fixture::screen_two();
    fixture.kinds = std::sync::Arc::new(KindList {
        kinds: vec![ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "Application".to_string(),
            group: argo::GROUP.to_string(),
            version: "v1alpha1".to_string(),
            plural: argo::APPLICATIONS.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Custom,
            dedicated_page: false,
        }],
        ..KindList::default()
    });
    let column = |name: &str| ColumnDef {
        name: name.to_string(),
        column_type: ColumnType::String,
        format: String::new(),
        priority: 0,
    };
    let mut view = KindView::closed();
    view.kind = Some(id);
    view.columns = ["Name", "Sync Status", "Health Status", "Project"]
        .into_iter()
        .map(column)
        .collect();
    view.primary_columns = 4;
    for (name, sync, health, severity) in [
        ("payments-api", "Synced", "Degraded", Severity::Failing),
        ("search-indexer", "OutOfSync", "Healthy", Severity::Warning),
        ("web-frontend", "Synced", "Healthy", Severity::Healthy),
    ] {
        view.table.rows.push_back_mut(GenericRow {
            key: ObjectKey::namespaced(Kind::Resource(id), "argocd", name),
            uid: None,
            resource_version: None,
            cells: [name, sync, health, "payments"]
                .into_iter()
                .map(|text| CellValue::Text(text.to_string()))
                .collect(),
            primary_cells: 4,
            created_at: None,
            deleting_at: None,
            severity,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        });
    }
    view.table.unfiltered_count = 3;
    // The views the core announces for Applications, and its counts.
    use kd_api::view::{ListView, ViewMarks};
    view.views = vec![
        ListView::Degraded,
        ListView::OutOfSync,
        ListView::Progressing,
    ];
    view.table
        .view_counts
        .add(ViewMarks::of(&[ListView::Degraded]));
    view.table
        .view_counts
        .add(ViewMarks::of(&[ListView::OutOfSync]));
    view.table.view_counts.add(ViewMarks::NONE);
    fixture.kind_view = std::sync::Arc::new(view);
    fixture
}

/// The screen of the Applications of Argo CD: the generic table of their kind.
fn applications_screen() -> kd_ui_dioxus::state::Screen {
    kd_ui_dioxus::state::Screen::Kind(kd_api::resources::argo::applications())
}

/// The screen of the Certificates of cert-manager: the generic table of their kind.
fn certificates_screen() -> kd_ui_dioxus::state::Screen {
    kd_ui_dioxus::state::Screen::Kind(kd_api::resources::cert_manager::certificates())
}

#[test]
fn the_applications_table_counts_and_tones_the_applications() {
    let ui = UiState {
        screen: applications_screen(),
        ..UiState::default()
    };
    let html = render(argo_fixture(), ui, "argo");
    for text in [
        "<h1>Applications</h1><span class=\"count\">3</span>",
        // The saved views and their counts, in the main bar.
        "<span class=\"n\">Tous</span>",
        "<span class=\"n\">Dégradées</span><span class=\"c\">1</span>",
        "<span class=\"n\">Désynchronisées</span><span class=\"c\">1</span>",
        "<span class=\"n\">En cours</span><span class=\"c\">0</span>",
        "class=\"st crit\"",
        "class=\"st warn\"",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    // No KPI tiles, no band: the views count.
    assert!(!html.contains("card kpis") && !html.contains(">Synchronisation<"));
    assert!(
        html.contains("class=\"nav kind grouped active\""),
        "the Applications entry active, its group open"
    );
    assert!(html.contains("<span class=\"nl\">argoproj.io</span>"));
}

/// The Applications entry while their table is open: the periodic reading when there
/// is a Ready one (even while open: one source), else the rows of the table.
#[test]
fn the_open_applications_table_counts_from_the_reading_first() {
    use kd_api::overview::{ApplicationCounts, Reading};
    let argo_ui = || UiState {
        screen: applications_screen(),
        ..UiState::default()
    };
    let entry = "<span class=\"nl\">Applications</span>";
    let with = |applications: Option<Reading<ApplicationCounts>>| {
        let mut fixture = argo_fixture();
        if let Some(applications) = applications {
            let (mut summary, _) =
                fixture::overview::fixture(fixture.now, kd_api::OverviewRange::Day);
            summary.kinds.applications = applications;
            fixture.data.overview_summary = Some(Box::new(summary));
        }
        fixture
    };
    // No summary: the rows (payments-api Degraded).
    let html = render(with(None), argo_ui(), "argo-open-rows");
    assert!(html.contains(&format!(
        "{entry}<span class=\"n bad\" title=\"En échec{NBSP}: 1\">1</span>"
    )));
    // A Ready reading wins while the view is open.
    let reading = Reading::Ready {
        value: ApplicationCounts {
            total: 14,
            out_of_sync: 2,
            ..ApplicationCounts::default()
        },
        at: fixture::NOW,
        truncated: false,
    };
    let html = render(with(Some(reading)), argo_ui(), "argo-open-reading");
    assert!(html.contains(&format!(
        "{entry}<span class=\"n warn\" title=\"2 à surveiller\">2</span>"
    )));
    // A refused reading: the rows again.
    let refused = Reading::Forbidden { at: fixture::NOW };
    let html = render(with(Some(refused)), argo_ui(), "argo-open-forbidden");
    assert!(html.contains(&format!(
        "{entry}<span class=\"n bad\" title=\"En échec{NBSP}: 1\">1</span>"
    )));
}

/// The sidebar of the Issues screen with Applications and Certificates served and their
/// periodic readings: their counts with their tables closed (Applications 1 and
/// Certificates 2 to watch), on the captions of their folded groups, then on their
/// entries once the groups open; Pods as before.
#[test]
fn the_application_and_certificate_counts_show_from_the_readings() {
    let served = || {
        let mut fixture = fixture::issues_view();
        fixture::serve_add_ons(&mut fixture);
        let now = fixture.now;
        fixture::overview_data(&mut fixture.data, now, kd_api::OverviewRange::Day);
        let summary = fixture
            .data
            .overview_summary
            .as_deref_mut()
            .expect("a summary");
        fixture::add_on_readings(summary, now);
        let failing_pods = summary.pods.counts.failing();
        (fixture, failing_pods)
    };
    let (fixture, failing_pods) = served();
    let html = render(fixture, fixture::issues_ui(), "sidebar-add-on-counts");
    for text in [
        "<span class=\"nl\">argoproj.io</span><span class=\"n warn\" title=\"1 à surveiller\">1</span>"
            .to_string(),
        "<span class=\"nl\">cert-manager.io</span><span class=\"n warn\" title=\"2 à surveiller\">2</span>"
            .to_string(),
        format!("<span class=\"nl\">Pods</span><span class=\"n bad\" title=\"En échec{NBSP}: {failing_pods}\">"),
    ] {
        assert!(html.contains(&text), "{text} missing");
    }
    let mut ui = fixture::issues_ui();
    ui.kinds.open_groups.insert("argoproj.io".to_string());
    ui.kinds.open_groups.insert("cert-manager.io".to_string());
    let html = render(served().0, ui, "sidebar-add-on-counts-open");
    for text in [
        "<span class=\"nl\">Applications</span><span class=\"n warn\" title=\"1 à surveiller\">1</span>",
        "<span class=\"nl\">Certificates</span><span class=\"n warn\" title=\"2 à surveiller\">2</span>",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
}

/// The fixture of the Certificates table: Certificates served, their table open with
/// an expired, an urgent, a renewing and a ready one.
fn cert_manager_fixture() -> Fixture {
    use kd_api::resources::cert_manager;
    use kd_api::resources::{
        CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView,
        ResourceKind,
    };
    use kd_api::rows::Severity;
    const DAY: i64 = 86_400_000;
    let id = cert_manager::certificates();
    let mut fixture = fixture::screen_two();
    let now = fixture.now;
    fixture.kinds = std::sync::Arc::new(KindList {
        kinds: vec![ResourceKind {
            id,
            kind: Kind::Resource(id),
            name: "Certificate".to_string(),
            group: cert_manager::GROUP.to_string(),
            version: "v1".to_string(),
            plural: cert_manager::CERTIFICATES.to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Custom,
            dedicated_page: false,
        }],
        ..KindList::default()
    });
    let column = |name: &str, column_type: ColumnType| ColumnDef {
        name: name.to_string(),
        column_type,
        format: String::new(),
        priority: 0,
    };
    let mut view = KindView::closed();
    view.kind = Some(id);
    view.columns = vec![
        column("Name", ColumnType::String),
        column("Ready", ColumnType::String),
        column("Issuer", ColumnType::String),
        column("Expires", ColumnType::Date),
    ];
    view.primary_columns = 4;
    for (name, ready, days, severity) in [
        ("admin-tls", "False", -2, Severity::Failing),
        ("shop-tls", "True", 5, Severity::Healthy),
        ("search-tls", "True", 21, Severity::Healthy),
        ("www-tls", "True", 70, Severity::Healthy),
    ] {
        view.table.rows.push_back_mut(GenericRow {
            key: ObjectKey::namespaced(Kind::Resource(id), "web", name),
            uid: None,
            resource_version: None,
            cells: vec![
                CellValue::Text(name.to_string()),
                CellValue::Text(ready.to_string()),
                CellValue::Text("letsencrypt-prod".to_string()),
                CellValue::Date(now + days * DAY),
            ],
            primary_cells: 4,
            created_at: None,
            deleting_at: None,
            severity,
            marks: Default::default(),
            labels: Vec::new(),
            owners: Vec::new(),
            volume: None,
            meters: Default::default(),
            deleted: false,
        });
    }
    view.table.unfiltered_count = 4;
    // The views the core announces for Certificates, and its counts.
    use kd_api::view::{ListView, ViewMarks};
    view.views = vec![ListView::NotReady, ListView::Expiring];
    view.table
        .view_counts
        .add(ViewMarks::of(&[ListView::NotReady, ListView::Expiring]));
    view.table
        .view_counts
        .add(ViewMarks::of(&[ListView::Expiring]));
    view.table.view_counts.add(ViewMarks::NONE);
    view.table.view_counts.add(ViewMarks::NONE);
    fixture.kind_view = std::sync::Arc::new(view);
    fixture
}

#[test]
fn the_certificates_table_counts_expiries_and_tones_the_certificates() {
    let ui = UiState {
        screen: certificates_screen(),
        ..UiState::default()
    };
    let html = render(cert_manager_fixture(), ui, "cert-manager");
    for text in [
        "<h1>Certificates</h1><span class=\"count\">4</span>",
        "<span class=\"n\">Pas prêts</span><span class=\"c\">1</span>",
        "<span class=\"n\">Expirent bientôt</span><span class=\"c\">2</span>",
        "dans 5d",
        "class=\"st crit\"",
        "class=\"st warn\"",
        "class=\"st ok\"",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    assert!(!html.contains("card kpis") && !html.contains(">Par émetteur<"));
    assert!(
        html.contains("class=\"nav kind grouped active\""),
        "the Certificates entry active"
    );
}

/// The table of the Certificates with these columns and rows instead of its own.
fn list_of(columns: &[(&str, ColumnType)], rows: &[(&str, &[CellValue])]) -> Fixture {
    let mut fixture = cert_manager_fixture();
    let view = std::sync::Arc::make_mut(&mut fixture.kind_view);
    let row = view.table.rows.first().expect("a row").clone();
    view.columns = columns
        .iter()
        .map(|(name, column_type)| ColumnDef {
            name: name.to_string(),
            column_type: *column_type,
            format: String::new(),
            priority: 0,
        })
        .collect();
    view.primary_columns = columns.len();
    view.table = TableSnapshot::empty(TableId::Resources);
    view.table.unfiltered_count = u32::try_from(rows.len()).expect("a few rows");
    for (name, cells) in rows {
        let mut row = row.clone();
        row.key.name = name.to_string();
        row.cells = cells.to_vec();
        row.primary_cells = u16::try_from(cells.len()).expect("a few cells");
        view.table.rows.push_back_mut(row);
    }
    fixture
}

fn certificates_ui() -> UiState {
    UiState {
        screen: certificates_screen(),
        ..UiState::default()
    }
}

fn cell(text: &str) -> CellValue {
    CellValue::Text(text.to_string())
}

/// The row of `name`, from its box to the menu at its end.
fn row_of<'h>(html: &'h str, name: &str) -> &'h str {
    let start = html
        .find(&format!("Sélectionner {name}"))
        .unwrap_or_else(|| panic!("no row {name}"));
    let end = html[start..].find("aria-haspopup=\"menu\"");
    &html[start..start + end.expect("the menu of the row")]
}

/// The strip over a list has the padlock of a refusal, the exclamation mark of a failure and
/// the clock of what was read once: the arrows are for what is being read.
#[test]
fn a_refused_list_has_the_icon_of_a_refusal() {
    let icon = |status: KindStatus, name: &str| {
        let html = render(first_list(status, 2), certificates_ui(), name);
        let strip = html.split("kind-banner\" role=\"status\">").nth(1);
        let strip = strip.expect("the strip of the list");
        strip[..strip.find("</svg>").expect("its icon")].to_string()
    };
    let lock = "<rect x=\"3.5\" y=\"7\"";
    assert!(icon(refused(), "strip-refused").contains(lock));
    let loading = icon(KindStatus::Ok, "strip-loading");
    assert!(!loading.contains(lock));
    let failed = KindStatus::Failed {
        code: kd_api::Code::DetailTooLarge,
    };
    for (status, name) in [
        (KindStatus::Offline, "strip-offline"),
        (failed, "strip-failed"),
    ] {
        let icon = icon(status, name);
        assert!(!icon.contains(lock), "{name}");
        assert_ne!(icon, loading, "{name}: nothing is being read");
    }
    // Offline the list is not read again: the button is dimmed, with the reason.
    for lost in [false, true] {
        let mut taken = first_list(KindStatus::Ok, 2);
        std::sync::Arc::make_mut(&mut taken.kind_view).mode = KindMode::Snapshot {
            taken_at: fixture::NOW,
            truncated: false,
        };
        taken.status.connection.unreachable = lost;
        let html = render(taken, certificates_ui(), "strip-snapshot");
        let end = html.find("Rafraîchir</button>").expect("the button");
        let button = &html[html[..end].rfind("<button").expect("its tag")..end];
        assert_eq!(button.contains("aria-disabled"), lost, "{button}");
        assert_eq!(button.contains("title=\"Hors ligne"), lost, "{button}");
        assert!(!html.contains(&loading), "a snapshot is not being read");
    }
}

/// The table of `list_of` for another kind: the one of `plural` in `group`.
fn list_of_kind(
    (group, plural): (&str, &str),
    columns: &[(&str, ColumnType)],
    rows: &[(&str, &[CellValue])],
) -> (Fixture, UiState) {
    let id = kd_api::ResourceId::of(group, plural);
    let mut fixture = list_of(columns, rows);
    let kinds = std::sync::Arc::make_mut(&mut fixture.kinds);
    let kind = kinds.kinds.first_mut().expect("a kind");
    (kind.id, kind.kind) = (id, Kind::Resource(id));
    (kind.group, kind.plural) = (group.to_string(), plural.to_string());
    std::sync::Arc::make_mut(&mut fixture.kind_view).kind = Some(id);
    let ui = UiState {
        screen: kd_ui_dioxus::state::Screen::Kind(id),
        ..UiState::default()
    };
    (fixture, ui)
}

/// The row `name` of a list of `kind` whose column `column` holds `text`, for a row this
/// severe.
fn status_row(kind: (&str, &str), column: &str, text: &str, severity: Severity) -> String {
    let columns = [("Name", ColumnType::String), (column, ColumnType::String)];
    let (mut fixture, ui) = list_of_kind(kind, &columns, &[("one", &[cell("one"), cell(text)])]);
    let view = std::sync::Arc::make_mut(&mut fixture.kind_view);
    let mut row = view.table.rows.first().expect("a row").clone();
    row.severity = severity;
    view.table.rows = std::iter::once(row).collect();
    let html = render(fixture, ui, &format!("list-status-{}-{text}", kind.1));
    row_of(&html, "one").to_string()
}

/// The status of a row has the colour of its dot, whatever the kind the word comes from.
#[test]
fn a_status_has_the_colour_of_its_row() {
    let rollouts = ("argoproj.io", "rollouts");
    let sets = ("argoproj.io", "applicationsets");
    let orders = ("acme.cert-manager.io", "orders");
    for (kind, column, text, severity, class) in [
        (sets, "Status", "Error", Severity::Failing, "st crit"),
        (sets, "Status", "Empty", Severity::Warning, "st warn"),
        (rollouts, "Phase", "Degraded", Severity::Failing, "st crit"),
        (orders, "State", "invalid", Severity::Failing, "st crit"),
        (
            ("", "nodes"),
            "Status",
            "NotReady",
            Severity::Failing,
            "st crit",
        ),
    ] {
        let row = status_row(kind, column, text, severity);
        let toned = format!("<span class=\"{class}\"><span>{text}</span></span>");
        assert!(row.contains(&toned), "{text} of {}", kind.1);
    }
    for (kind, column, text) in [
        (rollouts, "Phase", "Healthy"),
        (sets, "Status", "Up to date"),
    ] {
        let row = status_row(kind, column, text, Severity::Healthy);
        assert!(!row.contains("class=\"st "), "{text} of {}", kind.1);
    }
    // The colour of another word than the one the row fails by would be a guess.
    let columns = [
        ("Name", ColumnType::String),
        ("Ready", ColumnType::String),
        ("Status", ColumnType::String),
    ];
    let said = "secret not found";
    let rows: [(&str, &[CellValue]); 1] = [("one", &[cell("one"), cell("False"), cell(said)])];
    let html = render(
        list_of(&columns, &rows),
        certificates_ui(),
        "list-ready-status",
    );
    let row = row_of(&html, "one");
    assert!(row.contains(">False</span>") && row.contains("class=\"st crit\""));
    assert!(row.contains(&format!("title=\"{said}\"><span>{said}</span>")));
}

/// A sentence in the "Status" of a custom kind says nothing of its rows: it gives way, and the
/// names stay whole.
#[test]
fn a_long_status_of_a_custom_kind_leaves_the_name_its_room() {
    const SAID: &str = "waiting for the upstream registry to accept the credentials of the mirror";
    const NAME: &str = "payments-api-mirror-eu-west-3-primary";
    let columns = [
        ("Name", ColumnType::String),
        ("Status", ColumnType::String),
        ("Class", ColumnType::String),
    ];
    let cells = [cell(NAME), cell(SAID), cell("standard")];
    let mirrors = ("example.com", "mirrors");
    let (fixture, mut ui) = list_of_kind(mirrors, &columns, &[(NAME, &cells)]);
    let table = ui.table_mut(TableId::Resources);
    table.resized = true;
    table.viewport_width = 700.0;
    let html = render(fixture, ui, "list-long-status");
    assert!(html.contains(&format!(">{NAME}<")), "the name is whole");
    // The box, the namespace, the status, the class, then the menu.
    let widths = column_widths(&html);
    assert_eq!(widths.len(), 5, "no column left: {widths:?}");
    assert!(widths[2] < 300.0, "{widths:?}");
}

/// The commit an Application runs has the 12 characters it has on its page, and is whole in
/// the tooltip.
#[test]
fn a_commit_of_the_applications_is_cut_as_on_their_page() {
    const COMMIT: &str = "d9e5c9fde7821723ca7da4899e5032fd5837fcdc";
    let columns = [
        ("Name", ColumnType::String),
        ("Revision", ColumnType::String),
    ];
    let rows: [(&str, &[CellValue]); 2] = [
        ("git", &[cell("git"), cell(COMMIT)]),
        ("chart", &[cell("chart"), cell("1.42.0")]),
    ];
    let (fixture, ui) = list_of_kind(("argoproj.io", "applications"), &columns, &rows);
    let html = render(fixture, ui, "list-revisions");
    let shown =
        |whole: &str, text: &str| html.contains(&format!("title=\"{whole}\"><span>{text}</span>"));
    assert!(shown(COMMIT, "d9e5c9fde782"));
    assert!(shown("1.42.0", "1.42.0"));
}

/// The first list of the Certificates in `status`, `received` rows in.
fn first_list(status: KindStatus, received: usize) -> Fixture {
    let mut fixture = cert_manager_fixture();
    fixture.status.connection.context = Some("it's prod".to_string());
    let view = std::sync::Arc::make_mut(&mut fixture.kind_view);
    if received == 0 {
        view.table = TableSnapshot::empty(TableId::Resources);
    }
    view.mode = KindMode::Loading {
        received: u32::try_from(received).expect("a few rows"),
    };
    view.status = status;
    fixture
}

fn refused() -> KindStatus {
    KindStatus::Forbidden {
        verb: "list".to_string(),
    }
}

/// The head of a table.
const TABLE_HEAD: &str = "class=\"thead grid\"";

/// Nothing was read and nothing comes: no word of loading, no row on its way, no head over rows
/// that are not there, and no zero for what is not known.
#[test]
fn a_refused_list_does_not_say_that_it_is_loading() {
    let counted = "<h1>Certificates</h1><span class=\"count\">";
    let html = render(
        first_list(KindStatus::Ok, 0),
        certificates_ui(),
        "list-first",
    );
    assert!(html.contains("Chargement… 0 ligne<") && html.contains("class=\"ghosts"));
    assert!(
        html.contains(TABLE_HEAD),
        "a list on its way has its columns"
    );
    for (name, status) in [
        ("list-refused", refused()),
        ("list-offline", KindStatus::Offline),
    ] {
        let html = render(first_list(status, 0), certificates_ui(), name);
        assert!(
            html.contains("<span class=\"n\">Pas prêts</span>"),
            "{name}"
        );
        for wrong in [
            "Chargement…",
            "class=\"ghosts",
            counted,
            "<span class=\"c\">0</span>",
            "Aucun objet",
            TABLE_HEAD,
            "Sélectionner toutes les lignes affichées",
        ] {
            assert!(!html.contains(wrong), "{name}: {wrong}");
        }
    }
    // One namespace refused among those picked: what the others gave is there.
    let html = render(first_list(refused(), 4), certificates_ui(), "list-partly");
    assert!(html.contains(&format!("{counted}4</span>")));
    assert!(html.contains("Chargement… 4 lignes"));
    assert!(html.contains(TABLE_HEAD));
}

/// As the refusal of the Pods (L6): the command names the context, and can be taken away.
#[test]
fn the_command_of_a_refused_list_is_copied_and_names_the_context() {
    let command = |html: &str| -> String {
        let code = html.split("id=\"kd-kind-command\" class=\"mono selectable\">");
        let text = code.last().and_then(|rest| rest.split("</code>").next());
        text.unwrap_or_default().replace("&#39;", "'")
    };
    let html = render(
        first_list(refused(), 0),
        certificates_ui(),
        "list-refused-command",
    );
    assert_eq!(
        command(&html),
        r"kubectl auth can-i list certificates --all-namespaces --context='it'\''s prod'"
    );
    assert_eq!(count(&html, ">Copier la commande</button>"), 1);
    // The strip wraps: the command and its button go to the next line together.
    let together = html.split("<span class=\"can-i\">").nth(1);
    let together = together.and_then(|rest| rest.split("</span>").next());
    let together = together.expect("the command and its button");
    assert!(together.contains("id=\"kd-kind-command\""));
    assert!(together.contains(">Copier la commande</button>"));

    let mut picked = first_list(refused(), 0);
    let view = std::sync::Arc::make_mut(&mut picked.kind_view);
    view.namespace = NamespaceFilter::one("web");
    let html = render(picked, certificates_ui(), "list-refused-namespace");
    assert_eq!(
        command(&html),
        r"kubectl auth can-i list certificates --namespace web --context='it'\''s prod'"
    );
}

/// The first column of the Events is one word: the room goes to the message.
#[test]
fn the_message_of_an_event_has_the_room_its_type_does_not_need() {
    const MESSAGE: &str =
        "Error: couldn't find key password in Secret kd-it-app/api-keys, back-off";
    let event = |kind: &str| {
        [
            cell(kind),
            cell("ErrImageNeverPull"),
            cell("pod/payments-api-7d9f8b6c5-x2v4q"),
            cell(MESSAGE),
            CellValue::Integer(7),
            cell("5s"),
        ]
    };
    let columns = ["Type", "Reason", "Object", "Message", "Count", "Last Seen"];
    let columns = columns.map(|name| (name, ColumnType::String));
    let fixture = list_of(
        &columns,
        &[
            (
                "payments-api-7d9f8b6c5-x2v4q.18f4ec12bd9ed995",
                &event("Warning"),
            ),
            (
                "payments-api-7d9f8b6c5-x2v4q.18f4ec12c58ba6bc",
                &event("Normal"),
            ),
        ],
    );
    let mut ui = certificates_ui();
    let table = ui.table_mut(TableId::Resources);
    table.resized = true;
    table.viewport_width = 1_150.0;
    let html = render(fixture, ui, "events-columns");
    let widths = column_widths(&html);
    // The box, then the type, its namespace, its reason, the object, the message.
    let first = 1_150.0 - 2.0 * ROW_INSET - widths.iter().sum::<f64>();
    let message = widths[4];
    assert!(first < 100.0, "the type has {first} px");
    let others = widths.iter().enumerate().filter(|(index, _)| *index != 4);
    for (index, width) in others {
        assert!(
            *width < message,
            "{index}: {width} px, the message {message}"
        );
    }
}

/// The API server says "string" of columns that hold numbers: what they hold decides, for the
/// header and the cells alike.
#[test]
fn a_column_of_numbers_is_at_the_right_whatever_its_type() {
    let fixture = list_of(
        &[
            ("Name", ColumnType::String),
            ("Ready", ColumnType::String),
            ("Data", ColumnType::String),
            ("Mixed", ColumnType::String),
            ("Unset", ColumnType::String),
            ("Shares", ColumnType::String),
            ("Nothing", ColumnType::String),
        ],
        &[
            (
                "one",
                &[
                    cell("one"),
                    cell("1/1"),
                    CellValue::Integer(12),
                    CellValue::Integer(5),
                    CellValue::Empty,
                    cell("128"),
                    cell("<none>"),
                ],
            ),
            (
                "two",
                &[
                    cell("two"),
                    cell("0/1"),
                    CellValue::Empty,
                    cell("50%"),
                    CellValue::Empty,
                    cell("<none>"),
                    cell("<none>"),
                ],
            ),
        ],
    );
    let html = render(fixture, certificates_ui(), "list-numbers");
    for (name, numeric) in [
        ("Ready", false),
        ("Data", true),
        ("Mixed", false),
        ("Unset", false),
        ("Shares", true),
        ("Nothing", false),
    ] {
        assert_eq!(header_is_numeric(&html, name), numeric, "{name}");
    }
    assert!(html.contains("class=\"cell num\" role=\"gridcell\" title=\"12\""));
    assert!(html.contains("class=\"cell\" role=\"gridcell\" title=\"1/1\""));
    assert!(html.contains("class=\"cell\" role=\"gridcell\" title=\"5\""));

    // A port is a name: its column does not jump to the left once a row has two of them.
    let ports = [
        ("Ports", ColumnType::String, cell("80")),
        ("PORT(S)", ColumnType::String, cell("443")),
        ("Port", ColumnType::Integer, CellValue::Integer(8080)),
    ];
    for (name, column_type, port) in ports {
        let columns = [("Name", ColumnType::String), (name, column_type)];
        let rows: [(&str, &[CellValue]); 1] = [("one", &[cell("one"), port])];
        let html = render(list_of(&columns, &rows), certificates_ui(), "list-ports");
        assert!(!header_is_numeric(&html, name), "{name}");
        assert!(!html.contains("class=\"cell num"), "{name}");
    }

    // A name is a name, also when it is made of digits.
    let columns = [("Type", ColumnType::String), ("Object", ColumnType::String)];
    let rows: [(&str, &[CellValue]); 1] = [("one", &[cell("Normal"), cell("123")])];
    let mut fixture = list_of(&columns, &rows);
    std::sync::Arc::make_mut(&mut fixture.kind_view).columns[1].format = "name".to_string();
    let html = render(fixture, certificates_ui(), "list-name-digits");
    assert!(!header_is_numeric(&html, "Object"));
}

/// Whether the header `name` of the list is at the right, over numbers.
fn header_is_numeric(html: &str, name: &str) -> bool {
    let label = format!("<span class=\"label\" title=\"{name}\">");
    let (before, _) = html.split_once(&label).expect("the header");
    let class = before.rsplit("class=\"").next().unwrap_or_default();
    class.split('"').next().unwrap_or_default().contains("num")
}

/// The first row of a list does not move the headers: the numbers the API server calls text
/// are known before they come.
#[test]
fn the_headers_of_an_empty_list_are_where_its_rows_put_them() {
    let columns = [
        ("Name", ColumnType::String),
        ("Ready", ColumnType::String),
        ("Up-to-date", ColumnType::String),
        ("Available", ColumnType::String),
    ];
    let rows: [(&str, &[CellValue]); 1] =
        [("one", &[cell("one"), cell("1/1"), cell("1"), cell("1")])];
    let deployments = ("apps", "deployments");
    let (full, ui) = list_of_kind(deployments, &columns, &rows);
    let (empty, _) = list_of_kind(deployments, &columns, &[]);
    let (mut hidden, _) = list_of_kind(deployments, &columns, &[]);
    let view = std::sync::Arc::make_mut(&mut hidden.kind_view);
    view.table.filter = "zzzz".to_string();
    view.table.unfiltered_count = 4;
    for (name, fixture) in [("full", full), ("empty", empty), ("hidden", hidden)] {
        let html = render(fixture, ui.clone(), &format!("list-headers-{name}"));
        for (header, numeric) in [("Ready", false), ("Up-to-date", true), ("Available", true)] {
            assert_eq!(
                header_is_numeric(&html, header),
                numeric,
                "{name}: {header}"
            );
        }
    }
}

/// An age that gets one letter longer moves no column.
#[test]
fn the_columns_stay_while_the_ages_grow() {
    let ages = [94_000, 128_000, 133_000, 7 * 3_600_000 + 59 * 60_000];
    let kinds = ages.map(|age| {
        let columns = [
            ("Name", ColumnType::String),
            ("Data", ColumnType::Integer),
            ("Age", ColumnType::Date),
        ];
        let at = CellValue::Date(fixture::NOW - age);
        let rows: [(&str, &[CellValue]); 1] = [("one", &[cell("one"), CellValue::Integer(3), at])];
        column_widths(&render(
            list_of(&columns, &rows),
            certificates_ui(),
            "list-ages",
        ))
    });
    let pods = ages.map(|age| {
        let mut fixture = fixture::screen_two();
        let mut pods = TableSnapshot::clone(&fixture.pods);
        let mut pod = pods.rows.first().expect("a Pod").clone();
        pod.created_at = fixture::NOW - age;
        pods.rows = std::iter::once(pod).collect();
        fixture.pods = pods.into();
        column_widths(&render(fixture, UiState::default(), "pods-ages"))
    });
    for widths in [kinds, pods] {
        for (width, age) in widths.iter().zip(ages) {
            assert_eq!(width, &widths[0], "{age}");
        }
    }
}

/// A list says that a namespace, a view or a filter hides its rows when it has some; without
/// any, there is no such object.
#[test]
fn a_list_that_holds_nothing_does_not_blame_what_is_picked() {
    let page = |held: u32, scoped: bool, name: &str| {
        let mut fixture = list_of(&[("Name", ColumnType::String)], &[]);
        let view = std::sync::Arc::make_mut(&mut fixture.kind_view);
        view.namespace = NamespaceFilter::one("web");
        view.table.unfiltered_count = held;
        if scoped {
            view.scope = NamespaceFilter::one("web");
        }
        render(fixture, certificates_ui(), name)
    };
    let nowhere = page(0, false, "list-none-held");
    assert!(nowhere.contains("<p class=\"empty-title\">Aucun objet</p>"));
    assert!(!nowhere.contains("Effacer le filtre</button>"));
    // Rows in another namespace, or the other namespaces not read at all.
    for html in [
        page(3, false, "list-elsewhere"),
        page(0, true, "list-one-namespace-read"),
    ] {
        assert!(html.contains("Rien dans le namespace web"));
        assert!(html.contains(">Effacer le filtre</button>"));
    }
    let mut fixture = fixture::screen_two();
    let mut pods = TableSnapshot::empty(TableId::Pods);
    pods.namespace = NamespaceFilter::one("web");
    fixture.pods = pods.into();
    fixture.status.phase = HostPhase::Live;
    fixture.status.lists.clear();
    let html = render(fixture, UiState::default(), "pods-none-held");
    assert!(
        html.contains("<p class=\"empty-title\">Aucun Pod"),
        "no Pod"
    );
    assert!(!html.contains("Effacer le filtre</button>"));
}

/// The tone of a date that comes close does not move it out of its column.
#[test]
fn every_expiry_of_the_certificates_is_on_the_same_side() {
    let html = render(cert_manager_fixture(), certificates_ui(), "cert-expires");
    for (name, text, toned) in [
        ("shop-tls", "dans 5d", true),
        ("www-tls", "dans 70d", false),
    ] {
        let row = row_of(&html, name);
        let before = row.split(&format!("title=\"{text}\"")).next();
        let class = before.and_then(|before| before.rsplit("class=\"").next());
        assert!(
            class.is_some_and(|class| class.starts_with("cell num")),
            "{name}"
        );
        assert_eq!(row.contains("class=\"st crit\""), toned, "{name}");
    }
}

/// The sort by a column of the server has the words of the other lists.
#[test]
fn a_sort_by_a_column_of_the_server_says_that_it_is_a_sort() {
    let mut fixture = cert_manager_fixture();
    let view = std::sync::Arc::make_mut(&mut fixture.kind_view);
    view.table.sort = SortSpec {
        column: SortColumn::Cell(2),
        direction: SortDirection::Ascending,
    };
    let html = render(fixture, certificates_ui(), "list-sorted");
    let label = format!("Tri{NBSP}: Issuer ↑");
    assert!(html.contains(&format!(">{label}<")));
    assert!(html.contains(&format!("title=\"{label}\"")));
}

/// The API server sends the columns as the CRD declares them: two may have one name (the name
/// of a report and the one of what it is about), or the name of the column of the app.
#[test]
fn columns_with_one_name_each_have_their_header() {
    let mut fixture = cert_manager_fixture();
    let view = std::sync::Arc::make_mut(&mut fixture.kind_view);
    view.columns[1].name = "Namespace".to_string();
    view.columns[2].name = "Name".to_string();
    let ui = UiState {
        screen: certificates_screen(),
        ..UiState::default()
    };
    // `render` draws the page twice: Dioxus refuses a list with one key twice.
    let html = render(fixture, ui, "columns-one-name");
    for (name, headers) in [("Name", 2), ("Namespace", 2)] {
        let label = format!("<span class=\"label\" title=\"{name}\">");
        assert_eq!(count(&html, &label), headers, "{name}");
    }
}

#[test]
fn the_why_tab_of_a_certificate_draws_its_issuance_chain() {
    use kd_api::Freshness;
    use kd_api::detail::{
        DetailHeader, DetailPresence, DetailStatus, DetailSummary, DetailTab, DetailView,
        EventsRead, MetadataView,
    };
    use kd_api::resources::cert_manager::{
        self, ChainRead, ChallengeStep, IssuanceChain, OrderStep, RequestStep, fields,
    };
    use kd_api::resources::{ResourceSummary, SummaryField};
    let mut fixture = cert_manager_fixture();
    let now = fixture.now;
    let key = ObjectKey::namespaced(
        Kind::Resource(cert_manager::certificates()),
        "web",
        "shop-tls",
    );
    let step =
        |id: kd_api::ResourceId, name: &str| ObjectKey::namespaced(Kind::Resource(id), "web", name);
    let chain = IssuanceChain {
        requests_read: ChainRead::Listed,
        request: Some(RequestStep {
            key: step(cert_manager::certificate_requests(), "shop-tls-4"),
            severity: Severity::Warning,
            created_at: Some(now - 52 * 60_000),
            approved: Some("True".to_string()),
            denied: None,
            ready: Some("False".to_string()),
            message: Some("Failed to wait for order resource to become ready".to_string()),
        }),
        older_requests: 1,
        orders_read: ChainRead::Listed,
        order: Some(OrderStep {
            key: step(cert_manager::orders(), "shop-tls-4-2771503842"),
            severity: Severity::Failing,
            created_at: Some(now - 52 * 60_000),
            state: Some("invalid".to_string()),
            reason: None,
        }),
        challenges_read: ChainRead::Listed,
        challenges: vec![ChallengeStep {
            key: step(cert_manager::challenges(), "shop-tls-4-2771503842-1"),
            severity: Severity::Failing,
            domain: Some("shop.example.com".to_string()),
            state: Some("invalid".to_string()),
            reason: Some("Invalid response <script>alert(1)</script>: 404".to_string()),
        }],
        more_challenges: 0,
    };
    let summary = |issuance: Option<IssuanceChain>| {
        DetailSummary::Resource(ResourceSummary {
            kind_name: "Certificate".to_string(),
            api_version: "cert-manager.io/v1".to_string(),
            severity: Severity::Healthy,
            conditions: Vec::new(),
            fields: vec![
                SummaryField {
                    label: fields::READY.to_string(),
                    value: "True (Ready)".to_string(),
                },
                SummaryField {
                    label: fields::SECRET.to_string(),
                    value: "shop-tls".to_string(),
                },
            ],
            relations: Vec::new(),
            ports: Vec::new(),
            metadata_only: false,
            issuance: issuance.map(Box::new),
            pods: None,
            release: None,
            application: None,
            rollout: None,
            application_set: None,
        })
    };
    let detail = |issuance| DetailView {
        key: key.clone(),
        presence: DetailPresence::Present,
        header: DetailHeader {
            kind: key.kind,
            namespace: key.namespace.clone(),
            name: key.name.clone(),
            status: DetailStatus::None,
            freshness: Freshness::Live,
        },
        metadata: MetadataView::default(),
        summary: summary(issuance),
        events: Vec::new(),
        events_read: EventsRead::Done,
        tabs: vec![DetailTab::Overview],
        computed_at: now,
    };
    // The Why tab of the detail of the Certificate: the shared "Why?", read from its
    // summary and its issuance chain.
    let mut ui = fixture::detail_ui(key.clone(), DetailTab::Why);
    ui.screen = certificates_screen();
    fixture.data.detail = Some(Box::new(detail(Some(chain.clone()))));
    let html = render(fixture, ui.clone(), "cert-manager-chain");
    for text in [
        "class=\"why-title\"",
        "<span>Le défi ACME de </span><code>shop.example.com</code><span> échoue</span>",
        ">CertificateRequest<",
        ">web/shop-tls-4<",
        ">Pas prêt<",
        ">Approuvée · il y a 52m · 1 demande plus ancienne<",
        ">commande ACME<",
        ">défi de validation<",
        ">demande<",
        ">web/shop-tls-4-2771503842-1<",
        ">Prouve le contrôle de shop.example.com<",
        ">invalid<",
        "class=\"node reveal crit cause\"",
        "&#60;script&#62;",
        "<dt>Cause racine</dt><dd class=\"mono\">Challenge web/shop-tls-4-2771503842-1</dd>",
        ">Ouvrir le Challenge<",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    assert!(!html.contains("<script>alert"), "reasons are escaped");
    assert_eq!(
        html.matches("class=\"node reveal crit cause").count(),
        1,
        "one cause: the deepest failing step"
    );
    // The raw box on the cause only; the message of the request in its tooltip.
    assert_eq!(html.matches("class=\"raw").count(), 1);
    assert!(html.contains(
        "class=\"tip node-tip below\" role=\"tooltip\"><b>Pas prêt</b><span>Failed to wait for order resource to become ready</span>"
    ));
    // The cause first, the Certificate (the start) last.
    let cause = html.find(">web/shop-tls-4-2771503842-1<").unwrap();
    let start = html.find(">web/shop-tls<").unwrap();
    assert!(cause < start);
    // The same tab in German (its labels the longest of the five languages).
    let mut german = cert_manager_fixture();
    german.data.detail = Some(Box::new(detail(Some(chain.clone()))));
    let catalog = Catalog::french_utc().with_locale(kd_catalog::Locale::De);
    let html = render_in(german, ui.clone(), "cert-manager-chain-de", catalog);
    assert!(html.contains("class=\"app\" lang=\"de\""));
    assert!(html.contains("<dt>Grundursache</dt>"));
    // Still reading the tables, and a refused list.
    let mut fixture = cert_manager_fixture();
    let loading = IssuanceChain {
        requests_read: ChainRead::Loading,
        request: None,
        older_requests: 0,
        orders_read: ChainRead::Loading,
        order: None,
        challenges_read: ChainRead::Loading,
        challenges: Vec::new(),
        more_challenges: 0,
    };
    fixture.data.detail = Some(Box::new(detail(Some(loading))));
    let html = render(fixture, ui.clone(), "cert-manager-chain-loading");
    assert!(html.contains("Lecture des CertificateRequests, Orders et Challenges"));
    let mut fixture = cert_manager_fixture();
    let refused = IssuanceChain {
        requests_read: ChainRead::Forbidden {
            verb: "list".to_string(),
            resource: "certificaterequests.cert-manager.io".to_string(),
        },
        ..chain
    };
    let refused = IssuanceChain {
        request: None,
        order: None,
        challenges: Vec::new(),
        ..refused
    };
    fixture.data.detail = Some(Box::new(detail(Some(refused))));
    let html = render(fixture, ui, "cert-manager-chain-refused");
    assert!(html.contains("Vue limitée"), "the refusal is said");
    assert!(
        html.contains("kubectl auth can-i list certificaterequests.cert-manager.io -n web"),
        "with the command to check"
    );
}

/// A fixture and the UI state that shows it.
type Page = (Fixture, UiState);

/// The detail of the degraded Application `payments-api` on its Why tab.
fn argo_why_detail() -> Page {
    use kd_api::detail::DetailTab;
    let key = fixture::argo_app("payments-api");
    let detail = fixture::resource_detail(key.clone(), fixture::argo_degraded_fields(), None);
    (
        fixture::detail_fixture(detail),
        fixture::detail_ui(key, DetailTab::Why),
    )
}

/// The detail of the failing Certificate `shop-tls` on its Why tab.
fn cert_why_detail() -> Page {
    use kd_api::detail::DetailTab;
    let key = fixture::certificate("shop-tls");
    let detail = fixture::resource_detail(
        key.clone(),
        fixture::certificate_failing_fields(),
        Some(fixture::failing_issuance(fixture::NOW)),
    );
    (
        fixture::detail_fixture(detail),
        fixture::detail_ui(key, DetailTab::Why),
    )
}

#[test]
fn the_why_tab_pages_in_each_language() {
    use kd_catalog::Locale;
    let pages = [
        ("detail-why-argo", argo_why_detail(), Locale::Fr),
        ("detail-why-cert", cert_why_detail(), Locale::Fr),
        ("detail-why-cert-en", cert_why_detail(), Locale::En),
        ("detail-why-argo-de", argo_why_detail(), Locale::De),
        ("detail-why-cert-de", cert_why_detail(), Locale::De),
        ("detail-why-argo-es", argo_why_detail(), Locale::Es),
    ];
    for (name, (fixture, ui), locale) in pages {
        let catalog = Catalog::french_utc().with_locale(locale);
        let html = render_in(fixture, ui, name, catalog);
        // The language the label column of the stylesheet reads (`.app:lang(..)`).
        assert!(
            html.contains(&format!("class=\"app\" lang=\"{}\"", locale.code())),
            "{name}"
        );
        // One scroller, the header and the facts blocks in it, then the actions row
        // after it (outside the fade).
        assert_eq!(count(&html, "class=\"why-scroll wide\""), 1, "{name}");
        let scroller = html
            .find("class=\"why-scroll wide\"")
            .expect("the scroller");
        let actions = html.find("class=\"why-actions\"").expect("the actions row");
        let blocks: Vec<usize> = html
            .match_indices("class=\"why-kv\"")
            .map(|(at, _)| at)
            .collect();
        assert_eq!(blocks.len(), 2, "{name}: the header and the facts");
        assert!(
            blocks.iter().all(|at| scroller < *at && *at < actions),
            "{name}"
        );
        assert!(html.contains("class=\"why-sec facts\""), "{name}");
    }
}

#[test]
fn the_external_secrets_screen_renders_its_table() {
    let ui = UiState {
        screen: kd_ui_dioxus::state::Screen::ExternalSecrets,
        ..UiState::default()
    };
    let mut fixture = fixture::screen_two();
    fixture::serve_external_secrets(&mut fixture);
    let html = render(fixture, ui, "external-secrets");
    for text in [
        ">External Secrets<",
        "<h1>External Secrets</h1><span class=\"count\">64</span>",
        "title=\"Store\">Store<",
        "title=\"Dernière réussite\">Dernière réussite<",
        ">db-creds<",
        ">aws-sm-checkout<",
        ">En échec<",
        ">Synchronisé<",
        ">10m<",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    assert!(
        html.contains("class=\"nav kind grouped active\""),
        "its entry, its group open"
    );
}

// ------------------------------------------------------------------ ESO view, screens 3 + 4

/// The UI state of the S1 chain: the Pods list with the drawer of the start Pod on its
/// Why tab.
fn s1_pod_ui() -> UiState {
    fixture::pod_chain_ui(&fixture::s1_pod_chain().start)
}

/// The ESO fixture with another chain.
fn eso_with_chain(chain: kd_api::chain::ChainDocument) -> Fixture {
    let mut fixture = fixture::eso_view();
    fixture.data.chain = Some(Box::new(chain));
    fixture
}

#[test]
fn the_four_screens_render() {
    // Screen 1 (the picker, the whole main panel), screen 2 (Pods table), screens 3 + 4
    // (the detail of the failing ExternalSecret on its Why tab, in the place of its list).
    let fixture = fixture::screen_two();
    let ui = picker_open(&fixture);
    let screen_one = render(fixture, ui, "four-1");
    assert!(screen_one.contains("class=\"welcome\""));
    let screen_two = render(fixture::screen_two(), UiState::default(), "four-2");
    assert!(screen_two.contains(fixture::SELECTED_POD));
    let eso = render(fixture::eso_view(), fixture::eso_ui(), "eso");
    for part in [
        "<h1>External Secrets</h1>",
        "drawer on-slab",
        "chain inline",
    ] {
        assert!(eso.contains(part), "{part} missing from the ESO view");
    }
}

#[test]
fn the_eso_view_follows_the_mockup_order() {
    // The main bar (title, count, saved views), the filter row, then the table. No KPI
    // tiles, no chart band, no key-hint strip, no count repeated in the filter row.
    let mut ui = fixture::eso_ui();
    ui.detail = None;
    let html = render(fixture::eso_view(), ui, "eso-order");
    let order = [
        ">External Secrets</h1>",
        "class=\"vtabs\"",
        ">Tous<",
        ">En échec<",
        ">En retard<",
        "class=\"fbar\"",
        "class=\"table\"",
    ];
    let mut last = 0;
    for part in order {
        let at = html[last..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} missing or out of order"));
        last += at;
    }
    assert!(html.contains("class=\"cols\""));
    for gone in [
        "card kpis",
        "class=\"band",
        "class=\"hints\"",
        "class=\"count\">503",
    ] {
        assert!(!html.contains(gone), "{gone} is gone from the list");
    }
    // No script anywhere, no chart library.
    assert!(!html.contains("<script"));
}

#[test]
fn the_eso_chain_panel_follows_ds2() {
    let html = render(fixture::eso_view(), fixture::eso_ui(), "eso-chain");
    for text in [
        // The Why tab of the drawer, named by the catalog: the shared "Why?", its
        // header (the eyebrow, the cause as its headline, the root cause), its trace.
        "aria-label=\"Détail\"",
        "class=\"why-title\"",
        "<span class=\"sev crit\" aria-hidden=\"true\"></span><span>Critique · depuis 18:31</span>",
        "<dt>Cause racine</dt><dd class=\"mono\">SecretStore checkout/aws-sm-checkout</dd>",
        // The state of a node, capitalized as the states of the other adapters.
        ">Store en erreur<",
        "class=\"live on\"",
        ">live · 21:47<",
        ">Cause racine<",
        "class=\"tag start\">Départ<",
        ">lit depuis le store<",
        &format!(">Le store est en erreur{NBSP}: ESO ne peut plus lire le provider<"),
        ">checkout/aws-sm-checkout<",
        fixture::STORE_MESSAGE,
        ">ValidationFailed · 18:31<",
        ">SecretSyncedError · 18:31<",
        ">Ouvrir le SecretStore<",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    // Out of scope: no fixes, no toast.
    assert_out_of_scope_actions_absent(&html);
    assert_copy_offered(&html);
    // The cause first, the start last.
    let cause = html.find(">checkout/aws-sm-checkout<").unwrap();
    let start = html.find("class=\"tag start\">Départ<").unwrap();
    assert!(cause < start);
    // One live indicator for the panel (the main bar has its own), no freshness badge
    // on live nodes.
    assert_eq!(count(chain_panel(&html), ">live · "), 1);
    assert!(!html.contains("class=\"badge\""));
    // The reveal plays with a 60 ms stagger from the token.
    assert!(html.contains("animation-delay:calc(var(--dur-chain-stagger) * 0)"));
    assert!(html.contains("animation-delay:calc(var(--dur-chain-stagger) * 2)"));
}

/// The chain panel draws none of the actions kept out of scope: the proposed fixes
/// and their `kubectl auth can-i` text. ("Terminal" on a Pod node is exec: drawn,
/// disabled while the identity is not confirmed.)
fn assert_out_of_scope_actions_absent(html: &str) {
    for text in [
        "Correctifs proposés",
        "auth can-i",
        "class=\"toast on-slab\"",
    ] {
        assert!(!html.contains(text), "{text} is out of scope");
    }
}

/// "Copier la chaîne y" is drawn, enabled, not yet copied, with the "⋯" menu that holds
/// "Copier en JSON" in the actions row. The off-screen elements the webview copies from
/// are drawn only where it copies (not on macOS, where the text goes to the pasteboard
/// from Rust).
fn assert_copy_offered(html: &str) {
    let label = html
        .find(">Copier la chaîne<")
        .expect("Copier la chaîne on the chain");
    let button = &html[html[..label].rfind("<button").unwrap()..];
    let button = &button[..button.find("</button>").unwrap()];
    assert!(!button.contains("disabled"), "{button}");
    assert!(button.contains("<span class=\"kbd\">y</span>"), "{button}");
    let actions = html.find("class=\"why-actions\"").expect("the actions row");
    assert!(actions < label, "Copier la chaîne is in the actions row");
    assert!(
        html[actions..].contains("aria-haspopup=\"menu\""),
        "the ⋯ menu"
    );
    assert!(!html.contains(">Copié dans le presse-papiers<"));
    assert_eq!(
        html.contains("id=\"chain-copy-markdown\""),
        kd_ui_dioxus::clipboard::COPIES_IN_WEBVIEW
    );
}

#[test]
fn the_s1_pod_chain_matches_the_reference_frame() {
    let mut fixture = fixture::screen_two();
    fixture.data.chain = Some(Box::new(fixture::s1_pod_chain()));
    let html = render(fixture, s1_pod_ui(), "chain-s1");
    for text in [
        "class=\"why-title\"",
        "<span>Critique · depuis ",
        "<dt>Cause racine</dt><dd class=\"mono\">SecretStore checkout/aws-sm-checkout</dd>",
        "<dt>Concernés</dt><dd>5 objets · 3 Pods · 3 CreateContainerConfigError</dd>",
        ">Cause racine<",
        ">écrit<",
        ">lit la clé password via secretKeyRef<",
        ">3 Pods · 3 CreateContainerConfigError<",
        "aria-expanded=\"false\"",
        ">Autres pistes (1)<",
        ">Secret de registre en cause<",
        &fixture::S1_KUBELET_MESSAGE.replace('\'', "&#39;"),
        ">CreateContainerConfigError<",
        ">Ouvrir le SecretStore<",
    ] {
        assert!(html.contains(text), "{text} missing");
    }
    assert_out_of_scope_actions_absent(&html);
    assert_copy_offered(&html);
    // "Copier la chaîne" comes right after "Ouvrir", then the "⋯" menu; folded, the menu
    // draws none of its items ("Ouvrir un shell" is in it: `the_more_menu_of_the_why`).
    let open = html.find(">Ouvrir le SecretStore<").unwrap();
    let copy = html.find(">Copier la chaîne<").unwrap();
    assert!(open < copy);
    assert!(html[copy..].contains("aria-haspopup=\"menu\""));
    assert!(!html.contains(">Ouvrir un shell"));
    // Four steps from left to right, numbered. Arrows: left, right, left (from the
    // referencing object to the referenced one).
    let trace = &html[html.find("class=\"trace across s4\"").expect("four steps")..];
    for number in 1..=4 {
        assert_eq!(
            count(trace, &format!("aria-hidden=\"true\">{number}</span>")),
            1
        );
    }
    assert_eq!(count(trace, "M12.5 8h-9"), 2);
    assert_eq!(count(trace, "M3.5 8h9"), 1);
    // The group is folded: only the start Pod is drawn.
    assert!(!html.contains("checkout-api-7f9c4d-m4q7r</div>"));
    // The start node holds the keyboard focus ring.
    let selected = html.find(" start sel").unwrap();
    assert!(html[selected..].contains("class=\"tag start\">Départ · +2 Pods<"));
}

#[test]
fn the_more_menu_of_the_why_holds_json_and_the_shell() {
    // A chain from a Pod: "Copier en JSON" and "Ouvrir un shell s", the shell protected
    // and disabled with its reason while the identity is not confirmed (tooltip,
    // accessible description). The fixtures are connected with a confirmed identity:
    // this one says it is not.
    let mut fixture = fixture::screen_two();
    fixture.status.connection.identity = kd_api::connection::IdentityStatus::Unconfirmed;
    fixture.data.chain = Some(Box::new(fixture::s1_pod_chain()));
    let mut ui = s1_pod_ui();
    if let Some(detail) = ui.detail.as_mut() {
        detail.why_menu = true;
    }
    let html = render(fixture, ui, "chain-s1-menu");
    let menu = html
        .find("class=\"pmenu on-slab\" role=\"menu\"")
        .expect("the menu");
    let menu = &html[menu..];
    assert!(menu.contains(">Copier en JSON</button>"));
    let shell = menu.find(">Ouvrir un shell").expect("the shell entry");
    let button = &menu[menu[..shell].rfind("<button").unwrap()..shell];
    assert!(button.contains("role=\"menuitem\""), "{button}");
    assert!(button.contains("disabled"), "{button}");
    assert!(
        button.contains("aria-describedby=\"why-exec-reason\""),
        "{button}"
    );
    assert!(menu.contains("<span class=\"kbd\">s</span>"));
    assert!(html.contains("aria-expanded=\"true\""));
    // A chain from an ExternalSecret has no Pod to open a shell in.
    let mut ui = fixture::eso_ui();
    if let Some(detail) = ui.detail.as_mut() {
        detail.why_menu = true;
    }
    let html = render(fixture::eso_view(), ui, "eso-chain-menu");
    assert!(html.contains(">Copier en JSON</button>"));
    assert!(!html.contains(">Ouvrir un shell"));
}

#[test]
fn a_copied_chain_says_so_under_its_buttons() {
    let mut fixture = fixture::screen_two();
    fixture.data.chain = Some(Box::new(fixture::s1_pod_chain()));
    let mut ui = s1_pod_ui();
    if let Some(detail) = ui.detail.as_mut() {
        detail.copied = true;
    }
    let html = render(fixture, ui, "chain-s1-copied");
    let note = html
        .find("<span class=\"copied\" role=\"status\">Copié dans le presse-papiers</span>")
        .expect("the copied note");
    let row = html.find("class=\"why-actions\"").unwrap();
    let copy = html.find(">Copier la chaîne<").unwrap();
    assert!(row < copy && copy < note);
}

#[test]
fn an_expanded_group_and_the_other_leads_open() {
    let mut fixture = fixture::screen_two();
    fixture.data.chain = Some(Box::new(fixture::s1_pod_chain()));
    let mut ui = s1_pod_ui();
    ui.chain.expanded_groups.insert(0);
    ui.chain.other_leads_open = true;
    let html = render(fixture, ui, "chain-s1-open");
    assert!(html.contains(">checkout/checkout-api-7f9c4d-m4q7r<"));
    assert!(html.contains(">checkout/checkout-api-7f9c4d-z9p2l<"));
    assert_eq!(count(&html, "node reveal crit link member"), 2);
    assert!(
        html.contains("node reveal crit start sel member"),
        "the start Pod, last"
    );
    assert!(html.contains("class=\"others open\""));
    // Kind in the UI font, ns/name in mono.
    assert!(html.contains(">Secret</span><span class=\"mono\">checkout/regcred<"));
}

#[test]
fn a_detail_takes_the_place_of_the_list_and_gives_it_back() {
    let mut ui = fixture::eso_ui();
    let html = render(fixture::eso_view(), ui.clone(), "eso-drawer");
    assert!(html.contains("<aside class=\"drawer on-slab\""));
    assert!(html.contains("class=\"chain inline\""));
    assert!(!html.contains("class=\"table") && !html.contains("class=\"fbar"));
    // Its arrow goes back, named by the catalog.
    assert!(html.contains("aria-label=\"Retour\""));
    ui.detail = None;
    let html = render(fixture::eso_view(), ui, "eso-drawer-closed");
    assert!(!html.contains("class=\"drawer"));
    assert!(!html.contains("class=\"chain"));
    assert!(html.contains("class=\"table") && html.contains("class=\"fbar"));
}

#[test]
fn the_why_tab_states() {
    // Not asked for yet: the tab offers to ask, nothing to copy.
    let mut ui = fixture::eso_ui();
    ui.chain.start = None;
    let html = render(fixture::eso_view(), ui, "chain-empty");
    assert!(html.contains("class=\"why-ask\""));
    assert!(html.contains(">Voir la chaîne<"));
    assert!(!html.contains(">Copier la chaîne<"), "nothing to copy");

    // Asked for, not arrived (the received chain is for another object).
    let other = ObjectKey::namespaced(Kind::ExternalSecret, "web", "other");
    let ui = UiState {
        screen: kd_ui_dioxus::state::Screen::ExternalSecrets,
        ..fixture::pod_chain_ui(&other)
    };
    let html = render(fixture::eso_view(), ui, "chain-computing");
    assert!(html.contains(">Calcul de la chaîne…<"));
    assert!(!html.contains(">Cause racine<"));
    assert!(!html.contains(">Copier la chaîne<"), "nothing to copy yet");

    // Healthy.
    let healthy = fixture::healthy_external_secret_chain();
    let ui = UiState {
        screen: kd_ui_dioxus::state::Screen::ExternalSecrets,
        ..fixture::pod_chain_ui(&healthy.start)
    };
    let html = render(eso_with_chain(healthy), ui, "chain-healthy");
    assert!(html.contains(">Aucune anomalie dans les objets suivis<"));
    assert!(!html.contains(">Cause racine<"));
    assert!(html.contains("class=\"tag start\">Départ<"));

    // Start deleted: the last chain stays readable, greyed.
    let mut deleted = fixture::s1_external_secret_chain();
    deleted.outcome = kd_api::chain::ChainOutcome::StartDeleted {
        at: fixture::ESO_NOW - 60_000,
    };
    let html = render(eso_with_chain(deleted), fixture::eso_ui(), "chain-deleted");
    assert!(html.contains(">db-creds supprimé à 21:46<"));
    assert!(html.contains("class=\"trace deleted across s2\""));
    // The greyed chain can still be copied (on the whole panel).
    assert_copy_offered(&html);

    // The conclusion changed while the panel was open; cached inputs.
    let mut updated = fixture::s1_external_secret_chain();
    updated.label.all_live = false;
    updated.label.based_on = Some(fixture::CACHE_AT);
    updated.label.conclusion_updated_at = Some(fixture::ESO_NOW - 120_000);
    updated.nodes[0].freshness = kd_api::Freshness::Cache {
        at: fixture::CACHE_AT,
    };
    let html = render(eso_with_chain(updated), fixture::eso_ui(), "chain-updated");
    assert!(html.contains(">Conclusion mise à jour à 21:45<"));
    assert!(html.contains(">d&#39;après l&#39;état de 18:31<"));
    assert!(html.contains(">cache 18:31<"), "badge on the non-live node");
    assert!(!chain_panel(&html).contains(">live · "));
}

#[test]
fn forbidden_links_are_probable_leads() {
    let mut chain = fixture::s1_external_secret_chain();
    chain.tracks[0].certainty = kd_api::chain::Certainty::Probable;
    chain.tracks[0].rule = kd_api::Code::RuleLinkForbidden;
    let store = &mut chain.nodes[0];
    store.certainty = kd_api::chain::Certainty::Probable;
    store.reason = kd_api::Code::ReasonObjectForbidden;
    store.rule = Some(kd_api::Code::RuleLinkForbidden);
    store.freshness = kd_api::Freshness::Forbidden {
        at: fixture::CACHE_AT,
    };
    let html = render(eso_with_chain(chain), fixture::eso_ui(), "chain-403");
    // A probable cause says so, in its tag and in the header.
    assert!(html.contains("class=\"tag prob\">Cause probable<"));
    assert!(html.contains("<dt>Cause probable</dt>"));
    assert!(!html.contains(">Cause racine<"));
    assert!(html.contains(">non lisible (403)<"));
    assert!(html.contains("<span class=\"sev warn\""));
    assert!(html.contains("<span>À surveiller"));
    assert!(html.contains("node reveal prob cause"));
}

#[test]
fn hostile_chain_and_external_secret_text_is_escaped() {
    let corpus = [
        "<img src=x onerror=alert(1)>",
        "</script><script>alert(1)</script>",
        "\"><svg onload=alert(1)>",
        "x\u{202E}gnp.exe",
    ];
    let mut chain = fixture::s1_pod_chain();
    for (node, text) in chain.nodes.iter_mut().zip(corpus.iter().cycle()) {
        node.raw_message = Some((*text).to_string());
        node.object.name = format!("{text}-name");
        node.params.insert("key".to_string(), (*text).to_string());
    }
    chain.groups[0].counts[0].status = corpus[0].to_string();
    // An owner kind comes from the cluster too (ownerReferences): a bidi override and
    // a C1 control (CSI) must not reach the page. Node 1 is on the main track, node 6
    // on the other lead.
    let hostile_kind = "Rollout\u{202E}\u{9B}31m";
    for index in [1, 6] {
        chain.nodes[index].object.kind = Kind::Owner;
        chain.nodes[index].owner_kind = Some(hostile_kind.to_string());
    }
    chain.start = chain.nodes[3].object.clone();
    let mut fixture = fixture::eso_view();
    let mut table = fixture::eso_external_secrets();
    for text in corpus {
        let mut row = table.rows.get(0).unwrap().clone();
        row.key.name = text.to_string();
        row.store.name = text.to_string();
        table.rows.push_back_mut(row);
    }
    fixture.external_secrets = table.into();
    fixture.data.chain = Some(Box::new(chain.clone()));
    // The drawer of the start on its Why tab.
    let mut ui = UiState {
        screen: kd_ui_dioxus::state::Screen::ExternalSecrets,
        ..fixture::pod_chain_ui(&chain.start)
    };
    ui.chain.expanded_groups.insert(0);
    ui.chain.other_leads_open = true;
    let html = render(fixture, ui, "chain-injection");
    for tag in ["<img", "<script", "</script", "<svg onload"] {
        assert!(!html.contains(tag), "{tag} reached the page");
    }
    assert!(html.contains("&#60;img src=x onerror=alert(1)&#62;"));
    assert!(!html.contains('\u{202E}'), "bidi override reached the page");
    assert!(!html.contains('\u{9B}'), "C1 control reached the page");
    assert!(
        count(&html, "Rollout31m") >= 2,
        "the owner kind is drawn, cleaned, on both tracks"
    );
}

#[test]
fn no_catalog_key_leaks_into_the_eso_view() {
    let mut fixture = fixture::screen_two();
    fixture.data.chain = Some(Box::new(fixture::s1_pod_chain()));
    let mut ui = s1_pod_ui();
    ui.chain.other_leads_open = true;
    let pods = render(fixture, ui, "keys-chain");
    let eso = render(fixture::eso_view(), fixture::eso_ui(), "keys-eso");
    for html in [pods, eso] {
        for prefix in [
            "kpi.",
            "band.",
            "chart.",
            "chain.",
            "action.",
            "toast.",
            "rule.",
            "reason.",
            "edge.",
            "fix.",
            "freshness.",
            "eso_state.",
            "column.",
            "status.",
        ] {
            assert!(
                !html.contains(&format!(">{prefix}")) && !html.contains(&format!("\"{prefix}")),
                "a raw {prefix}* key is shown"
            );
        }
    }
}

#[test]
fn the_live_host_feeds_the_eso_view_and_the_s1_chain() {
    use kd_api::Event;
    use kd_api::view::TableId;
    use kd_shell::testkit::{Scenario, start_live_in_process};
    use kd_ui_dioxus::source::HostData;

    let live = start_live_in_process(Scenario::Healthy).expect("the live host starts");
    assert!(live.wait_until_settled(Duration::from_secs(30)));
    let host = &live.host;
    let start = kd_shell::stories::s1_external_secret();
    let generation = kd_shell::generation_of(&host.external_secrets().load());
    host.send(
        generation,
        kd_api::Command::RequestChain {
            start: start.clone(),
        },
    )
    .unwrap();
    host.send(
        generation,
        kd_api::Command::SubscribeOverview {
            range: kd_api::OverviewRange::Day,
        },
    )
    .unwrap();
    let mut data = HostData::default();
    let events = host.events();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let complete = |data: &HostData| {
        data.chain
            .as_ref()
            .is_some_and(|chain| chain.start == start)
            && data.eso_kpis.is_some()
            && data.overview_series.is_some()
    };
    while !complete(&data) && std::time::Instant::now() < deadline {
        if let Some(message) = events.recv_timeout(Duration::from_millis(50)) {
            let context_gen = host.external_secrets().load().context_gen;
            if matches!(message.body, Event::ChainUpdated { .. }) {
                assert_eq!(message.generation.context_gen, context_gen);
            }
            data.apply(message, context_gen);
        }
    }
    assert!(
        complete(&data),
        "the host sent the chain, the KPIs and the history"
    );
    let mut fixture = Fixture::new(
        (*host.pods().load()).clone(),
        (*host.external_secrets().load()).clone(),
        host.status(),
        host.now(),
    );
    fixture.data = data;
    assert_eq!(fixture.external_secrets.table, TableId::ExternalSecrets);
    live.shutdown().unwrap();

    // The drawer of the ExternalSecret of the story, on its Why tab.
    let ui = UiState {
        screen: kd_ui_dioxus::state::Screen::ExternalSecrets,
        ..fixture::pod_chain_ui(&start)
    };
    let html = render(fixture, ui, "eso-live");
    assert!(html.contains("class=\"why-title\""));
    assert!(html.contains(&format!(
        "<dd class=\"mono\">SecretStore payments/{}</dd>",
        kd_shell::stories::S1_SECRET_STORE
    )));
    assert!(html.contains(&format!(
        ">payments/{}<",
        kd_shell::stories::S1_SECRET_STORE
    )));
    assert!(html.contains(&format!(
        ">payments/{}<",
        kd_shell::stories::S1_EXTERNAL_SECRET
    )));
    assert!(html.contains("class=\"tag start\">Départ<"));
    assert!(html.contains("class=\"drawer on-slab\""));
    assert!(!html.contains(">Calcul de la chaîne…<"));
}

#[test]
fn the_more_menu_opens_a_diagnostic_report_without_names() {
    // Closed: the "⋯" button of the sidebar foot, no menu, no dialog.
    let closed = render(fixture::eso_view(), fixture::eso_ui(), "status-diagnostic");
    assert!(
        closed.contains("class=\"icon-btn more-btn\""),
        "button missing"
    );
    assert!(closed.contains("aria-label=\"Plus\""));
    assert!(!closed.contains("Rapport de diagnostic"));
    assert!(!closed.contains("id=\"diagnostic-report\""));
    assert!(!closed.contains("inert=\"true\""));
    // Open: its menu holds "Rapport de diagnostic…".
    let mut ui = fixture::eso_ui();
    ui.more_menu = true;
    let menu = render(fixture::eso_view(), ui, "more-menu");
    assert!(menu.contains("class=\"more menu-open\""));
    assert!(menu.contains("role=\"menuitem\">Rapport de diagnostic…</button>"));

    // Open: the report of the data shown, exactly as "Copier le rapport" copies it.
    let data = fixture::eso_view();
    let env = kd_shell::ReportEnv {
        ui: kd_ui_dioxus::diagnostic::UI_STACK.to_string(),
        locale: Some("fr_FR".to_string()),
        keyboard: None,
        restarts: 0,
    };
    let text =
        kd_shell::diagnostic::standalone_report(&data.status, &data.contexts, &env, data.now);
    let names: Vec<String> = data
        .contexts
        .iter()
        .map(|context| context.name.clone())
        .collect();
    let mut ui = fixture::eso_ui();
    ui.diagnostic = Some(kd_ui_dioxus::state::DiagnosticUi {
        text: text.clone(),
        copied: true,
    });
    let html = render(data, ui, "diagnostic");
    for expected in [
        "class=\"dialog diagnostic on-slab\"",
        "role=\"dialog\"",
        ">Rapport de diagnostic</h2>",
        "Relisez-le avant de le partager.",
        "id=\"diagnostic-report\"",
        "Kubetaro diagnostic report",
        "ui: Dioxus 0.7.10",
        "host: fixture",
        "pseudonyms: for this report only",
        ">Copier le rapport<",
        ">Fermer<",
        ">Copié dans le presse-papiers<",
        r#"class="main triage on-slab" inert="true""#,
    ] {
        assert!(html.contains(expected), "{expected} missing");
    }
    assert!(text.contains("context: ctx-"), "{text}");
    for name in names {
        assert!(!text.contains(&name), "{name} in the report:\n{text}");
    }
}

#[test]
fn a_certificate_badge_reads_its_ready_state() {
    // The drawer of a Certificate: its `Ready` condition as a state ("Prêt", "Pas
    // prêt"), never the column name and the raw cell ("Ready True").
    for (name, word, tone) in [("shop-tls", "Prêt", "ok"), ("admin-tls", "Pas prêt", "bad")] {
        let key = ObjectKey::namespaced(
            Kind::Resource(kd_api::resources::cert_manager::certificates()),
            "web",
            name,
        );
        let ui = UiState {
            screen: certificates_screen(),
            ..fixture::detail_ui(key.clone(), kd_api::detail::DetailTab::Overview)
        };
        let mut fixture = cert_manager_fixture();
        fixture.data.detail = Some(Box::new(fixture::resource_detail(key, Vec::new(), None)));
        let html = render(fixture, ui, "cert-manager-drawer");
        assert!(
            html.contains(&format!(
                "<span class=\"pbadge {tone}\"><i></i>{word}</span>"
            )),
            "{name}"
        );
        assert!(!html.contains(">Ready True<") && !html.contains(">Ready False<"));
    }
}

/// The page of a Certificate opened from its list, then over another one: the same two badges.
#[test]
fn a_certificate_that_ends_soon_looks_the_same_without_its_row() {
    use kd_api::detail::{ConditionState, ConditionView, DetailSummary, DetailTab};
    use kd_api::resources::{KindView, SummaryField, cert_manager};
    let key = ObjectKey::namespaced(
        Kind::Resource(cert_manager::certificates()),
        "web",
        "search-tls",
    );
    // 21 days after the clock of the fixtures.
    let ends = SummaryField {
        label: cert_manager::fields::NOT_AFTER.to_string(),
        value: "2026-12-05 09:12:00 UTC".to_string(),
    };
    let mut detail = fixture::resource_detail(key.clone(), vec![ends], None);
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        // What kd-core gives to one that ends within 30 days.
        summary.severity = Severity::Warning;
        summary.conditions = vec![ConditionView {
            condition_type: "Ready".to_string(),
            status: ConditionState::True,
            reason: None,
            message: None,
            last_transition_at: None,
        }];
    }
    for listed in [true, false] {
        let mut fixture = cert_manager_fixture();
        fixture.data.detail = Some(Box::new(detail.clone()));
        if !listed {
            fixture.kind_view = std::sync::Arc::new(KindView::closed());
        }
        let ui = UiState {
            screen: certificates_screen(),
            ..fixture::detail_ui(key.clone(), DetailTab::Overview)
        };
        let html = render(fixture, ui, &format!("cert-manager-badges-{listed}"));
        for badge in [
            "<span class=\"pbadge ok\"><i></i>Prêt</span>",
            "<span class=\"pbadge warn\"><i></i>Expire dans 21d</span>",
        ] {
            assert!(html.contains(badge), "listed: {listed}, {badge}");
        }
    }
    // The page opens before the cluster gave the Certificate: nobody knows when it ends.
    if let DetailSummary::Resource(summary) = &mut detail.summary {
        summary.conditions.clear();
        summary.fields.clear();
    }
    let mut fixture = cert_manager_fixture();
    fixture.data.detail = Some(Box::new(detail));
    fixture.kind_view = std::sync::Arc::new(KindView::closed());
    let ui = UiState {
        screen: certificates_screen(),
        ..fixture::detail_ui(key, DetailTab::Overview)
    };
    let html = render(fixture, ui, "cert-manager-badges-loading");
    assert!(!html.contains("class=\"pbadge"), "a badge before the read");
}

/// One whose Ready is unknown or absent is critical, in its header as in its row.
#[test]
fn a_certificate_that_nobody_knows_ready_is_critical_in_its_header() {
    use kd_api::detail::{ConditionState, ConditionView, DetailSummary, DetailTab};
    use kd_api::resources::{CellValue, KindView, SummaryField, cert_manager};
    let certificates = Kind::Resource(cert_manager::certificates());
    let key = ObjectKey::namespaced(certificates, "web", "search-tls");
    let unknown = ConditionView {
        condition_type: "Ready".to_string(),
        status: ConditionState::Unknown,
        reason: None,
        message: None,
        last_transition_at: None,
    };
    for (cell, conditions) in [("", Vec::new()), ("Unknown", vec![unknown])] {
        // Every one that was read names its Secret.
        let secret = SummaryField {
            label: cert_manager::fields::SECRET.to_string(),
            value: "search-tls".to_string(),
        };
        let mut detail = fixture::resource_detail(key.clone(), vec![secret], None);
        if let DetailSummary::Resource(summary) = &mut detail.summary {
            // What kd-core gives to one that is not known to be ready.
            summary.severity = Severity::Failing;
            summary.conditions = conditions;
        }
        for listed in [true, false] {
            let mut fixture = cert_manager_fixture();
            fixture.data.detail = Some(Box::new(detail.clone()));
            if listed {
                let view = std::sync::Arc::make_mut(&mut fixture.kind_view);
                let ready = view
                    .columns
                    .iter()
                    .position(|column| column.name == "Ready");
                let ready = ready.expect("a column");
                let rows = view.table.rows.iter().cloned().map(|mut row| {
                    if row.key == key {
                        row.severity = Severity::Failing;
                        row.cells[ready] = CellValue::Text(cell.to_string());
                    }
                    row
                });
                view.table.rows = rows.collect();
            } else {
                fixture.kind_view = std::sync::Arc::new(KindView::closed());
            }
            let ui = UiState {
                screen: certificates_screen(),
                ..fixture::detail_ui(key.clone(), DetailTab::Overview)
            };
            let html = render(fixture, ui, "cert-manager-unknown");
            let badge = "<span class=\"pbadge bad\"><i></i>Prêt · inconnu</span>";
            assert!(html.contains(badge), "listed: {listed}, {cell:?}");
        }
    }
}

/// The delete pages (spec "Delete a resource", section 14): the dialog of a bare Pod,
/// of a Pod managed by a ReplicaSet and of a Namespace (French, and German for the
/// last two), the banners of a refused (403) and of a conflicting (409) delete, and the
/// "Supprimer…" button of the action bar of a Pod detail (its "⋯" menu holds the copies
/// only).
#[test]
fn the_delete_pages_render() {
    use kd_api::Code;
    use kd_api::codes::param;
    use kd_api::detail::DetailTab;
    use kd_catalog::Locale;
    use kd_ui_dioxus::protected::fixture::{
        CONTEXT, IDENTITY, bare_pod, delete_confirmation, live_fixture, namespace_consequences,
        namespace_object, owned_pod, owned_pod_consequences, popup_open,
    };
    use kd_ui_dioxus::protected::{ExecBanner, ProtectedNotice};

    let german = || Catalog::french_utc().with_locale(Locale::De);
    let dialog = |request: kd_api::protected::ConfirmationRequest| {
        let mut fixture = live_fixture(fixture::pod_detail());
        let ui = popup_open(UiState::default(), request.request);
        fixture.data.protected.confirmation = Some(Box::new(request));
        (fixture, ui)
    };

    let (fixture, ui) = dialog(delete_confirmation(1, bare_pod(), "Pod", Vec::new()));
    let html = render(fixture, ui, "delete-pod");
    assert!(html.contains(">Supprimer Pod api-0<"));
    assert!(html.contains("<p class=\"final\">Une suppression ne s&#39;annule pas</p>"));

    let owned = || delete_confirmation(2, owned_pod(), "Pod", owned_pod_consequences());
    let (fixture, ui) = dialog(owned());
    let html = render(fixture, ui, "delete-owned-pod");
    assert!(html.contains("Géré par ReplicaSet api-7d9f8b6c5"));
    let (fixture, ui) = dialog(owned());
    let html = render_in(fixture, ui, "delete-owned-pod-de", german());
    assert!(html.contains(">Pod api-7d9f8b6c5-x2x4k löschen<"));
    assert!(html.contains(">Geschützt<"));

    let namespace =
        || delete_confirmation(3, namespace_object(), "Namespace", namespace_consequences());
    let (fixture, ui) = dialog(namespace());
    let html = render(fixture, ui, "delete-namespace");
    assert!(html.contains("Tout ce que contient le namespace payments est supprimé avec lui"));
    let (fixture, ui) = dialog(namespace());
    let html = render_in(fixture, ui, "delete-namespace-de", german());
    assert!(html.contains("Alles im Namespace payments wird mit ihm gelöscht"));

    let banner = |code: Code, extra: &[(&str, &str)]| {
        let mut params = kd_api::Params::new();
        for (name, value) in [
            (param::KIND, "Pod"),
            (param::NAMESPACE, "payments"),
            (param::NAME, "api-0"),
        ]
        .iter()
        .chain(extra)
        {
            params.insert(name.to_string(), value.to_string());
        }
        let command = params.get(param::COMMAND).cloned();
        let mut fixture = live_fixture(fixture::pod_detail());
        fixture.data.protected.notice = Some(ProtectedNotice::Banner(ExecBanner {
            code,
            params,
            command,
            manual: false,
            causes: Vec::new(),
        }));
        fixture
    };
    let command =
        format!("kubectl auth can-i delete pods --namespace=payments --context={CONTEXT}");
    let forbidden = banner(
        Code::DeleteForbidden,
        &[
            (param::USER, IDENTITY),
            (param::COMMAND, &command),
            (
                param::MESSAGE,
                "pods \"api-0\" is forbidden: User \"platform-oncall\" cannot delete resource \"pods\" in API group \"\" in the namespace \"payments\"",
            ),
        ],
    );
    let html = render(forbidden, UiState::default(), "delete-banner-403");
    assert!(html.contains("Suppression de Pod payments/api-0 refusée (403) pour"));
    assert!(html.contains("Réponse du cluster"));
    assert!(html.contains(&command));
    assert_eq!(count(&html, "can-i delete"), 1, "the whole command, once");
    let conflict = banner(
        Code::DeleteConflict,
        &[(
            param::MESSAGE,
            "Precondition failed: UID in precondition: 6f1c2a9e-3b4d-4e5f-8a7b-9c0d1e2f3a4b, UID in object meta: 9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d",
        )],
    );
    let html = render(conflict, UiState::default(), "delete-banner-409");
    assert!(html.contains("a changé depuis l&#39;affichage (409)"));
    assert!(html.contains(" <code class=\"banner-code\">delete.conflict<"));

    // A long dotted name (no hyphen): it wraps inside the dialog.
    let crd =
        "accesscontextmanageraccesslevelconditions.accesscontextmanager.cnrm.cloud.google.com";
    let definition = ObjectKey::cluster(
        Kind::Resource(kd_api::resources::ResourceId::of(
            "apiextensions.k8s.io",
            "customresourcedefinitions",
        )),
        crd,
    );
    let consequences = vec![kd_api::protected::DeleteConsequence::Definition {
        kind: "AccessContextManagerAccessLevelCondition".to_string(),
    }];
    let (fixture, ui) = dialog(delete_confirmation(
        4,
        definition,
        "CustomResourceDefinition",
        consequences,
    ));
    let html = render(fixture, ui, "delete-long-name");
    assert!(html.contains(&format!("CustomResourceDefinition <code>{crd}</code>")));

    // An unknown uid: a toast that says what to do.
    let mut unknown = live_fixture(fixture::pod_detail());
    unknown
        .data
        .protected
        .apply(kd_api::Event::ActionUnavailable {
            action: kd_api::protected::ProtectedAction::Delete {
                object: fixture::detail_pod(),
            },
            code: Code::DeleteUidUnknown,
            params: kd_api::Params::from([
                (param::KIND.to_string(), "Pod".to_string()),
                (param::NAMESPACE.to_string(), "payments".to_string()),
                (param::NAME.to_string(), fixture::DETAIL_POD.to_string()),
            ]),
        });
    let html = render(
        unknown,
        fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview),
        "delete-uid-unknown",
    );
    assert!(html.contains("<span class=\"toast-action\">Ouvrez son détail, puis réessayez</span>"));

    // "Supprimer…" is a button of the action bar of the detail, in the danger style of
    // the bar; the "⋯" menu holds the copies only.
    let mut ui = fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview);
    if let Some(detail) = ui.detail.as_mut() {
        detail.menu = true;
    }
    let html = render(
        live_fixture(fixture::pod_detail()),
        ui,
        "detail-action-bar-delete",
    );
    let delete = html.find(">Supprimer…").expect("the Delete button");
    let button = &html[html[..delete].rfind("<button").expect("its tag")..delete];
    assert!(button.contains("class=\"btn delete\""), "{button}");
    assert!(html[delete..].starts_with(">Supprimer…<span class=\"kbd\">⌘⌫</span>"));
    let menu = &html[html
        .find("class=\"pmenu on-slab\" role=\"menu\"")
        .expect("the menu")..];
    let menu = &menu[..menu.find("</div>").expect("its end")];
    assert!(menu.contains(">Copier le nom<") && menu.contains(">Copier la chaîne<"));
    assert!(
        !menu.contains("Supprimer") && !menu.contains("Redirection"),
        "{menu}"
    );
}

/// The port-forward pages (spec "Port-forward", section 15): the dialog of a Service
/// over the Pods page (French and German), the page of the port-forwards ("Network" →
/// "Redirections de port") with an active, a starting and a failed forward, the failed
/// one unfolded (French and German), the
/// action bar of the drawer of a Pod with "Redirection de port…" between Shell and
/// "Supprimer…", and the shortcuts sheet with its eleventh "Objet" line.
#[test]
fn the_port_forward_pages_render() {
    use kd_api::Code;
    use kd_api::detail::DetailTab;
    use kd_api::port_forward::{
        DeclaredPort, ForwardKind, ForwardRequest, ForwardState, PortForward,
    };
    use kd_api::resources::ResourceId;
    use kd_catalog::Locale;
    use kd_ui_dioxus::protected::fixture::live_fixture;

    let german = || Catalog::french_utc().with_locale(Locale::De);
    let resource = |group: &str, plural: &str, name: &str| {
        ObjectKey::namespaced(
            Kind::Resource(ResourceId::of(group, plural)),
            "payments",
            name,
        )
    };
    let dialog = || {
        let mut fixture = fixture::screen_two();
        fixture.data.port_forward.dialog = Some(Box::new(ForwardRequest {
            request: 1,
            context: fixture::FIXTURE_CONTEXT.to_string(),
            identity: fixture::FIXTURE_USER.to_string(),
            object: resource("", "services", "api"),
            kind: ForwardKind::Service,
            ports: vec![
                DeclaredPort {
                    port: 80,
                    name: Some("http".to_string()),
                    local: 8080,
                },
                DeclaredPort {
                    port: 443,
                    name: Some("https".to_string()),
                    local: 8443,
                },
            ],
            remote_port: Some(80),
            local_port: None,
            free_local: 8080,
        }));
        fixture
    };
    let html = render(dialog(), UiState::default(), "port-forward-service");
    assert!(html.contains(">Redirection de port sur kind-kwok-bench<"));
    assert!(html.contains(">Rediriger un port de cet ordinateur vers Service api.<"));
    assert!(html.contains("value=\"80\"") && html.contains("value=\"8080\""));
    assert!(html.contains(">80 · http<") && html.contains(">443 · https<"));
    assert!(html.contains(">http://127.0.0.1:8080<"));
    assert!(html.contains(">Démarrer<"));
    let html = render_in(
        dialog(),
        UiState::default(),
        "port-forward-service-de",
        german(),
    );
    assert!(html.contains(">Portweiterleitung auf kind-kwok-bench<"));

    let list = || {
        let mut fixture = fixture::screen_two();
        fixture.status.forwards = vec![
            PortForward {
                id: 3,
                object: resource("", "services", "api"),
                kind: ForwardKind::Service,
                local_port: 8080,
                remote_port: 80,
                state: ForwardState::Active,
            },
            PortForward {
                id: 2,
                object: resource("apps", "statefulsets", "db"),
                kind: ForwardKind::StatefulSet,
                local_port: 5432,
                remote_port: 5432,
                state: ForwardState::Starting,
            },
            PortForward {
                id: 1,
                object: resource("apps", "deployments", "web"),
                kind: ForwardKind::Deployment,
                local_port: 9090,
                remote_port: 9090,
                state: ForwardState::Failed {
                    code: Code::PortForwardLostConnection,
                    params: kd_api::Params::new(),
                    stderr: vec![
                        "E1207 10:42:17.201 portforward.go:413] an error occurred forwarding 9090 -> 9090: error forwarding port 9090 to pod 4f1c, uid : network namespace for sandbox \"4f1c\" is closed".to_string(),
                        "error: lost connection to pod".to_string(),
                    ],
                    retried_for: Some(300_000),
                },
            },
        ];
        let mut ui = UiState::default();
        ui.show_screen(kd_ui_dioxus::state::Screen::PortForwards);
        ui.port_forward.open = Some(1);
        (fixture, ui)
    };
    let (fixture, ui) = list();
    let html = render(fixture, ui, "port-forward-list");
    assert!(html.contains("<h1>Redirections de port</h1><span class=\"count\">3</span>"));
    assert!(
        html.contains("class=\"nav kind active\""),
        "its entry in Network"
    );
    let urls: Vec<usize> = ["8080", "5432", "9090"]
        .iter()
        .map(|port| {
            html.find(&format!(">http://127.0.0.1:{port}<"))
                .unwrap_or_else(|| panic!("{port} missing"))
        })
        .collect();
    assert!(urls[0] < urls[1] && urls[1] < urls[2], "newest first");
    assert!(html.contains("class=\"pf-panel\""));
    assert!(html.contains(">Sortie de kubectl<") && html.contains(">Relancer…<"));
    assert!(html.contains("kubectl a perdu la connexion au Pod"));
    let (fixture, ui) = list();
    let html = render_in(fixture, ui, "port-forward-list-de", german());
    assert!(html.contains(">Portweiterleitungen<") && html.contains(">Erneut starten…<"));
    // The active row unfolded from the keyboard cursor of the page.
    let (fixture, mut ui) = list();
    ui.port_forward.open = Some(3);
    ui.port_forward.cursor = Some(3);
    ui.focus = kd_ui_dioxus::state::Region::Table;
    let html = render(fixture, ui, "port-forward-list-active");
    assert!(html.contains(">Ouvrir dans le navigateur<") && html.contains(">Arrêter<"));
    assert!(html.contains("aria-label=\"Copier l&#39;URL\""));
    assert!(html.contains("class=\"pf-row open cursor\""));

    // Two forwards that reconnect, one unfolded: the sync sign on each, and beside the
    // number of the entry of the sidebar.
    let lost =
        |id: u64, name: &str, port: u16, age: i64, code: Code, stderr: &[&str]| PortForward {
            id,
            object: resource("", "services", name),
            kind: ForwardKind::Service,
            local_port: port,
            remote_port: 80,
            state: ForwardState::Reconnecting {
                since: fixture::screen_two().now - age,
                code,
                params: kd_api::Params::from([
                    ("kind".to_string(), "Service".to_string()),
                    ("name".to_string(), name.to_string()),
                ]),
                stderr: stderr.iter().map(|line| line.to_string()).collect(),
            },
        };
    let reconnecting = || {
        let (mut fixture, mut ui) = list();
        fixture.status.forwards.splice(
            1..1,
            [
                lost(5, "checkout", 8081, 42_000, Code::PortForwardPodNotReady, &[]),
                lost(
                    4,
                    "payments-reconciliation-worker",
                    8082,
                    198_000,
                    Code::PortForwardUnreachable,
                    &["error: error upgrading connection: error dialing backend: dial tcp 10.0.4.17:10250: i/o timeout"],
                ),
            ],
        );
        ui.port_forward.open = Some(4);
        (fixture, ui)
    };
    let (fixture, ui) = reconnecting();
    let html = render(fixture, ui, "port-forward-reconnecting");
    assert!(html.contains("title=\"2 redirections se reconnectent\""));
    assert!(html.contains(">Aucun Pod de Service checkout n&#39;est prêt<"));
    assert_eq!(count(&html, "class=\"pf-sign reconnecting\""), 2);
    let (fixture, ui) = reconnecting();
    let _ = render_in(fixture, ui, "port-forward-reconnecting-de", german());

    // The action bar of the drawer of a Pod: Logs, Shell, "Redirection de port…" (⇧F),
    // then "Supprimer…", then "⋯", each with its label and its key.
    let ui = fixture::detail_ui(fixture::detail_pod(), DetailTab::Overview);
    let html = render(
        live_fixture(fixture::pod_detail()),
        ui,
        "detail-action-bar-forward",
    );
    let bar = &html[html
        .find("class=\"dactions\"")
        .expect("the action row of the drawer")..];
    let at = |needle: &str| bar.find(needle).unwrap_or_else(|| panic!("{needle}"));
    let shell = at(">Shell<");
    let forward = at(">Redirection de port…<span class=\"kbd\">⇧F</span>");
    let delete = at(">Supprimer…<span class=\"kbd\">⌘⌫</span>");
    let more = at("aria-label=\"Plus d&#39;actions\"");
    assert!(shell < forward && forward < delete && delete < more);

    // The "Ports" section of a Service: "Rediriger…" on each TCP port, nothing on a UDP
    // port, the address and "Arrêter" on the port whose forward runs.
    let service = resource("", "services", "api");
    let port = |name: &str, number: u16, target: &str, protocol: &str| kd_api::detail::PortView {
        name: Some(name.to_string()),
        port: number,
        target_port: Some(target.to_string()),
        protocol: protocol.to_string(),
        node_port: None,
        container: None,
    };
    let mut detail = fixture::resource_detail(service.clone(), Vec::new(), None);
    if let kd_api::detail::DetailSummary::Resource(summary) = &mut detail.summary {
        summary.ports = vec![
            kd_api::detail::PortView {
                node_port: Some(30080),
                ..port("http", 80, "8080", "TCP")
            },
            port("https", 443, "8443", "TCP"),
            port("dns", 53, "53", "UDP"),
        ];
    }
    let mut fixture = live_fixture(detail.clone());
    fixture.status.forwards = vec![lost(4, "api", 8080, 42_000, Code::PortForwardPodGone, &[])];
    let html = render(
        fixture,
        fixture::detail_ui(service.clone(), DetailTab::Overview),
        "detail-service-ports-reconnecting",
    );
    let ports = &html[html
        .find("class=\"dsec ports-part\"")
        .expect("the Ports section")..];
    assert!(ports.contains(">127.0.0.1:8080<") && ports.contains(">Arrêter<"));
    assert!(ports.contains(" · Le Pod qui répondait n&#39;est plus là</p>"));
    let mut fixture = live_fixture(detail);
    fixture.status.forwards = vec![PortForward {
        id: 4,
        object: service.clone(),
        kind: ForwardKind::Service,
        local_port: 8080,
        remote_port: 80,
        state: ForwardState::Active,
    }];
    let html = render(
        fixture,
        fixture::detail_ui(service, DetailTab::Overview),
        "detail-service-ports",
    );
    let ports = &html[html
        .find("class=\"dsec ports-part\"")
        .expect("the Ports section")..];
    assert!(ports.contains(">127.0.0.1:8080<") && ports.contains(">Arrêter<"));
    assert_eq!(count(ports, ">Rediriger…<"), 1);

    let ui = UiState {
        shortcuts_open: true,
        ..UiState::default()
    };
    let html = render(fixture::screen_two(), ui, "shortcuts-sheet");
    assert!(html.contains(">Redirection de port…<"));
}

/// The assistant panel (⌘J) and its settings dialog, over the Pods screen: set up and
/// empty, not set up, a conversation with reads, an answer and a delete card, a turn
/// streaming, a failed turn, and the dialog with a saved key and a test that passed.
/// The same in German for the conversation and the dialog.
#[test]
fn the_assistant_pages_render() {
    use kd_api::Code;
    use kd_api::assistant::{AssistantTurn, Proposal, TestResult, ToolRead, ToolState, TurnEnd};
    use kd_catalog::Locale;
    use std::sync::Arc;

    use kd_shell::app_key_store::AppKeyStore;
    use kd_shell::settings::{Preferences, PreferencesWriter};
    use kd_shell::{ApiKey, ApiKeyStore, AssistantPrefs, KeyPlace, MemoryKeyStore};
    use kd_ui_dioxus::assistant::{
        AssistantMessage, AssistantView, KeyFieldProblem, MessageBody, MessageKey, SettingsDraft,
    };

    let german = || Catalog::french_utc().with_locale(Locale::De);
    let dir = tempfile::tempdir().unwrap();
    // Nothing is written: a writer from given preferences reads no file, and a render
    // saves nothing.
    let configured = || {
        Some(PreferencesWriter::with_preferences(
            dir.path().join("preferences.toml"),
            Preferences {
                assistant: AssistantPrefs {
                    base_url: Some("https://llm.example.internal/v1".to_string()),
                    model: Some("deepseek-chat".to_string()),
                    key_saved: true,
                },
                ..Preferences::default()
            },
        ))
    };
    let open = || {
        let mut ui = UiState::default();
        ui.assistant.open = true;
        ui
    };
    let message = |key: MessageKey, body: MessageBody| AssistantMessage { key, body };
    let pod = ObjectKey::namespaced(Kind::Pod, "payments", "api-7d9f");
    let question = || {
        message(
            MessageKey::User(0),
            MessageBody::User {
                text: "Pourquoi api-7d9f échoue ?".to_string(),
                hidden: 0,
            },
        )
    };
    let read = |call: u16, read: ToolRead, state: ToolState| {
        message(MessageKey::Tool(0, call), MessageBody::Tool { read, state })
    };
    let done = |hidden: u32| ToolState::Done {
        chars: 2_400,
        hidden,
    };
    let why = || ToolRead::Why {
        kind: "Pod".to_string(),
        namespace: "payments".to_string(),
        name: "api-7d9f".to_string(),
    };
    let logs = || ToolRead::Logs {
        namespace: "payments".to_string(),
        pod: "api-7d9f".to_string(),
        container: "api".to_string(),
        lines: 100,
        previous: false,
    };
    let external_secret = || ToolRead::Object {
        kind: "ExternalSecret".to_string(),
        namespace: Some("payments".to_string()),
        name: "db".to_string(),
    };
    let answer = "Le Pod redémarre en boucle : la clé `password` manque dans le Secret `db`.\n\n\
- ExternalSecret payments/db : AccessDenied sur le magasin `vault-prod`\n\
- Le Secret `db` n'a pas été mis à jour depuis **3 h**\n\n\
Pour vérifier :\n```\nkubectl --context=kind-kwok-bench get externalsecret db -n payments\n```";
    let with = |view: AssistantView| {
        let mut fixture = fixture::screen_two();
        fixture.data.assistant = view;
        fixture
    };
    let conversation = || {
        with(AssistantView {
            messages: vec![
                question(),
                read(0, why(), done(0)),
                read(1, logs(), done(1)),
                read(2, external_secret(), done(0)),
                message(
                    MessageKey::Text(0, 1),
                    MessageBody::Text {
                        text: answer.to_string(),
                    },
                ),
                message(
                    MessageKey::Card(0, 3),
                    MessageBody::Card(Proposal::Delete {
                        object: pod.clone(),
                        kind_name: "Pod".to_string(),
                        reason:
                            "Il est bloqué en CrashLoopBackOff ; un nouveau Pod relira le Secret."
                                .to_string(),
                    }),
                ),
            ],
            ..AssistantView::default()
        })
    };

    // Set up and empty: the notice, the title, the read-only note, three questions (the
    // first names the Pod of the drawer).
    let mut ui = open();
    kd_ui_dioxus::keys::open_drawer(
        &mut ui,
        kd_api::view::TableId::Pods,
        fixture::screen_two_pods().selected.expect("a selected Pod"),
        kd_api::detail::DetailTab::Overview,
    );
    let html = render_with(
        fixture::screen_two(),
        ui,
        "assistant-empty",
        Catalog::french_utc(),
        configured(),
    );
    assert!(html.contains("class=\"as-panel on-slab\""));
    assert!(html.contains("<code>https://llm.example.internal/v1</code>"));
    assert!(html.contains(&format!(">Une question sur kind-kwok-bench{NBSP}?<")));
    assert!(html.contains(&format!(
        ">Pourquoi checkout/{} est-il en échec{NBSP}?<",
        fixture::SELECTED_POD
    )));
    assert!(html.contains(">Résume les problèmes ouverts<"));
    assert!(html.contains("placeholder=\"Posez une question…\""));
    assert!(html.contains("class=\"nav assistant active\""));

    // Not set up: what it sends and "Configurer…"; no notice, no composer.
    let html = render(fixture::screen_two(), open(), "assistant-off");
    assert!(html.contains(">L&#39;assistant est désactivé<"));
    assert!(html.contains(">Configurer…<"));
    assert!(!html.contains("class=\"as-notice\"") && !html.contains("as-composer"));

    // A conversation: three reads (one value hidden), the answer, a delete card with
    // plain buttons.
    let html = render_with(
        conversation(),
        open(),
        "assistant-conversation",
        Catalog::french_utc(),
        configured(),
    );
    assert!(html.contains("1 valeur masquée"));
    assert!(html.contains(&format!(
        "Lu{NBSP}: 100 dernières lignes de log de payments/api-7d9f (api)"
    )));
    assert!(html.contains("<code>password</code>"));
    assert!(html.contains("<li><span>ExternalSecret payments/db : AccessDenied sur le magasin </span><code>vault-prod</code></li>"));
    assert!(html.contains(">kubectl --context=kind-kwok-bench get externalsecret db -n payments<"));
    assert!(html.contains(&format!(">Proposé{NBSP}: supprimer Pod payments/api-7d9f<")));
    assert!(html.contains("class=\"as-card delete\""));
    assert!(html.contains("<button class=\"btn\" type=\"button\">Supprimer…</button>"));
    assert!(!html.contains("btn danger"));
    let html = render_with(
        conversation(),
        open(),
        "assistant-conversation-de",
        german(),
        configured(),
    );
    assert!(html.contains(">Vorgeschlagen: Pod payments/api-7d9f löschen<"));

    // Streaming: two reads done (a list of every namespace), one running, partial text,
    // Stop and "En cours…".
    let every_pod = || ToolRead::List {
        kind: "Pod".to_string(),
        namespace: None,
    };
    let streaming = || {
        with(AssistantView {
            messages: vec![
                question(),
                read(0, why(), done(0)),
                read(1, every_pod(), done(0)),
                read(2, logs(), ToolState::Running),
                message(
                    MessageKey::Text(0, 1),
                    MessageBody::Text {
                        text: "Le Pod redémarre en boucle : la clé".to_string(),
                    },
                ),
            ],
            running: Some(AssistantTurn(0)),
            ..AssistantView::default()
        })
    };
    let html = render_with(
        streaming(),
        open(),
        "assistant-streaming",
        Catalog::french_utc(),
        configured(),
    );
    assert!(html.contains("class=\"as-tool running\""));
    assert!(html.contains(">Arrêter<") && html.contains(">En cours…<"));
    assert!(!html.contains(">Envoyer<"));
    assert!(html.contains(&format!("Lu{NBSP}: liste des Pod dans tous les namespaces")));
    let html = render_with(
        streaming(),
        open(),
        "assistant-streaming-de",
        german(),
        configured(),
    );
    assert!(html.contains("Gelesen: Pod-Liste in allen Namespaces"));

    // A failed turn: what the server said, Retry and the settings.
    let failed = with(AssistantView {
        messages: vec![
            question(),
            message(
                MessageKey::End(0),
                MessageBody::End(TurnEnd::Failed {
                    code: Code::AssistantUnauthorized,
                    params: kd_api::Params::new(),
                }),
            ),
        ],
        ..AssistantView::default()
    });
    let html = render_with(
        failed,
        open(),
        "assistant-error",
        Catalog::french_utc(),
        configured(),
    );
    assert!(html.contains("Le serveur de l&#39;assistant a refusé la clé d&#39;API (401)"));
    assert!(html.contains(">Réessayer<"));
    assert!(html.contains(">Réglages de l&#39;assistant…<"));

    // No engine answers (the offline window): the question ended at once, with what to
    // do, and without the settings button.
    let offline = with(AssistantView {
        messages: vec![
            question(),
            message(
                MessageKey::End(0),
                MessageBody::End(TurnEnd::Failed {
                    code: Code::GenericEngineOffline,
                    params: kd_api::Params::new(),
                }),
            ),
        ],
        ..AssistantView::default()
    });
    let html = render_with(
        offline,
        open(),
        "assistant-offline",
        Catalog::french_utc(),
        configured(),
    );
    assert!(html.contains("class=\"as-end failed\""));
    assert!(!html.contains(">Réglages de l&#39;assistant…<"));
    assert!(!html.contains(">En cours…<"));

    // The settings dialog: a key saved (Remplacer, Oublier), the test passed.
    let settings = || {
        let mut fixture = fixture::screen_two();
        fixture.data.assistant.tested = Some(TestResult::Ok);
        fixture.key_store = Arc::new(MemoryKeyStore::standing_for(KeyPlace::Keychain));
        let mut ui = open();
        ui.assistant.settings = Some(SettingsDraft {
            testing: true,
            ..SettingsDraft::from_prefs(&AssistantPrefs {
                base_url: Some("https://llm.example.internal/v1".to_string()),
                model: Some("deepseek-chat".to_string()),
                key_saved: true,
            })
        });
        (fixture, ui)
    };
    let (fixture, ui) = settings();
    let html = render_with(
        fixture,
        ui,
        "assistant-settings",
        Catalog::french_utc(),
        configured(),
    );
    assert!(html.contains("class=\"dialog protected-confirm assistant-settings on-slab\""));
    assert!(html.contains(">Réglages de l&#39;assistant<"));
    assert!(html.contains("value=\"https://llm.example.internal/v1\""));
    assert!(html.contains(">Enregistrée dans le trousseau<"));
    assert!(html.contains(">Remplacer<") && html.contains(">Oublier<"));
    assert!(html.contains(">Le serveur a répondu et accepte les outils.<"));
    assert!(
        !html.contains("type=\"password\""),
        "no key field over a saved key"
    );
    let (fixture, ui) = settings();
    let html = render_with(fixture, ui, "assistant-settings-de", german(), configured());
    assert!(html.contains(">Assistent-Einstellungen<"));

    // The test runs: its button is dimmed and keeps the focus, or Escape would reach nothing.
    let (mut fixture, ui) = settings();
    fixture.data.assistant.tested = None;
    let html = render_with(
        fixture,
        ui,
        "assistant-settings-test",
        Catalog::french_utc(),
        configured(),
    );
    let tag = &html[html.find("class=\"btn as-test\"").expect("the button")..];
    let tag = &tag[..tag.find('>').expect("its end")];
    assert!(
        tag.contains("aria-disabled=\"true\"") && !tag.contains(" disabled"),
        "{tag}"
    );

    // The key store answers: the buttons that asked it keep the focus too.
    let (fixture, mut ui) = settings();
    if let Some(draft) = ui.assistant.settings.as_mut() {
        draft.busy = true;
    }
    let page = "assistant-settings-busy";
    let html = render_with(fixture, ui, page, Catalog::french_utc(), configured());
    for label in [">Remplacer<", ">Oublier<"] {
        let end = html.find(label).expect("the button");
        let tag = &html[html[..end].rfind("<button").expect("its tag")..end];
        assert!(
            tag.contains("aria-disabled=\"true\"") && !tag.contains(" disabled"),
            "{tag}"
        );
    }

    // The place of the key is named as each system names it: beside a saved key, then
    // under the field that takes a new one.
    for (page, place, saved, goes_to) in [
        (
            "assistant-key-windows",
            KeyPlace::CredentialManager,
            ">Enregistrée dans le Gestionnaire d&#39;identification<",
            ">Gardée uniquement dans le Gestionnaire d&#39;identification de Windows, jamais dans un fichier ni un journal.<",
        ),
        (
            "assistant-key-linux",
            KeyPlace::Keyring,
            ">Enregistrée dans votre trousseau<",
            ">Gardée uniquement dans le trousseau de votre bureau (GNOME Keyring, KWallet), jamais dans un fichier ni un journal.<",
        ),
    ] {
        for replacing in [false, true] {
            let (mut fixture, mut ui) = settings();
            fixture.key_store = Arc::new(MemoryKeyStore::standing_for(place));
            if let Some(draft) = ui.assistant.settings.as_mut() {
                draft.replacing = replacing;
            }
            let html = render_with(fixture, ui, page, Catalog::french_utc(), configured());
            assert_eq!(html.contains(saved), !replacing, "{page}");
            assert!(html.contains(goes_to), "{page}");
            assert!(!html.contains("macOS"), "{page}");
        }
    }

    // No keyring on this Linux desktop: the dialog says so and offers the memory. The key
    // typed is not in the page.
    let (mut fixture, mut ui) = settings();
    fixture.key_store = Arc::new(MemoryKeyStore::standing_for(KeyPlace::Keyring));
    ui.assistant.settings = Some(SettingsDraft {
        base_url: "https://llm.example.internal/v1".to_string(),
        model: "deepseek-chat".to_string(),
        key: "kd-witness-llm-key".to_string(),
        key_problem: Some(KeyFieldProblem::NoStore),
        ..SettingsDraft::default()
    });
    let html = render_with(
        fixture,
        ui,
        "assistant-key-no-store",
        Catalog::french_utc(),
        configured(),
    );
    assert!(html.contains(">Ce système n&#39;offre aucun endroit sûr où enregistrer la clé"));
    assert!(html.contains(">Garder jusqu&#39;à la fermeture<"));
    assert!(!html.contains("kd-witness-llm-key"));

    // Each field has its help as its description, and says when it is refused.
    let (fixture, mut ui) = settings();
    ui.assistant.settings = Some(SettingsDraft {
        base_url: "llm.example.internal".to_string(),
        model: "deepseek-chat".to_string(),
        url_problem: true,
        key_problem: Some(KeyFieldProblem::Needed),
        ..SettingsDraft::default()
    });
    let html = render_with(
        fixture,
        ui,
        "assistant-refused-fields",
        Catalog::french_utc(),
        configured(),
    );
    for (field, refused, help) in [
        ("kd-as-url", true, "Utilisez https"),
        ("kd-as-model", false, ""),
        ("kd-as-key", true, "Saisissez la clé d&#39;API."),
    ] {
        let at = html.find(&format!("id=\"{field}\"")).expect("the field");
        let input = &html[at..at + html[at..].find('>').expect("its end")];
        assert!(
            input.contains(&format!("aria-invalid=\"{refused}\"")),
            "{input}"
        );
        assert!(
            input.contains(&format!("aria-describedby=\"{field}-help\"")),
            "{input}"
        );
        let class = if refused { "as-help bad" } else { "as-help" };
        assert!(
            html.contains(&format!(
                "<span class=\"{class}\" role=\"status\"><span id=\"{field}-help\">{help}"
            )),
            "{field}"
        );
    }

    // The key kept in memory: the dialog says so, and the assistant is on though the
    // preferences say that no key is saved.
    let in_memory = || {
        let store = AppKeyStore::new(Arc::new(MemoryKeyStore::standing_for(KeyPlace::Keyring)));
        let key = ApiKey::new("kd-witness-llm-key").expect("a valid key");
        store.keep_for_run(&key).expect("kept in memory");
        let mut fixture = fixture::screen_two();
        fixture.key_store = Arc::new(store);
        fixture
    };
    let prefs = AssistantPrefs {
        base_url: Some("https://llm.example.internal/v1".to_string()),
        model: Some("deepseek-chat".to_string()),
        key_saved: false,
    };
    let unsaved = || {
        Some(PreferencesWriter::with_preferences(
            dir.path().join("preferences.toml"),
            Preferences {
                assistant: prefs.clone(),
                ..Preferences::default()
            },
        ))
    };
    let html = render_with(
        in_memory(),
        open(),
        "assistant-key-in-memory-panel",
        Catalog::french_utc(),
        unsaved(),
    );
    assert!(!html.contains("L&#39;assistant est désactivé"));
    let mut ui = open();
    ui.assistant.settings = Some(SettingsDraft::from_prefs_and_run(&prefs, true));
    let html = render_with(
        in_memory(),
        ui,
        "assistant-key-in-memory",
        Catalog::french_utc(),
        unsaved(),
    );
    assert!(html.contains(">Gardée en mémoire jusqu&#39;à la fermeture de Kubetaro<"));
    assert!(html.contains(">Oublier<"));
    assert!(!html.contains("kd-witness-llm-key"));
}

/// The text of the API key leaves kd-shell for the store of the system only: no other
/// source of the crate names the method that gives it.
#[test]
fn only_the_key_stores_read_the_text_of_the_key() {
    let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("a source folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                if !path.ends_with("src/key_store") {
                    folders.push(path);
                }
            } else {
                let source = std::fs::read_to_string(&path).unwrap_or_default();
                assert!(
                    !source.contains("expose_to_key_store"),
                    "{}",
                    path.display()
                );
            }
        }
    }
}

/// The page policy refuses a `style` attribute, so a rule written that way is lost in the
/// window and only there: geometry goes through named style properties (`width: "…"`), a
/// state through a class. No source of the crate writes one.
#[test]
fn no_source_writes_a_style_attribute() {
    fn walk(folder: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).expect("a source folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = std::fs::read_to_string(&path).expect("a source file");
                for (index, line) in source.lines().enumerate() {
                    // Not `border_style: "…"` nor any other property that ends this way.
                    let attribute = line.match_indices("style: ").any(|(at, _)| {
                        !line[..at]
                            .ends_with(|before: char| before.is_alphanumeric() || before == '_')
                    });
                    if attribute && !line.trim_start().starts_with("//") {
                        found.push(format!("{}:{}: {line}", path.display(), index + 1));
                    }
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(found.is_empty(), "{found:#?}");
}
