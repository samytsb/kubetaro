//! Rules R1 to R7 of `docs/behaviour.md`, on headless renders
//! of the app (dioxus-ssr) and on the pure helpers behind them. The keyboard side of R2
//! and R3 is in `tests/app/keyboard.rs`; the flags of R7 in `src/cli.rs`.

use std::time::{Duration, Instant};

use dioxus::prelude::*;
use kd_api::{Kind, ObjectKey};
use kd_catalog::Catalog;
use kd_ui_dioxus::chain::ChainFocus;
use kd_ui_dioxus::fixture;
use kd_ui_dioxus::keys::open_picker;
use kd_ui_dioxus::page::{APP_CSS, stylesheet};
use kd_ui_dioxus::source::{Fixture, Source};
use kd_ui_dioxus::state::UiState;
use kd_ui_dioxus::ui::{App, AppContext, WashTracker};

/// No-break space, as the catalog writes it before `?`.
const NBSP: char = '\u{a0}';

/// Renders the app once, headless, on `fixture` with `ui` as the start state.
fn render(fixture: Fixture, ui: UiState) -> String {
    render_in(fixture, ui, Catalog::french_utc())
}

/// [`render`] in the language of `catalog`.
fn render_in(fixture: Fixture, ui: UiState, catalog: Catalog) -> String {
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog,
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

fn multi_start() -> ObjectKey {
    ObjectKey::namespaced(Kind::Pod, "payments", fixture::MULTI_START_POD)
}

/// The Pods screen with the multi-track chain open.
fn multi_track(change: impl FnOnce(&mut UiState)) -> String {
    let mut ui = fixture::pod_chain_ui(&multi_start());
    change(&mut ui);
    render(
        fixture::screen_two_with_chain(fixture::multi_track_pod_chain()),
        ui,
    )
}

/// The element that starts at `marker` up to the end of its opening tag.
fn opening_tag<'a>(html: &'a str, marker: &str) -> &'a str {
    let start = html
        .find(marker)
        .unwrap_or_else(|| panic!("{marker} missing"));
    let start = html[..start].rfind('<').unwrap_or(start);
    let end = html[start..]
        .find('>')
        .map_or(html.len(), |end| start + end);
    &html[start..end]
}

/// The declarations of the stylesheet rule that starts a line with `selector`, up to its
/// closing brace.
fn css_rule(selector: &str) -> &'static str {
    let start = APP_CSS
        .find(&format!("\n{selector} {{"))
        .unwrap_or_else(|| panic!("{selector} missing"));
    let end = APP_CSS[start..]
        .find('}')
        .map_or(APP_CSS.len(), |end| start + end);
    &APP_CSS[start..end]
}

// ------------------------------------------------------------------ R1

#[test]
fn r1_a_long_raw_message_is_clamped_with_its_full_text_in_a_tooltip() {
    // The raw box is drawn on the cause only (R1, R9): the long kubelet message of the
    // multi-track start, carried by its cause here.
    let mut chain = fixture::multi_track_pod_chain();
    let start = chain.nodes[2].clone();
    chain.nodes[0].raw_message = start.raw_message.clone();
    chain.nodes[0].condition_reason = start.condition_reason.clone();
    chain.nodes[0].message_at = start.message_at;
    let html = render(
        fixture::screen_two_with_chain(chain),
        fixture::pod_chain_ui(&multi_start()),
    );
    // The cause: head line from the condition reason with the time, the message, and
    // the tooltip with the full message only.
    assert!(html.contains("class=\"raw clamped\""));
    assert!(html.contains(">CreateContainerConfigError · 21:43<"));
    let tip = html.find("class=\"tip raw-tip").expect("a tooltip");
    let tip_text = &html[tip..tip + 1_200];
    let tip_end = tip_text.find("</div>").unwrap_or(tip_text.len());
    assert!(!tip_text[..tip_end].contains("CreateContainerConfigError · 21:43"));
    assert!(tip_text.contains("arn:aws:secretsmanager:eu-west-1:123456789012:secret:"));
    assert!(tip_text.contains("reference is made optional"));
    // Styled by the stack, never a native tooltip.
    assert!(!opening_tag(&html, "class=\"raw clamped\"").contains("title="));
    assert!(html.contains("role=\"tooltip\""));
    assert_eq!(html.matches("class=\"raw").count(), 1, "one box: the cause");
}

#[test]
fn r1_the_raw_message_of_another_node_is_its_styled_tooltip() {
    // The multi-track start Pod is not the cause: its long message is no box but the
    // tooltip of its node (head line and message), never a title attribute.
    let html = multi_track(|_| {});
    assert!(!html.contains("class=\"raw"));
    let node = opening_tag(&html, "has-raw");
    assert!(node.contains("node reveal crit start"), "{node}");
    assert!(!node.contains("title="));
    let tip = html.find("class=\"tip node-tip").expect("a node tooltip");
    let tip_text = &html[tip..];
    let tip_text = &tip_text[..tip_text.find("</div>").unwrap_or(tip_text.len())];
    assert!(tip_text.contains("role=\"tooltip\""));
    assert!(tip_text.contains("<b>CreateContainerConfigError · 21:43</b>"));
    assert!(tip_text.contains("arn:aws:secretsmanager:eu-west-1:123456789012:secret:"));
    let rule = |selector: &str| APP_CSS.contains(selector);
    assert!(rule(
        ".node.has-raw .body:hover .node-tip { display: flex; }"
    ));
}

#[test]
fn r1_a_short_raw_message_has_no_tooltip_and_no_title() {
    let fixture = fixture::screen_two_with_chain(fixture::s1_pod_chain());
    let start = ObjectKey::namespaced(Kind::Pod, "checkout", fixture::S1_START_POD);
    let html = render(fixture, fixture::pod_chain_ui(&start));
    assert!(html.contains("class=\"raw\""));
    assert!(!html.contains("raw clamped"));
    assert!(!html.contains("raw-tip"));
    for marker in ["class=\"raw\"", "class=\"raw neutral\""] {
        if html.contains(marker) {
            assert!(!opening_tag(&html, marker).contains("title="));
        }
    }
    // The first line is the condition reason when the core knows it, else the state.
    assert!(html.contains(&format!(">{} · 18:31<", fixture::STORE_REASON)));
    assert!(html.contains(&format!(">{}<", fixture::POD_REASON)));
}

#[test]
fn r1_the_head_line_falls_back_to_the_node_state() {
    let mut chain = fixture::s1_pod_chain();
    chain.nodes[0].condition_reason = None;
    let fixture = fixture::screen_two_with_chain(chain);
    let start = ObjectKey::namespaced(Kind::Pod, "checkout", fixture::S1_START_POD);
    let html = render(fixture, fixture::pod_chain_ui(&start));
    assert!(html.contains(">store en erreur · 18:31<"));
}

#[test]
fn r1_the_stylesheet_wraps_inside_tokens_and_clamps_to_six_lines() {
    let rule = css_rule;
    let message = rule(".raw .msg");
    assert!(
        message.contains("-webkit-line-clamp: 5"),
        "5 lines under the head"
    );
    assert!(message.contains("overflow-wrap: anywhere"));
    let head = rule(".raw .cond");
    assert!(head.contains("white-space: nowrap"), "the head is one line");
    assert!(APP_CSS.contains(".raw.clamped:hover .raw-tip { display: flex; }"));
    // The tooltip has the popped surface.
    assert!(rule(".tip").contains("background: var(--pop)"));
}

/// A red button shows the focus with the ring of every other one: a rule of its own would
/// have to draw another.
#[test]
fn a_red_button_keeps_the_ring_of_the_focus() {
    assert!(css_rule(":focus-visible").contains("outline: var(--focus-ring-width) solid"));
    assert!(!APP_CSS.contains("\n.btn.danger:focus-visible"));
}

/// `step` and `path` are also names of other parts (the words of the sentence of the cause,
/// the path of a changed field, a line of a chart): the trace draws its steps alone.
#[test]
fn the_rules_of_the_trace_reach_its_steps_only() {
    for bare in ["\n.step {", "\n.step:not(", "\n.path {"] {
        assert!(!APP_CSS.contains(bare), "{bare}");
    }
    assert!(css_rule(".trace.across > .step").contains("padding-top: 30px"));
}

// ------------------------------------------------------------------ R2

#[test]
fn r2_other_leads_are_folded_by_default() {
    let html = multi_track(|_| {});
    assert!(html.contains(">Autres pistes (2)<"));
    assert!(html.contains("aria-expanded=\"false\""));
    assert!(!html.contains("other-row"));
}

#[test]
fn r2_open_other_leads_are_compact_rows_in_tracks_order() {
    let html = multi_track(|ui| {
        ui.chain.other_leads_open = true;
        ui.chain.cursor = Some(ChainFocus::OtherTrack(2));
    });
    assert!(html.contains("class=\"others open\""));
    let registry = html
        .find(">Secret</span><span class=\"mono\">payments/regcred<")
        .expect("the registry lead");
    let forbidden = html
        .find(">SecretStore</span><span class=\"mono\">payments/vault-backend<")
        .expect("the 403 lead");
    assert!(registry < forbidden, "tracks order");
    // Rule sentences from the catalog, with the params of the cause.
    assert!(html.contains(">Le Secret d&#39;accès au registre (imagePullSecrets) est en cause<"));
    assert!(html.contains(&format!(
        ">Lecture refusée (403){NBSP}: get secretstores, piste probable<"
    )));
    // Severity dots; "piste probable" on the probable track only.
    assert_eq!(html.matches("class=\"sev warn\"").count(), 2);
    let second_row = &html[forbidden..];
    assert!(second_row.contains("class=\"tag prob\">piste probable<"));
    assert_eq!(
        html[registry..forbidden]
            .matches("class=\"tag prob\"")
            .count(),
        0
    );
    // No full nodes or edges for the other tracks: two rows only.
    let rows = html.matches("class=\"other-row\"").count()
        + html.matches("class=\"other-row sel\"").count();
    assert_eq!(rows, 2);
    // The keyboard focus is on the second row.
    let focused = opening_tag(&html, "class=\"other-row sel\"");
    assert!(focused.contains("aria-current=\"true\""));
    assert!(html.find("other-row sel").unwrap() > registry);
}

#[test]
fn r2_the_header_shows_the_keyboard_focus() {
    let html = multi_track(|ui| ui.chain.cursor = Some(ChainFocus::OtherLeads));
    assert!(html.contains("class=\"others sel\""));
    assert!(!html.contains("node reveal crit sel"), "one focus only");
}

// ------------------------------------------------------------------ R4

#[test]
fn r4_reduce_motion_is_a_live_media_query() {
    let css = stylesheet(None, &kd_tokens::font_plan());
    let start = css
        .find("@media (prefers-reduced-motion: reduce)")
        .expect("the media query");
    let block = &css[start..];
    for token in [
        "--dur-status-wash: 0ms",
        "--dur-chain-reveal: 0ms",
        "--dur-panel: 0ms",
    ] {
        assert!(block.contains(token), "{token} missing under reduce motion");
    }
    // The movements read the tokens, so the query applies while the app runs.
    assert!(APP_CSS.contains("animation: status-wash var(--dur-status-wash)"));
    assert!(APP_CSS.contains("animation: chain-reveal var(--dur-chain-reveal)"));
}

// ------------------------------------------------------------------ R5

#[test]
fn r5_the_wash_plays_once_per_change() {
    let key = ObjectKey::namespaced(Kind::Pod, "web", "api-0");
    let mut wash = WashTracker::default();
    let start = Instant::now();
    let at = |millis: u64| start + Duration::from_millis(millis);
    let frame = |wash: &mut WashTracker, status: Option<&str>, millis: u64| {
        wash.begin_frame();
        let washed = status.map(|status| wash.observe(&key, status, at(millis)));
        wash.end_frame();
        washed
    };
    assert_eq!(
        frame(&mut wash, Some("Running"), 0),
        Some(false),
        "first sight"
    );
    assert_eq!(frame(&mut wash, Some("Running"), 100), Some(false));
    // A change: the row washes while it stays on screen, for the wash duration.
    assert_eq!(frame(&mut wash, Some("CrashLoopBackOff"), 200), Some(true));
    assert_eq!(frame(&mut wash, Some("CrashLoopBackOff"), 300), Some(true));
    // Scrolled out, then back while the wash would still run: it does not replay.
    assert_eq!(frame(&mut wash, None, 350), None);
    assert_eq!(frame(&mut wash, Some("CrashLoopBackOff"), 400), Some(false));
    assert_eq!(frame(&mut wash, Some("CrashLoopBackOff"), 500), Some(false));
    // A new change plays again, once.
    assert_eq!(frame(&mut wash, Some("Running"), 600), Some(true));
    assert_eq!(
        frame(&mut wash, Some("Running"), 1_300),
        Some(false),
        "600 ms later"
    );
}

// ------------------------------------------------------------------ R6

#[test]
fn r6_the_chain_panel_strings() {
    // The header is the cause as a sentence (the sentence of the cause banner), no lede.
    let html = multi_track(|_| {});
    assert!(html.contains("class=\"why-title\""));
    assert!(!html.contains("Cause trouvée en suivant"), "no lede");
    assert!(html.contains("class=\"more\">1 masqué<"));
    assert!(html.contains("class=\"tag start\">Départ · +1 Pod<"));
    assert!(html.contains(
        "<span class=\"open-label\">Ouvrir l&#39;ExternalSecret</span><span class=\"kbd\">↵</span>"
    ));
    // The name of a longer kind is cut in the pane: the tooltip has the whole of it.
    assert!(html.contains("title=\"Ouvrir l&#39;ExternalSecret\""));

    // S1 from a Pod: 2 siblings hidden, the store opens.
    let fixture = fixture::screen_two_with_chain(fixture::s1_pod_chain());
    let start = ObjectKey::namespaced(Kind::Pod, "checkout", fixture::S1_START_POD);
    let html = render(fixture, fixture::pod_chain_ui(&start));
    assert!(!html.contains("Cause trouvée en suivant"), "no lede");
    assert!(html.contains("class=\"more\">2 masqués<"));
    assert!(html.contains("class=\"tag start\">Départ · +2 Pods<"));
    assert!(html.contains(">Ouvrir le SecretStore<"));

    // Unfolded, the group says nothing is hidden.
    let fixture = fixture::screen_two_with_chain(fixture::s1_pod_chain());
    let mut ui = fixture::pod_chain_ui(&start);
    ui.chain.expanded_groups.insert(0);
    assert!(!render(fixture, ui).contains("masqué"));
}

#[test]
fn r6_the_s4_title_has_no_mono_part() {
    let chain = fixture::s4_pod_chain();
    let start = chain.start.clone();
    let html = render(
        fixture::screen_two_with_chain(chain),
        fixture::pod_chain_ui(&start),
    );
    // The header is the cause (a warning track: "À surveiller"); the title of a Pod
    // that is Ready with a warning stays the title of the copied chain.
    assert!(html.contains("<span class=\"sev warn\""));
    assert!(html.contains(">À surveiller · depuis 18:31<"));
    assert!(html.contains("class=\"why-title\""));
    assert!(html.contains(">Ouvrir le SecretStore<"));
    let catalog = Catalog::french_utc();
    let markdown = catalog.chain_markdown(&fixture::s4_pod_chain(), None, fixture::ESO_NOW);
    assert!(markdown.starts_with("### Ce Pod est Ready, avec un avertissement\n"));
}

/// A chain without a track has no lede. In the Why tab of the drawer of its start, it
/// offers no "Ouvrir" either: the drawer already shows that object.
#[test]
fn r6_a_chain_without_track_has_no_lede_and_no_open_of_its_own_drawer() {
    let healthy = fixture::healthy_external_secret_chain();
    let ui = UiState {
        screen: kd_ui_dioxus::state::Screen::ExternalSecrets,
        ..fixture::pod_chain_ui(&healthy.start)
    };
    let mut fixture = fixture::eso_view();
    fixture.data.chain = Some(Box::new(healthy));
    let html = render(fixture, ui);
    assert!(html.contains("class=\"why-actions\""));
    assert!(!html.contains("lede-text"));
    assert!(!html.contains("open-label"));
}

#[test]
fn r6_the_main_bar_title_and_no_key_hint_strip_on_the_lists() {
    let mut ui = fixture::eso_ui();
    ui.detail = None;
    let eso = render(fixture::eso_view(), ui);
    let pods = render(fixture::screen_two(), UiState::default());
    // The main bar: the title of the screen and its object count (no page head).
    assert!(eso.contains("<h1>External Secrets</h1><span class=\"count\">64</span>"));
    assert!(pods.contains(&format!(
        "<h1>Pods</h1><span class=\"count\">49{NBSP}870</span>"
    )));
    // No key-hint strip over a list; the keys are on the buttons (the `/` of the filter
    // field) and in the shortcuts sheet.
    for html in [&eso, &pods] {
        assert!(!html.contains("class=\"hints\""));
        assert!(!html.contains(">naviguer<"));
        assert!(html.contains("<span class=\"kbd\">/</span>"));
    }
    assert!(!pods.contains("<p>"), "no page subtitle");
}

#[test]
fn r6_the_picker_sub_line_groups_and_footer() {
    let fixture = fixture::screen_two();
    let mut ui = UiState::default();
    let _ = open_picker(
        &mut ui,
        kd_ui_dioxus::picker::default_highlight(&fixture.contexts),
    );
    let html = render(fixture, ui);
    // The picker fills the main panel: no popover, no column header, no main bar.
    assert!(!html.contains("class=\"popover\"") && !html.contains("pop-head"));
    assert!(!html.contains("class=\"mainbar"));
    assert!(html.contains(">Ouvrir un cluster<"));
    // Where the contexts come from (the paths in a tooltip), and what is open.
    assert!(
        html.contains(
            "12 contextes dans <span class=\"files\" tabindex=\"0\">2 fichiers kubeconfig"
        )
    );
    assert!(html.contains("<span>~/.kube/config</span><span>~/.kube/lab.yaml</span>"));
    assert!(html.contains("<span class=\"mono\">kind-kwok-bench</span> est ouvert."));
    // Recent (opened before), then Others.
    let recent = html.find(">Récents<").expect("Recent");
    let others = html.find(">Autres<").expect("Others");
    assert!(recent < others);
    let foot = html.find("class=\"wft\"").expect("a footer");
    let footer = &html[foot..];
    assert!(
        footer.contains("<span class=\"kbd\">↑</span><span class=\"kbd\">↓</span>naviguer</span>")
    );
    assert!(footer.contains("<span class=\"kbd\">↵</span>ouvrir</span>"));
    // Two hints only: no ⌘E.
    assert!(!footer.contains("<span class=\"kbd\">E</span>"));
    assert!(footer.contains(">Ouvrir un fichier kubeconfig…<"));
}

// ------------------------------------------------- shared chain tones, R3 group header

#[test]
fn the_s4_store_heading_a_warning_track_is_red_as_in_the_reference() {
    // The S4 chain: the cause, two links and the start, in their tones.
    let chain = fixture::s4_pod_chain();
    let ui = fixture::pod_chain_ui(&chain.start);
    let html = render(fixture::screen_two_with_chain(chain), ui);
    let classes: Vec<&str> = html
        .match_indices("class=\"node reveal ")
        .map(|(at, _)| {
            let rest = &html[at + "class=\"".len()..];
            &rest[..rest.find('"').unwrap_or(rest.len())]
        })
        .collect();
    assert_eq!(
        classes,
        vec![
            "node reveal crit cause",
            "node reveal crit link has-raw",
            "node reveal warn link",
            "node reveal ok start sel",
        ]
    );
    // The filled amber dot is gone from the stylesheet: only a red cause is filled.
    assert!(!APP_CSS.contains(".node.cause.warn"));
    assert!(APP_CSS.contains(
        ".node.cause.crit .pt { border-color: var(--critical); background: var(--critical);"
    ));
}

#[test]
fn r3_a_sibling_group_header_shows_the_keyboard_focus() {
    let chain = fixture::s1_pod_chain();
    let group = chain.groups[0].id;
    let mut ui = fixture::pod_chain_ui(&chain.start);
    ui.chain.cursor = Some(ChainFocus::Group(group));
    let html = render(fixture::screen_two_with_chain(chain), ui);
    let header = opening_tag(&html, "class=\"ghead");
    assert!(header.contains("class=\"ghead sel\""), "{header}");
    assert!(header.contains("aria-current=\"true\""), "{header}");
    assert!(!html.contains("node reveal crit sel"), "one focus only");
    assert!(APP_CSS.contains(".ghead.sel"));
}

// ------------------------------------------------- the end of the scrolled "Why?"

#[test]
fn the_why_scroller_fades_its_last_24_px_above_the_actions() {
    // One opacity mask on the one scroller of the "Why?": a token colour stop, no
    // literal, the fade as tall as the end padding (--space-6, chain::WHY_FADE).
    let scroller = css_rule(".why-scroll");
    assert!(
        scroller.contains(
            "mask-image: linear-gradient(to bottom, var(--app) calc(100% - var(--space-6)), transparent);"
        ),
        "{scroller}"
    );
    assert!(!scroller.contains('#'), "no colour literal: {scroller}");
    assert_eq!(kd_ui_dioxus::chain::WHY_FADE, kd_tokens::layout::SPACE_6);
    assert!(APP_CSS.contains("\n.why-scroll > :last-child { margin-bottom: 0; }"));
    // The Why tab of the drawer and the issue pane end their content 24 px above the
    // fade.
    for selector in [
        ".chain.inline .why-scroll",
        ".pchain > .chain.inpane .why-scroll",
        ".ipane .pchain > .chain.inpane .why-scroll",
    ] {
        let rule = css_rule(selector);
        let start = rule.find("padding: ").expect("a padding") + "padding: ".len();
        let padding = &rule[start..start + rule[start..].find(';').expect("its end")];
        // Three or four values: the bottom one is the third.
        let values: Vec<&str> = padding.split_whitespace().collect();
        assert!(values.len() >= 3, "{selector}: {padding}");
        assert_eq!(values[2], "var(--space-6)", "{selector}: {padding}");
    }
    // Only the scroller is masked: never the actions row, "Copied", the menu or the body.
    // The one other mask of the app is the list of the sidebar, over its foot.
    assert!(css_rule(".side-nav").contains("mask-image: "));
    assert_eq!(APP_CSS.matches("mask-image").count(), 2);
}

// ------------------------------------------------- the label column of long languages

#[test]
fn the_long_languages_share_one_label_column_in_a_panel_with_facts() {
    // German 136 px, Spanish and Portuguese 120 px, only in the Why tab of the drawer
    // with a facts block (never the issue pane); the rule of English and French
    // untouched.
    assert!(APP_CSS.contains(
        "\n.app:lang(de) .chain.inline .why-scroll:has(> .why-kv) { --why-kv-col: 136px; }"
    ));
    assert!(APP_CSS.contains(
        "\n.app:lang(es) .chain.inline .why-scroll:has(> .why-kv), .app:lang(pt) .chain.inline .why-scroll:has(> .why-kv) { --why-kv-col: 120px; }"
    ));
    assert!(css_rule(".why-kv").contains(
        "grid-template-columns: var(--why-kv-col, minmax(96px, max-content)) minmax(0, 1fr);"
    ));
    assert!(css_rule(".why-kv dt").contains("max-width: 150px;"));
    for line in APP_CSS.lines() {
        if line.contains("why-kv") {
            assert!(
                !line.contains(":lang(en)") && !line.contains(":lang(fr)"),
                "{line}"
            );
        }
    }
    assert_eq!(APP_CSS.matches("--why-kv-col:").count(), 2);
    // The precondition of the selector: the language on `.app`, the scroller inside the
    // `.chain.inline` of the detail Why tab, and the header and the facts blocks in that
    // one scroller, its direct children or not.
    let key = fixture::argo_app("payments-api");
    let detail = fixture::resource_detail(key.clone(), fixture::argo_degraded_fields(), None);
    let catalog = Catalog::french_utc().with_locale(kd_catalog::Locale::De);
    let html = render_in(
        fixture::detail_fixture(detail),
        fixture::detail_ui(key, kd_api::detail::DetailTab::Why),
        catalog,
    );
    assert!(html.contains("class=\"app\" lang=\"de\""));
    let inline = html
        .find("class=\"chain inline\"")
        .expect("the detail chain");
    let scroller = html
        .find("class=\"why-scroll wide\"")
        .expect("the scroller");
    assert!(inline < scroller);
    let actions = html.find("class=\"why-actions\"").expect("the actions row");
    let blocks: Vec<usize> = html
        .match_indices("<dl class=\"why-kv\"")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(blocks.len(), 2, "the header and the facts");
    assert!(blocks.iter().all(|at| scroller < *at && *at < actions));
    // The header block is in `.why-head`; the facts block is a child of the scroller,
    // right after its section rule.
    let head = html.find("class=\"why-head\"").expect("the header");
    assert!(scroller < head && head < blocks[0]);
    let facts_rule = html
        .find("class=\"why-sec facts\"")
        .expect("the facts rule");
    assert!(blocks[0] < facts_rule && facts_rule < blocks[1]);
    assert!(html[facts_rule..blocks[1]].ends_with("</div>"));
    assert!(html.contains(">Automatischer Sync<"));
}
