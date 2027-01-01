//! Timings of the command palette on a synthesized index of 50 000 Pods. Ignored by
//! default; run in a release build:
//!
//! ```text
//! cargo test --offline --locked --release --test app palette_timing:: -- --ignored --nocapture
//! ```
//!
//! It prints: the palette opened to its first render (the whole window rendered with
//! the palette open, as the first frame after ⌘K), and for each keystroke of a few
//! queries the match alone and the window re-rendered in place (match, rows and diff).
//! In a release build each keystroke must stay under one frame (16 ms).

use std::time::{Duration, Instant};

use dioxus::dioxus_core::ScopeId;
use dioxus::prelude::*;
use kd_api::rows::Severity;
use kd_api::{Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_shell::palette::{PaletteCell, PaletteEntry, PaletteIndex};
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::matcher;
use kd_ui_dioxus::palette::{PaletteMode, RESOURCE_LIMIT, open_palette, set_query};
use kd_ui_dioxus::source::Source;
use kd_ui_dioxus::state::UiState;
use kd_ui_dioxus::ui::{App, AppContext};

/// One frame.
const FRAME: Duration = Duration::from_millis(16);

/// The Pods of the index.
const POD_COUNT: usize = 50_000;

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

/// 50 000 Pods named as a cluster names them (`<deployment>-<hash>-<suffix>`), over a
/// few namespaces and deployments, so that the queries below (`db-cred`, `api-7`,
/// `checkout`) find some and miss others; a few are failing or warning.
fn index() -> PaletteIndex {
    const NAMESPACES: [&str; 6] = [
        "checkout",
        "payments",
        "analytics",
        "search",
        "batch",
        "platform",
    ];
    const DEPLOYMENTS: [&str; 8] = [
        "api",
        "checkout-web",
        "db-credentials-sync",
        "worker",
        "frontend",
        "ingest",
        "cache",
        "search-indexer",
    ];
    let entries = (0..POD_COUNT)
        .map(|index| {
            let namespace = NAMESPACES[index % NAMESPACES.len()];
            let deployment = DEPLOYMENTS[(index / NAMESPACES.len()) % DEPLOYMENTS.len()];
            let hash = (index * 7_919) % 0xf_ffff;
            let name = format!("{deployment}-{hash:05x}-{:05}", index % 100_000);
            let (state, severity) = match index % 97 {
                0 => ("CrashLoopBackOff", Severity::Failing),
                1..=3 => ("0/1", Severity::Warning),
                _ => ("Running", Severity::Healthy),
            };
            PaletteEntry::new(
                ObjectKey::namespaced(Kind::Pod, namespace, &name),
                state.to_string(),
                severity,
            )
        })
        .collect();
    PaletteIndex {
        revision: 1,
        entries,
    }
}

#[test]
#[ignore = "timing: run in a release build with --ignored --nocapture"]
fn palette_open_and_keystrokes_on_50_000_pods() {
    let index = index();
    let pods = index
        .entries
        .iter()
        .filter(|entry| entry.key.kind == Kind::Pod)
        .count();
    println!("index: {} entries ({pods} Pods)", index.entries.len());
    assert_eq!(pods, POD_COUNT);

    let mut fixture = fixture::screen_two();
    fixture.palette = PaletteCell::with_index(index.clone());

    // ⌘K to the first frame: the whole window with the palette open.
    let opened = Instant::now();
    let mut initial = UiState::default();
    let _ = open_palette(&mut initial, PaletteMode::Search);
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: Catalog::english_utc(),
        preferences: None,
        initial,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    let _ = dom.rebuild_to_vec();
    let first_render = opened.elapsed();
    println!("open to first render: {:.2} ms", millis(first_render));

    let mut state: Signal<UiState> = dom.in_scope(ScopeId::APP, consume_context);
    let mut worst_match = Duration::ZERO;
    let mut worst_keystroke = Duration::ZERO;
    for query in ["db-cred", "api-7", "checkout", "zzq", "xk9"] {
        let mut line = format!("{query:>9}:");
        for end in 1..=query.len() {
            let typed = &query[..end];
            let normalized = matcher::normalize(typed);
            let started = Instant::now();
            let found = matcher::best(&index.entries, &normalized, RESOURCE_LIMIT);
            let matched = started.elapsed();
            let started = Instant::now();
            dom.in_runtime(|| state.with_mut(|ui| set_query(ui, typed.to_string())));
            dom.mark_dirty(ScopeId::APP);
            let _ = dom.render_immediate_to_vec();
            let keystroke = started.elapsed();
            worst_match = worst_match.max(matched);
            worst_keystroke = worst_keystroke.max(keystroke);
            line.push_str(&format!(
                " {typed}={:.2}/{:.2} ms ({} found)",
                millis(matched),
                millis(keystroke),
                found.len()
            ));
        }
        println!("{line}");
    }
    println!(
        "per keystroke, worst: match {:.2} ms, match + rows + re-render {:.2} ms",
        millis(worst_match),
        millis(worst_keystroke)
    );
    if !cfg!(debug_assertions) {
        assert!(worst_match < FRAME, "{worst_match:?}");
        assert!(worst_keystroke < FRAME, "{worst_keystroke:?}");
    }
}
