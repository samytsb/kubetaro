//! The requests an operator carries out on screen, rendered headless with dioxus-ssr in
//! French: the buttons of an Application, an ExternalSecret and a Certificate on the bar of
//! the drawer and in the menu of a row; the popup of a sync while it reads, then with what
//! it deploys, then with its prune; the box of a refresh; the group; the toasts and the
//! banner of a 403.

use std::sync::Arc;

use dioxus::prelude::*;
use kd_api::codes::param;
use kd_api::detail::DetailTab;
use kd_api::group::{GroupAction, GroupNote};
use kd_api::protected::{ProtectedAction, SyncFacts, SyncSource, WriteNote};
use kd_api::resources::{
    CellValue, ColumnDef, ColumnType, GenericRow, KindCategory, KindList, KindView, ResourceKind,
};
use kd_api::rows::Severity;
use kd_api::view::TableId;
use kd_api::{Code, Event, Kind, ObjectKey, Params};
use kd_catalog::Catalog;
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::group::{self, confirmation};
use kd_ui_dioxus::fixture::{detail_ui, resource_detail};
use kd_ui_dioxus::protected::fixture::{
    CONTEXT, IDENTITY, application, certificate, live_fixture, popup_open, sync_confirmation,
    write_confirmation,
};
use kd_ui_dioxus::row_menu::RowMenu;
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::{Screen, UiState, WindowSize};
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

fn external_secret() -> ObjectKey {
    ObjectKey::namespaced(Kind::ExternalSecret, "payments", "db")
}

fn fixture_of(key: &ObjectKey) -> Fixture {
    let mut fixture = live_fixture(resource_detail(key.clone(), Vec::new(), None));
    fixture.kinds = Arc::new(KindList {
        kinds: vec![
            kind_of(&application(), "Application"),
            kind_of(&certificate(), "Certificate"),
        ],
        ..KindList::default()
    });
    fixture
}

/// The served kind of `key`, whose resource discovery names `name`.
fn kind_of(key: &ObjectKey, name: &str) -> ResourceKind {
    let Kind::Resource(id) = key.kind else {
        panic!("a resource");
    };
    let (group, plural) = match name {
        "Application" => ("argoproj.io", "applications"),
        _ => ("cert-manager.io", "certificates"),
    };
    ResourceKind {
        id,
        kind: key.kind,
        name: name.to_string(),
        group: group.to_string(),
        version: "v1".to_string(),
        plural: plural.to_string(),
        namespaced: true,
        can_list: true,
        can_watch: true,
        category: KindCategory::Custom,
        dedicated_page: false,
    }
}

fn ui_of(key: &ObjectKey) -> UiState {
    detail_ui(key.clone(), DetailTab::Overview)
}

/// The list of three Applications, all checked.
fn applications() -> (Fixture, UiState, Vec<ObjectKey>) {
    let Kind::Resource(id) = application().kind else {
        panic!("a resource");
    };
    let row = |name: &str, status: &str| GenericRow {
        key: ObjectKey::namespaced(Kind::Resource(id), "argocd", name),
        uid: None,
        resource_version: None,
        cells: vec![
            CellValue::Text(name.to_string()),
            CellValue::Text(status.to_string()),
        ],
        primary_cells: 2,
        created_at: None,
        deleting_at: None,
        severity: Severity::Healthy,
        marks: Default::default(),
        labels: Vec::new(),
        owners: Vec::new(),
        volume: None,
        meters: Default::default(),
        deleted: false,
    };
    let rows = [
        row("billing", "Synced"),
        row("search", "OutOfSync"),
        row("shop", "OutOfSync"),
    ];
    let keys: Vec<ObjectKey> = rows.iter().map(|row| row.key.clone()).collect();
    let mut fixture = fixture_of(&application());
    let mut view = KindView::closed();
    view.kind = Some(id);
    view.columns = ["Name", "Sync Status"]
        .into_iter()
        .map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::String,
            format: String::new(),
            priority: 0,
        })
        .collect();
    view.primary_columns = 2;
    for row in rows {
        view.table.rows.push_back_mut(row);
    }
    view.table.unfiltered_count = 3;
    view.table.checks = group::checks(&keys, 0);
    fixture.kind_view = Arc::new(view);
    let mut ui = UiState::default();
    ui.show_screen(Screen::Kind(id));
    (fixture, ui, keys)
}

fn facts(prunable: &[&str], more: u32) -> SyncFacts {
    SyncFacts {
        sources: vec![SyncSource {
            repository: "https://git.example.com/platform/shop.git".to_string(),
            target: Some("release-2.4".to_string()),
            compared: Some("4f1c2a4b7d9e0f3a5c6b8d1e2f4a6b8c0d2e4f6a".to_string()),
        }],
        prunable: prunable.iter().map(|name| name.to_string()).collect(),
        more,
    }
}

/// The popup of a sync over the detail of its Application.
fn sync_page(name: &str, prune: bool, facts: Option<SyncFacts>) -> String {
    let key = application();
    let mut fixture = fixture_of(&key);
    fixture.data.protected.confirmation = Some(Box::new(sync_confirmation(21, prune, facts)));
    page(name, fixture, popup_open(ui_of(&key), 21))
}

#[test]
fn each_kind_has_its_buttons_on_the_bar_and_in_the_menu_of_its_row() {
    for (key, labels) in [
        (application(), ["Actualiser…", "Synchroniser…"].as_slice()),
        (external_secret(), &["Resynchroniser…"]),
        (certificate(), &["Renouveler…"]),
    ] {
        let name = format!("operate-bar-{}", key.name);
        let html = page(&name, fixture_of(&key), ui_of(&key));
        let wanted: Vec<&str> = labels
            .iter()
            .copied()
            .chain(["Éditer", "Supprimer…"])
            .collect();
        in_order(&html, &wanted);
        for label in labels {
            assert!(!button(&html, label).contains("disabled"), "{label}");
        }
    }
    // The menu of a checked row and of a row are drawn from the same model.
    let (fixture, mut ui, keys) = applications();
    ui.row_menu = Some(RowMenu::new(keys[0].clone(), TableId::Resources));
    let html = page("operate-row-menu", fixture, ui);
    let menu = &html[html.find("role=\"menu\"").expect("the menu of the row")..];
    in_order(
        menu,
        &["Actualiser…", "Synchroniser…", "Éditer", "Supprimer…"],
    );
}

#[test]
fn the_popup_of_a_sync_reads_first_and_cannot_be_confirmed_until_then() {
    let html = sync_page("sync-reading", false, None);
    let popup = popup(&html);
    in_order(
        popup,
        &[
            "Synchroniser Application shop",
            "Source",
            "…",
            "Révision cible",
            "Dernière comparaison",
            "Lancer une synchronisation sans prune (argocd app sync)",
            "Argo CD déploie ce que désigne la révision cible au moment de la synchronisation.",
            "Supprimer aussi ce qui n'est plus dans la source (prune)",
            "Lecture de l'Application…",
        ],
    );
    assert!(button(popup, "Synchroniser").contains("disabled"));
    assert!(!button(popup, "Annuler").contains("disabled"));
}

#[test]
fn the_popup_of_a_sync_says_the_revision_and_prunes_only_when_chosen() {
    let old = ["ConfigMap shop/old-settings", "Service shop/legacy"];
    let html = sync_page("sync", false, Some(facts(&old, 0)));
    let asked = popup(&html);
    in_order(
        asked,
        &[
            "https://git.example.com/platform/shop.git",
            "release-2.4",
            "title=\"4f1c2a4b7d9e0f3a5c6b8d1e2f4a6b8c0d2e4f6a\"",
            "<code>4f1c2a4b7d9e</code>",
            "aria-checked=\"false\"",
            "2 ressources ne sont plus dans la source et restent sur le cluster : \
             ConfigMap shop/old-settings, Service shop/legacy",
        ],
    );
    assert!(!asked.contains("delete-consequences"));
    let submit = button(asked, "Synchroniser");
    assert!(submit.contains("btn primary") && !submit.contains("disabled"));

    let html = sync_page("sync-prune", true, Some(facts(&old, 3)));
    let pruned = popup(&html);
    in_order(
        pruned,
        &[
            "Lancer une synchronisation avec prune (argocd app sync --prune)",
            "aria-checked=\"true\"",
            "delete-consequences",
            "5 ressources seront supprimées du cluster : ConfigMap shop/old-settings, \
             Service shop/legacy et 3 de plus",
            "Une suppression ne s'annule pas",
        ],
    );
    assert!(button(pruned, "Synchroniser et supprimer").contains("btn danger"));

    // Nothing known to prune: a newer revision can still drop something.
    let html = sync_page("sync-prune-unknown", true, Some(facts(&[], 0)));
    assert!(popup(&html).contains(&esc("Argo CD n'a rien trouvé à supprimer")));
}

#[test]
fn the_popups_of_a_refresh_a_resync_and_a_renewal_say_what_they_do() {
    let refresh = |hard| ProtectedAction::Refresh {
        object: application(),
        hard,
    };
    let cases = [
        (
            refresh(true),
            "Application",
            Vec::new(),
            [
                "Actualiser Application shop",
                "Mettre l'annotation argocd.argoproj.io/refresh à hard",
                "Rien n'est déployé, sauf si elle se synchronise toute seule.",
                "aria-checked=\"true\"",
            ],
        ),
        (
            ProtectedAction::Resync {
                object: external_secret(),
            },
            "ExternalSecret",
            vec![WriteNote::NoPeriodicRefresh],
            [
                "Resynchroniser ExternalSecret db",
                "Mettre l'annotation force-sync à l'heure actuelle",
                "External Secrets relit le fournisseur maintenant",
                "External Secrets peut ignorer la demande.",
            ],
        ),
        (
            ProtectedAction::Renew {
                object: certificate(),
            },
            "Certificate",
            Vec::new(),
            [
                "Renouveler Certificate web",
                "Mettre la condition Issuing dans son status (cmctl renew)",
                "cert-manager demande maintenant un nouveau certificat à l'émetteur.",
                "Annuler",
            ],
        ),
    ];
    for (action, kind, notes, lines) in cases {
        let key = action.object().clone();
        let has_box = action.option().is_some();
        let mut fixture = fixture_of(&key);
        fixture.data.protected.confirmation =
            Some(Box::new(write_confirmation(22, action, kind, notes)));
        let html = page(
            &format!("operate-{}", kind.to_lowercase()),
            fixture,
            popup_open(ui_of(&key), 22),
        );
        in_order(popup(&html), &lines);
        assert_eq!(
            popup(&html).contains("role=\"checkbox\""),
            has_box,
            "{kind}"
        );
    }
}

#[test]
fn a_group_syncs_with_the_same_box_and_a_renewal_has_no_group() {
    for (prune, submit, style) in [
        (false, "Synchroniser", "btn primary"),
        (true, "Synchroniser et supprimer", "btn danger"),
    ] {
        let (mut fixture, ui, keys) = applications();
        fixture.data.protected.group.confirmation = Some(Arc::new(confirmation(
            GroupAction::Sync { prune },
            "Application",
            TableId::Resources,
            &keys,
        )));
        let ui = group::popup_open(&fixture, ui);
        let name = if prune {
            "group-sync-prune"
        } else {
            "group-sync"
        };
        let html = page(name, fixture, ui);
        let popup = popup(&html);
        in_order(
            popup,
            &[
                "Argo CD déploie chacune à la révision cible de sa propre spec.",
                &format!("aria-checked=\"{prune}\""),
                "Supprimer aussi ce qui n'est plus dans la source (prune)",
            ],
        );
        assert_eq!(popup.contains("delete-consequences"), prune);
        assert!(button(popup, submit).contains(style));
    }

    let mut resync = confirmation(
        GroupAction::Resync,
        "ExternalSecret",
        TableId::ExternalSecrets,
        &[external_secret()],
    );
    resync.notes = vec![GroupNote::NoPeriodicRefresh { objects: 1 }];
    let (mut fixture, ui, _) = applications();
    fixture.data.protected.group.confirmation = Some(Arc::new(resync));
    let ui = group::popup_open(&fixture, ui);
    let html = page("group-resync", fixture, ui);
    in_order(
        popup(&html),
        &[
            "1 objet n'a pas de rafraîchissement périodique",
            "Resynchroniser",
        ],
    );

    use kd_ui_dioxus::actions::ObjectAction;
    let of = |key: ObjectKey| kd_ui_dioxus::group::actions(key.kind);
    assert_eq!(
        of(application())[..2],
        [ObjectAction::Refresh, ObjectAction::Sync]
    );
    assert_eq!(of(external_secret())[0], ObjectAction::Resync);
    assert!(!of(certificate()).contains(&ObjectAction::Renew));
}

#[test]
fn the_answers_are_a_toast_or_the_banner_of_a_403_with_its_command() {
    let sync = ProtectedAction::Sync {
        object: application(),
        prune: false,
    };
    let mut fixture = fixture_of(&application());
    fixture.data.protected.apply(Event::WriteApplied {
        action: sync.clone(),
        kind_name: "Application".to_string(),
        job: None,
    });
    let html = page("sync-toast", fixture, ui_of(&application()));
    assert!(html.contains("Synchronisation demandée : Application shop"));

    let command = format!(
        "kubectl auth can-i patch applications.argoproj.io --namespace=argocd --context={CONTEXT}"
    );
    let params: Params = [
        (param::KIND, "Application"),
        (param::NAMESPACE, "argocd"),
        (param::NAME, "shop"),
        (param::USER, IDENTITY),
        (param::COMMAND, &command),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .collect();
    // The read before the popup, or the change itself: the same banner, and the action
    // can be tried again.
    let read = Event::ActionUnavailable {
        action: sync.clone(),
        code: Code::ReadForbidden,
        params: params.clone(),
    };
    let change = Event::WriteFailed {
        action: sync.clone(),
        kind_name: "Application".to_string(),
        code: Code::WriteForbidden,
        params,
        causes: Vec::new(),
    };
    let refused = [
        (read, "Lecture", "read.forbidden"),
        (change, "Modification", "write.forbidden"),
    ];
    for (event, what, code) in refused {
        let mut fixture = fixture_of(&application());
        fixture.data.protected.confirmation = Some(Box::new(sync_confirmation(21, false, None)));
        fixture.data.protected.apply(event);
        let html = page("sync-forbidden", fixture, ui_of(&application()));
        assert!(!html.contains("protected-confirm"), "the popup closed");
        let banner = &html[html.find("exec-banner").expect("the banner")..];
        in_order(
            banner,
            &[
                &format!("{what} de Application argocd/shop refusée (403)"),
                code,
                &command,
                "Copier la commande",
            ],
        );
        let banner = banner.split("</section>").next().expect("its end");
        assert_eq!(banner.matches(&esc(&command)).count(), 1, "{banner}");
        assert!(!button(&html, "Synchroniser…").contains("disabled"));
    }

    // A sync that runs: a toast with what to do.
    let mut fixture = fixture_of(&application());
    fixture.data.protected.apply(Event::ActionUnavailable {
        action: sync,
        code: Code::WriteSyncRunning,
        params: Params::new(),
    });
    let html = page("sync-running", fixture, ui_of(&application()));
    in_order(
        &html,
        &["Argo CD exécute déjà une opération", "puis réessayez"],
    );
}
