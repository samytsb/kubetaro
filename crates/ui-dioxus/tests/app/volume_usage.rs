//! How full the volumes of the claims are, rendered headless with dioxus-ssr: the two columns of
//! their list and the word over it, the first section of the detail with its curve, and a volume
//! nearly full among the problems (M19 to M25 and I3 of `docs/behaviour.md`).
//!
//! With `KD_DIOXUS_DUMP_DIR` the pages are written, in both lights.

use dioxus::prelude::*;

use kd_api::codes::{Params, param};
use kd_api::volume_usage::{Forecast, Unmeasured, VolumeUse, VolumesState};
use kd_api::{Code, OverviewRange};
use kd_catalog::{Catalog, Locale};
use kd_tokens::room::Light;
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::fixture::fleet::dump_page_at;
use kd_ui_dioxus::fixture::volume_usage::{claim, claims, curve, issue, without_prometheus};
use kd_ui_dioxus::source::{Fixture, Source};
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

/// Renders the page twice, as the clock does each second; the no-break spaces are spaces.
fn render_in(
    name: &str,
    (fixture, mut ui): (Fixture, UiState),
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
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    let html = dioxus_ssr::render(&dom);
    dom.mark_all_dirty();
    dom.render_immediate_to_vec();
    assert_eq!(dioxus_ssr::render(&dom), html, "{name}, drawn again");
    for wrong in ["volume_fill.", "usage_history.", "column.", "NaN"] {
        assert!(!html.contains(wrong), "{name} shows {wrong}");
    }
    dump_page_at(name, &html, &catalog, window);
    html.replace('\u{a0}', " ")
}

fn render(name: &str, page: (Fixture, UiState)) -> String {
    render_in(name, page, Locale::Fr, WINDOW)
}

fn dark((fixture, mut ui): (Fixture, UiState)) -> (Fixture, UiState) {
    ui.light.system = Light::Night;
    (fixture, ui)
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

/// The detail of the volume nearly full, over `range`.
fn postgres(range: OverviewRange) -> (Fixture, UiState) {
    claim("payments", "data-postgres-0", range)
}

/// What was measured of a claim of the fixtures.
fn volume_of(page: &(Fixture, UiState)) -> VolumeUse {
    let volumes = page.0.data.volumes.as_ref().expect("the volumes");
    let claim = volumes.claim.as_ref().expect("a claim");
    claim.volume.expect("a volume")
}

#[test]
fn the_list_shows_how_full_each_volume_is_and_when_it_will_be() {
    let html = render("volumes-list", claims());
    assert!(html.contains(">Occupation<") && html.contains(">Plein dans<"));
    assert!(html.contains("occupation ↓"), "the fullest first");
    // Between the status and the volume.
    let place = |label: &str| html.find(&format!("title=\"{label}\"")).expect("a header");
    assert!(place("Status") < place("Occupation"));
    assert!(place("Occupation") < place("Plein dans"));
    assert!(place("Plein dans") < place("Volume"));

    assert!(html.contains(">94,2 / 100 Gi</span><b>94 %</b>"));
    assert!(html.contains(">≈ 3 jours<") && html.contains(">≈ 31 heures<"));
    // Out of files with room left: the files are told.
    assert!(html.contains(">1,2 / 1,3 M inodes</span><b>91 %</b>"));
    assert_eq!(count(&html, "vol-cell near"), 2, "from 90 % on");
    assert_eq!(count(&html, "cell num use vol-cell"), 11);
    // Not measured: a dash and why, never a zero.
    assert_eq!(count(&html, "use-bar none"), 3);
    assert!(!html.contains("<b>0 %</b>"));
    for why in [
        "aucun Pod en cours ne monte ce volume",
        "ce claim n'a pas encore de volume",
        "son stockage ne donne pas ce chiffre",
    ] {
        assert!(html.contains(&why.replace('\'', "&#39;")), "{why}");
    }
    assert!(html.contains("Mesure le disque entier"));
    assert!(html.contains("Plein dans 3 jours environ, au rythme des dernières 24 h"));
    assert!(!html.contains("vol-word"), "nothing more to say");

    render("volumes-list-night", dark(claims()));
    for locale in Locale::ALL {
        let name = format!("volumes-list-small-{locale}");
        let html = render_in(&name, claims(), locale, SMALL);
        assert!(count(&html, "vol-cell near") == 2, "{locale}");
    }
}

#[test]
fn without_a_prometheus_the_list_has_one_quiet_word_and_no_column() {
    let html = render("volumes-none", without_prometheus(claims()));
    assert!(!html.contains("vol-cell") && !html.contains(">Plein dans<"));
    assert!(html.contains("Occupation des volumes : <span class=\"k\">choisir un Prometheus…"));

    let said = |state: VolumesState| {
        let (mut fixture, ui) = without_prometheus(claims());
        let (picked, _) = claims();
        fixture.data.volumes = picked.data.volumes;
        fixture.data.volumes.as_mut().expect("the volumes").state = state;
        let ui = UiState {
            prometheus: Some(kd_ui_dioxus::fixture::usage_history::prometheus()),
            ..ui
        };
        render("volumes-word", (fixture, ui))
    };
    // Nothing in the namespaces picked: a dash each, and no word on the Prometheus.
    let html = said(VolumesState::Read {
        at: fixture::NOW,
        none_measured: false,
    });
    assert!(html.contains("vol-cell") && !html.contains("vol-word"));
    let html = said(VolumesState::Read {
        at: fixture::NOW,
        none_measured: true,
    });
    assert!(!html.contains("vol-cell"), "no empty column");
    assert!(html.contains("non mesurée par ce Prometheus"));
    assert!(html.contains("kubelet_volume_stats_*"));
    let html = said(VolumesState::Failed {
        code: Code::UsageHistoryTimeout,
        params: Params::from([(param::NAME.to_string(), "monitoring/prom:9090".to_string())]),
    });
    assert!(html.contains("Prometheus illisible"));
    let html = said(VolumesState::Reading);
    assert!(!html.contains("vol-word") && !html.contains("vol-cell"));
}

#[test]
fn the_detail_says_how_full_when_and_draws_the_curve_under_its_size() {
    let html = render("volumes-detail", postgres(OverviewRange::Week));
    assert!(html.contains("<p class=\"vol-now near\"><b>94 %</b>"));
    assert!(html.contains("94,2 Gi utilisés sur 100 Gi, reste 5,8 Gi"));
    assert!(html.contains(
        "<p class=\"vol-when\">Plein dans 3 jours environ, au rythme des dernières 24 h</p>"
    ));
    assert_eq!(count(&html, "class=\"plot\" role=\"img\""), 1, "one chart");
    // The size is the solid line, under a little air.
    assert!(html.contains("class=\"limit\" d=\"M0 7.4H1000\""));
    assert!(html.contains("Taille <b>100 Gi</b>"));
    assert!(html.contains("Inodes <b>848 k sur 6,6 M (13 %)</b>"));
    // It is not the section of the CPU and memory.
    assert!(!html.contains(">Consommation<"));
    // In the main column, beside the Pod that mounts it.
    let place = |text: &str| html.find(text).expect(text);
    assert!(place("class=\"ov-main\"") < place("vol-now"));
    assert!(place("vol-now") < place("class=\"ov-side\""));
    assert!(html.contains(">postgres-0<"));
    render("volumes-detail-night", dark(postgres(OverviewRange::Week)));
    render("volumes-detail-day", postgres(OverviewRange::Day));
    for locale in Locale::ALL {
        let name = format!("volumes-detail-small-{locale}");
        render_in(&name, postgres(OverviewRange::Day), locale, SMALL);
    }

    // `t`: the same as a table, the last one first, on the number told.
    let (fixture, mut ui) = postgres(OverviewRange::Day);
    let detail = ui.detail.as_mut().expect("a detail");
    detail.usage.table = true;
    let html = render("volumes-detail-table", (fixture, ui));
    assert_eq!(count(&html, "class=\"plot\""), 0);
    let last = html.find("<td>94,2 Gi</td><td>94 %</td>").expect("now");
    assert!(
        html.find("<td>92,3 Gi</td>")
            .is_none_or(|before| before > last)
    );
}

/// "Plein dans 3 jours" and the curve of the same page say the same: what the curve gains in its
/// last 24 hours fills what is left in the time told.
#[test]
fn the_time_told_is_the_one_the_curve_gives() {
    for name in [
        ("payments", "data-postgres-0"),
        ("monitoring", "prometheus-k8s-db-0"),
    ] {
        for range in [OverviewRange::Day, OverviewRange::Week] {
            let page = claim(name.0, name.1, range);
            let volume = volume_of(&page);
            let meter = volume.meter().expect("numbers");
            let Some(Forecast::In { hours, .. }) = meter.forecast else {
                panic!("{name:?} has a date");
            };
            let points = curve(meter, range);
            let last = points.last().expect("a curve");
            let before = points
                .iter()
                .find(|point| last.at - point.at <= 24 * 3_600_000)
                .expect("a day");
            let gained = last.used as f64 - before.used as f64;
            let days = (last.at - before.at) as f64 / 86_400_000.0;
            let left = meter.bytes().expect("a size").left() as f64;
            let told = f64::from(hours) / 24.0;
            let drawn = left / (gained / days);
            assert!(
                (drawn / told - 1.0).abs() < 0.05,
                "{name:?} {range:?}: {drawn} {told}"
            );
            // It never goes over the number written, and ends there.
            assert!(points.iter().all(|point| point.used <= meter.used));
        }
    }
}

#[test]
fn the_detail_says_what_is_not_measured() {
    let html = render(
        "volumes-detail-inodes",
        claim("web", "uploads", OverviewRange::Week),
    );
    assert!(html.contains("<b>91 %</b>"));
    assert!(html.contains("1,2 M inodes utilisés sur 1,3 M, reste 119 k"));
    assert!(html.contains("À court d&#39;inodes dans 31 heures environ"));
    // The curve is the one of the bytes, and says so.
    assert!(html.contains("<span class=\"nm\">Espace</span><b>7,4 Gi (37 %)</b>"));

    let shared = claim("tools", "shared-files", OverviewRange::Day);
    let html = render("volumes-detail-shared", shared);
    assert!(html.contains("Mesure le disque entier, partagé avec d&#39;autres volumes</p>"));

    let idle = claim("batch", "backup-2026-11", OverviewRange::Day);
    assert_eq!(
        volume_of(&idle),
        VolumeUse::Unmeasured {
            why: Unmeasured::Unmounted
        }
    );
    let html = render("volumes-detail-unmounted", idle);
    assert!(html.contains("aucun Pod en cours ne monte ce volume</p>"));
    assert_eq!(count(&html, "class=\"plot\""), 0);
    assert!(!html.contains("vol-now"), "no number, no zero");

    let none = without_prometheus(postgres(OverviewRange::Day));
    let html = render("volumes-detail-none", none);
    assert!(html.contains("Seul un Prometheus sait"));
    assert!(!html.contains("class=\"use-range\"") && !html.contains("class=\"plot\""));

    // A refusal: what to do, once.
    let (mut fixture, ui) = postgres(OverviewRange::Day);
    let params = Params::from([(param::NAME.to_string(), "monitoring/prom:9090".to_string())]);
    let failed = (Code::UsageHistoryTimeout, params.clone());
    fixture.data.usage_history.as_mut().expect("a past").failed = Some(failed);
    let volumes = fixture.data.volumes.as_mut().expect("the volumes");
    volumes.state = VolumesState::Failed {
        code: Code::UsageHistoryTimeout,
        params,
    };
    let html = render("volumes-detail-failed", (fixture, ui));
    assert_eq!(count(&html, "class=\"prom-refusal\""), 1);
    assert!(html.contains("<b>94 %</b>"), "what was read before stays");
}

#[test]
fn a_volume_nearly_full_is_among_the_problems() {
    let mut list = fixture::issue_list();
    let full = issue("payments", "data-postgres-0");
    let id = full.id.clone();
    list.open.insert(2, full);
    list.counts.needs_attention += 1;
    let mut fixture = fixture::issues_view();
    fixture.data.issues = Some(Box::new(list.clone()));
    let mut ui = fixture::issues_ui();
    kd_ui_dioxus::issues::reconcile(&mut ui, Some(&list));
    ui.issues.selected = Some(id);
    let html = render("volumes-problem", (fixture, ui));
    assert!(html.contains("data-postgres-0 est plein à 94 %"));
    assert!(html.contains("94,2 / 100 Gi"), "the amounts, in the pane");
}
