//! "Afficher les valeurs" of a Secret, rendered headless with dioxus-ssr on fixtures,
//! and the rules of [`kd_ui_dioxus::secret_values`]:
//! - each value is one text node of its own `<code>`, never an attribute; a value that
//!   is not text is labelled base64;
//! - the button reads once ("Lecture des valeurs…" while the host reads), "Masquer"
//!   hides every value at once and tells the host; a 403 shows the user and the
//!   `kubectl auth can-i get secrets` command inline; a Secret that changed hides its
//!   values and says so, and its full YAML goes too;
//! - the button is there when the keys are unknown, and in the generic Secret detail;
//! - leaving the Secret drops its values (the host is told), a tab change keeps them;
//! - "Copier" says the clipboard is cleared after 30 s (through the pure seam: a test
//!   never writes the clipboard of the machine);
//! - a late or foreign answer never brings a value back; the palette path sets the read
//!   under way like the button; odd values render without a panic.

use std::sync::Arc;

use dioxus::core::{Mutation, ScopeId};
use dioxus::prelude::*;
use kd_api::detail::{DetailTab, KeyList};
use kd_api::resources::{KindCategory, KindList, ResourceId, ResourceKind};
use kd_api::secret_values::{HideReason, RevealedEncoding};
use kd_api::{Code, Command, Envelope, Event, Generation, Kind, ObjectKey, Params, YamlText};
use kd_catalog::{Catalog, keys};
use kd_ui_dioxus::clipboard::Copied;
use kd_ui_dioxus::fixture::{detail_pod, detail_ui, resource_detail, secret_detail};
use kd_ui_dioxus::palette::{Group, PaletteRow, RowAction, run_row};
use kd_ui_dioxus::protected::fixture::{
    CAN_I_COMMAND, FAKE_USERNAME, FAKE_VALUE, IDENTITY, forbidden_fixture, live_fixture,
    secret_fixture, secret_key, secret_ui, secret_value, shown_fixture, values_fixture,
};
use kd_ui_dioxus::secret_values::{
    SecretValuesData, ValuesState, asked, copy_note, forget_elsewhere, hide_click, sent,
    show_click, state_of, yaml_again,
};
use kd_ui_dioxus::source::{Fixture, HostData, Source, YamlAnswer};
use kd_ui_dioxus::state::UiState;
use kd_ui_dioxus::ui::{App, AppContext};

fn catalog() -> Catalog {
    Catalog::french_utc()
}

fn render(fixture: Fixture, ui: UiState) -> String {
    let context = AppContext {
        source: Source::fixture(fixture),
        catalog: catalog(),
        preferences: None,
        initial: ui,
        downloads: None,
    };
    let mut dom = VirtualDom::new(App).with_root_context(context);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

/// `text` as the renderer escapes it in a text node.
fn esc(text: &str) -> String {
    text.replace('&', "&#38;")
        .replace('<', "&#60;")
        .replace('>', "&#62;")
        .replace('\'', "&#39;")
        .replace('"', "&#34;")
}

/// Every attribute value of the page (`name="value"`).
fn attribute_values(html: &str) -> Vec<&str> {
    html.split("=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

/// The `<button …>` tag around the first button whose text contains `label`.
fn button_tag<'a>(html: &'a str, label: &str) -> &'a str {
    let at = html
        .find(label)
        .unwrap_or_else(|| panic!("no {label:?} in the page"));
    let start = html[..at].rfind("<button").expect("a button");
    &html[start..at]
}

/// Folds `body` into `data` as an event of the current context.
fn event(data: &mut HostData, body: Event) -> bool {
    let generation = Generation {
        context_gen: 1,
        view_gen: 0,
    };
    data.apply(Envelope { generation, body }, 1)
}

/// The values of `secret`, `password` only.
fn shown(secret: &ObjectKey) -> Event {
    Event::SecretValuesShown {
        secret: secret.clone(),
        resource_version: Some("1".to_string()),
        values: vec![secret_value("password", RevealedEncoding::Text, FAKE_VALUE)],
    }
}

fn hidden(secret: &ObjectKey, reason: HideReason) -> Event {
    Event::SecretValuesHidden {
        secret: secret.clone(),
        reason,
    }
}

/// A YAML answer of the Secret: in full (`data`), or its metadata after a 403.
fn yaml(key: &ObjectKey, metadata_only: bool) -> Option<Arc<YamlAnswer>> {
    Some(Arc::new(YamlAnswer::Ready {
        key: key.clone(),
        text: YamlText::new("apiVersion: v1\nkind: Secret\ndata:\n  password: a2Q=\n".into()),
        metadata_only,
    }))
}

// ------------------------------------------------------------------ on screen

#[test]
fn each_value_is_one_text_node_and_never_an_attribute() {
    let html = render(
        shown_fixture(RevealedEncoding::Text, FAKE_VALUE),
        secret_ui(),
    );
    for (index, value) in [FAKE_VALUE, FAKE_USERNAME].into_iter().enumerate() {
        assert_eq!(html.matches(value).count(), 1, "{value} shown once");
        assert!(html.contains(&format!(
            "<code id=\"kd-secret-value-{index}\" class=\"secret-value selectable\">{value}</code>"
        )));
    }
    for value in attribute_values(&html) {
        assert!(
            !value.contains(FAKE_VALUE) && !value.contains(FAKE_USERNAME),
            "an attribute holds a value: {value}"
        );
    }
    for name in ["password", "username"] {
        assert!(html.contains(&format!("<span class=\"chip-mono\">{name}</span>")));
    }
    assert!(html.contains(">Masquer</button>"));
    assert!(!html.contains(">Afficher les valeurs</button>"));
    assert!(html.matches(">Copier</button>").count() >= 2, "one per key");
    assert!(!html.contains("inert=\"true\""), "no dialog");
    assert!(!html.contains("role=\"tooltip\""), "no tooltip");
}

#[test]
fn a_value_that_is_not_text_is_labelled_base64() {
    let html = render(
        shown_fixture(RevealedEncoding::Base64, "AAEC/w=="),
        secret_ui(),
    );
    let catalog = catalog();
    let label = catalog.text(keys::SECRET_VALUES_BASE64);
    assert_eq!(
        html.matches(&format!("<span class=\"tag start\">{label}</span>"))
            .count(),
        1,
        "the text value of username has no label"
    );
    assert!(html.contains(&esc(&catalog.text(keys::SECRET_VALUES_BASE64_NOTE))));
    assert!(html.contains(">AAEC/w==</code>"));
}

#[test]
fn the_show_button_sends_one_command_and_says_it_reads() {
    let secret = secret_key();
    let ui = secret_ui();
    let html = render(secret_fixture(), ui.clone());
    let tag = button_tag(&html, ">Afficher les valeurs</button>");
    assert!(!tag.contains("disabled"), "{tag}");
    assert!(!html.contains("kd-secret-value-"), "nothing read yet");
    assert!(!html.contains(FAKE_VALUE));
    assert_eq!(
        show_click(&ui, &secret),
        Some(Command::ShowSecretValues {
            secret: secret.clone()
        })
    );

    // Sent: the values are being read; the button says so and takes no click.
    let mut fixture = secret_fixture();
    sent(&mut fixture.data.secret_values, &secret);
    let html = render(fixture, ui);
    let tag = button_tag(&html, ">Lecture des valeurs…</button>");
    assert!(tag.contains("aria-disabled=\"true\""), "{tag}");
    assert!(!tag.contains(" disabled"), "{tag}");
    assert!(!html.contains(">Afficher les valeurs</button>"));
}

/// The button that was pressed has the focus: another one in its place would leave it to the
/// page, where no key works.
#[test]
fn the_button_pressed_stays_the_same_while_the_values_are_read() {
    let secret = secret_key();
    let mut dom = VirtualDom::new(App).with_root_context(AppContext {
        source: Source::fixture(secret_fixture()),
        catalog: catalog(),
        preferences: None,
        initial: secret_ui(),
        downloads: None,
    });
    dom.rebuild_in_place();
    let mut data: Signal<HostData> = dom.in_scope(ScopeId::APP, consume_context);
    dom.in_scope(ScopeId::APP, || {
        data.with_mut(|data| sent(&mut data.secret_values, &secret));
    });
    dom.mark_dirty(ScopeId::APP);
    let edits = dom.render_immediate_to_vec().edits;
    assert!(dioxus_ssr::render(&dom).contains(">Lecture des valeurs…</button>"));
    assert!(
        !edits
            .iter()
            .any(|edit| matches!(edit, Mutation::ReplaceWith { .. } | Mutation::Remove { .. })),
        "{edits:?}"
    );
}

#[test]
fn masquer_hides_every_value_and_tells_the_host() {
    let secret = secret_key();
    let mut ui = secret_ui();
    ui.secret_values.copied = copy_note(&secret, "password", Copied::ClearedLater);
    let html = render(
        shown_fixture(RevealedEncoding::Text, FAKE_VALUE),
        ui.clone(),
    );
    assert!(html.contains(FAKE_VALUE) && html.contains(FAKE_USERNAME));

    let mut fixture = shown_fixture(RevealedEncoding::Text, FAKE_VALUE);
    let command = hide_click(&mut fixture.data.secret_values, &mut ui.secret_values);
    assert_eq!(command, Command::HideSecretValues, "the host is told");
    assert_eq!(fixture.data.secret_values, None, "every value at once");
    assert_eq!(ui.secret_values.copied, None);
    // The echo of the host changes nothing more.
    event(&mut fixture.data, hidden(&secret, HideReason::Asked));
    assert_eq!(fixture.data.secret_values, None);
    let html = render(fixture, ui);
    assert!(!html.contains(FAKE_VALUE) && !html.contains(FAKE_USERNAME));
    assert!(html.contains(">Afficher les valeurs</button>"));
    assert!(html.contains("<span class=\"chip-mono\">password</span>"));
}

#[test]
fn a_403_shows_the_can_i_command_inline() {
    let html = render(forbidden_fixture(), secret_ui());
    assert!(html.contains("class=\"banner critical inline values-failed\" role=\"alert\""));
    assert!(html.contains("refusée (403)"), "{html}");
    assert!(html.contains(&format!("pour {IDENTITY}")), "the user");
    assert!(html.contains(&format!(
        "<code id=\"kd-values-command\" class=\"selectable\">{CAN_I_COMMAND}</code>"
    )));
    let copy = esc(&catalog().text(keys::ACTION_COPY_COMMAND));
    assert!(html.contains(&format!(">{copy}</button>")));
    assert!(html.contains("reveal.forbidden"), "the code");
    // The key names stay, and the button asks again.
    assert!(html.contains("<span class=\"chip-mono\">password</span>"));
    assert!(html.contains(">Afficher les valeurs</button>"));
    assert!(!html.contains("kd-secret-value-"));
}

#[test]
fn values_that_the_network_cut_do_not_come_by_themselves() {
    let cut = ValuesState::Failed {
        code: Code::WatchUnreachable,
        params: Params::new(),
    };
    let html = render(values_fixture(cut), secret_ui());
    assert!(html.contains(">Serveur injoignable<"), "{html}");
    assert!(html.contains("watch.unreachable"));
    assert!(!html.contains("Nouvelle tentative"));
    assert!(html.contains(">Afficher les valeurs</button>"));
}

#[test]
fn a_changed_secret_hides_its_values_and_says_so() {
    let secret = secret_key();
    let mut fixture = shown_fixture(RevealedEncoding::Text, FAKE_VALUE);
    fixture.data.yaml = yaml(&secret, false);
    event(&mut fixture.data, hidden(&secret, HideReason::Changed));
    assert_eq!(
        state_of(&fixture.data.secret_values, &secret),
        Some(&ValuesState::Changed)
    );
    assert!(fixture.data.yaml.is_none(), "the full YAML goes too");
    assert_eq!(fixture.data.yaml_dropped, Some(secret.clone()));
    let html = render(fixture, secret_ui());
    assert!(!html.contains(FAKE_VALUE) && !html.contains(FAKE_USERNAME));
    assert!(html.contains(&esc(&catalog().text(keys::SECRET_VALUES_CHANGED))));
    assert!(html.contains(">Afficher les valeurs</button>"));

    // Its YAML tab, still open and waiting for its text, asks again once.
    let ui = detail_ui(secret.clone(), DetailTab::Yaml);
    let mut dropped = Some(secret.clone());
    assert_eq!(
        yaml_again(&ui, &mut dropped),
        Some(Command::RequestYaml { key: secret })
    );
    assert_eq!(dropped, None);
}

#[test]
fn the_button_shows_when_the_keys_are_unknown() {
    let unknown = || live_fixture(secret_detail(KeyList::Unknown));
    let html = render(unknown(), secret_ui());
    let keys_unknown = esc(&catalog().text(keys::DETAIL_KEYS_UNKNOWN));
    assert!(html.contains(&format!(">{keys_unknown}<")));
    assert!(html.contains(">Afficher les valeurs</button>"));

    // The values bring the key names.
    let mut fixture = unknown();
    fixture.data.secret_values = Some(SecretValuesData {
        secret: secret_key(),
        state: ValuesState::Shown {
            values: vec![secret_value("token", RevealedEncoding::Text, FAKE_VALUE)],
        },
    });
    let html = render(fixture, secret_ui());
    assert!(html.contains("<span class=\"chip-mono\">token</span>"));
    assert_eq!(html.matches(FAKE_VALUE).count(), 1);
    assert!(!html.contains(&format!(">{keys_unknown}<")));

    // A Secret with no data.
    let html = render(
        values_fixture(ValuesState::Shown { values: Vec::new() }),
        secret_ui(),
    );
    assert!(html.contains(&esc(&catalog().text(keys::SECRET_VALUES_EMPTY))));
}

/// The kinds of the generic browser: the core Secret only.
fn secret_kinds() -> KindList {
    KindList {
        kinds: vec![ResourceKind {
            id: ResourceId::of("", "secrets"),
            kind: Kind::Secret,
            name: "Secret".to_string(),
            group: String::new(),
            version: "v1".to_string(),
            plural: "secrets".to_string(),
            namespaced: true,
            can_list: true,
            can_watch: true,
            category: KindCategory::Config,
            dedicated_page: false,
        }],
        ..KindList::default()
    }
}

#[test]
fn the_generic_secret_detail_has_the_values() {
    // Opened from elsewhere (the palette): the open table is not the Secrets one.
    let generic = || {
        let mut fixture = live_fixture(resource_detail(secret_key(), Vec::new(), None));
        fixture.kinds = Arc::new(secret_kinds());
        fixture
    };
    let html = render(generic(), secret_ui());
    assert!(html.contains(">Afficher les valeurs</button>"), "{html}");
    let keys_unknown = esc(&catalog().text(keys::DETAIL_KEYS_UNKNOWN));
    assert!(html.contains(&format!(">{keys_unknown}<")));
    assert!(
        !html.contains("Metadata seulement"),
        "no metadata-only note"
    );

    let mut fixture = generic();
    fixture.data.secret_values = Some(SecretValuesData {
        secret: secret_key(),
        state: ValuesState::Shown {
            values: vec![secret_value("password", RevealedEncoding::Text, FAKE_VALUE)],
        },
    });
    let html = render(fixture, secret_ui());
    assert_eq!(html.matches(FAKE_VALUE).count(), 1);
    assert!(html.contains("<span class=\"chip-mono\">password</span>"));

    // The kinds of the cluster are not known yet: the refusal shows all the same.
    let mut fixture = live_fixture(resource_detail(secret_key(), Vec::new(), None));
    fixture.data.secret_values = forbidden_fixture().data.secret_values;
    let html = render(fixture, secret_ui());
    assert!(html.contains("values-failed\" role=\"alert\""), "{html}");
    assert!(html.contains(CAN_I_COMMAND));
    assert_eq!(html.matches(">Afficher les valeurs</button>").count(), 1);
}

#[test]
fn leaving_the_secret_drops_its_values_but_a_tab_change_keeps_them() {
    let secret = secret_key();
    let mut data = shown_fixture(RevealedEncoding::Text, FAKE_VALUE)
        .data
        .secret_values;
    let mut ui = secret_ui();
    ui.secret_values.copied = copy_note(&secret, "password", Copied::ClearedLater);

    // Another tab of the same Secret: kept, the host not told.
    if let Some(detail) = ui.detail.as_mut() {
        detail.tab = DetailTab::Yaml;
    }
    assert!(!forget_elsewhere(&mut ui, &mut data));
    assert!(matches!(
        state_of(&data, &secret),
        Some(ValuesState::Shown { .. })
    ));
    assert!(ui.secret_values.copied.is_some());
    // Back on Overview: drawn again.
    let mut fixture = secret_fixture();
    fixture.data.secret_values = data.clone();
    let html = render(fixture, secret_ui());
    assert!(html.contains(FAKE_VALUE));

    // Another object: dropped, the host told once.
    ui = detail_ui(detail_pod(), DetailTab::Overview);
    assert!(forget_elsewhere(&mut ui, &mut data));
    assert_eq!(data, None);
    assert_eq!(ui.secret_values.copied, None);
    assert!(!forget_elsewhere(&mut ui, &mut data), "told once");

    // A read under way is forgotten too (the host drops it); a refusal goes quietly.
    sent(&mut data, &secret);
    assert!(forget_elsewhere(&mut ui, &mut data));
    data = Some(SecretValuesData {
        secret: secret.clone(),
        state: ValuesState::Failed {
            code: Code::RevealForbidden,
            params: Params::new(),
        },
    });
    assert!(!forget_elsewhere(&mut ui, &mut data));
    assert_eq!(data, None);
    // No detail at all: the same.
    ui.detail = None;
    sent(&mut data, &secret);
    assert!(forget_elsewhere(&mut ui, &mut data));
}

#[test]
fn a_copy_says_the_clipboard_clears_in_30_s() {
    let secret = secret_key();
    let catalog = catalog();
    let note = copy_note(&secret, "password", Copied::ClearedLater).expect("a note");
    assert!(note.clears);
    let mut ui = secret_ui();
    ui.secret_values.copied = Some(note);
    let html = render(shown_fixture(RevealedEncoding::Text, FAKE_VALUE), ui);
    let copied = esc(&catalog.text(keys::SECRET_VALUES_COPIED));
    assert!(copied.contains("30"), "{copied}");
    assert_eq!(html.matches(&copied).count(), 1, "next to its row only");
    let note_at = html.find(&copied).expect("the note");
    let first = html.find("kd-secret-value-0").expect("row 0");
    let second = html.find("kd-secret-value-1").expect("row 1");
    assert!(note_at < first && first < second, "in the row of password");

    // Outside macOS: copied inside the webview, not cleared by itself.
    let note = copy_note(&secret, "username", Copied::Unsupported).expect("a note");
    assert!(!note.clears);
    let mut ui = secret_ui();
    ui.secret_values.copied = Some(note);
    let html = render(shown_fixture(RevealedEncoding::Text, FAKE_VALUE), ui);
    assert!(html.contains(&esc(&catalog.text(keys::SECRET_VALUES_COPIED_NO_CLEAR))));
    assert!(!html.contains(&copied));

    // Refused by the clipboard: nothing to say.
    assert_eq!(copy_note(&secret, "password", Copied::Failed), None);
}

// ------------------------------------------------------------------ accept rules

#[test]
fn late_or_foreign_answers_bring_no_value_back() {
    let a = secret_key();
    let b = ObjectKey::namespaced(Kind::Secret, "payments", "api-token");
    let mut data = HostData::default();
    assert!(!data.note_context(1));

    // Nobody reads (the user left, or pressed "Masquer"): dropped.
    event(&mut data, shown(&a));
    assert_eq!(data.secret_values, None);

    // B is read: an answer for A is dropped, a hide of A leaves the read of B.
    sent(&mut data.secret_values, &b);
    event(&mut data, shown(&a));
    assert_eq!(
        state_of(&data.secret_values, &b),
        Some(&ValuesState::Reading)
    );
    event(&mut data, hidden(&a, HideReason::Navigation));
    assert_eq!(
        state_of(&data.secret_values, &b),
        Some(&ValuesState::Reading)
    );
    // The echo of a "Masquer" never cancels a new read.
    event(&mut data, hidden(&b, HideReason::Asked));
    assert_eq!(
        state_of(&data.secret_values, &b),
        Some(&ValuesState::Reading)
    );
    event(&mut data, shown(&b));
    assert!(matches!(
        state_of(&data.secret_values, &b),
        Some(ValuesState::Shown { .. })
    ));
    assert!(!format!("{data:?}").contains(FAKE_VALUE), "Debug hides it");
    // Shown already: a late failure of the same Secret changes nothing.
    event(
        &mut data,
        Event::SecretValuesFailed {
            secret: b.clone(),
            code: Code::ProtectedOffline,
            params: Params::new(),
        },
    );
    assert!(matches!(
        state_of(&data.secret_values, &b),
        Some(ValuesState::Shown { .. })
    ));
    // An engine rebuild drops the values (its hide may never arrive).
    assert!(data.note_context(2));
    assert_eq!(data.secret_values, None);

    // A change keeps a metadata YAML and drops a full one.
    let mut data = HostData::default();
    sent(&mut data.secret_values, &a);
    event(&mut data, shown(&a));
    data.yaml = yaml(&a, true);
    event(&mut data, hidden(&a, HideReason::Changed));
    assert!(data.yaml.is_some(), "the metadata of a refused read stays");
    assert_eq!(data.yaml_dropped, None);
    data.yaml = yaml(&a, false);
    event(&mut data, hidden(&b, HideReason::Changed));
    assert!(data.yaml.is_some(), "another Secret changed");
    event(&mut data, hidden(&a, HideReason::SessionEnded));
    assert!(data.yaml.is_none());
    assert_eq!(data.yaml_dropped, Some(a.clone()));
    assert_eq!(data.secret_values, None);
}

#[test]
fn the_palette_path_sets_reading() {
    let secret = secret_key();
    let row = PaletteRow {
        group: Group::ActionsOn,
        action: RowAction::ShowValues(secret.clone()),
        object: Some(secret.clone()),
        found: None,
        list: None,
        disabled: None,
    };
    let mut ui = UiState::default();
    let effects = run_row(&mut ui, &row, None);
    let commands: Vec<Command> = effects
        .into_iter()
        .filter_map(|effect| match effect {
            kd_ui_dioxus::keys::Effect::Send { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(
        commands,
        vec![
            Command::OpenDetail {
                key: secret.clone()
            },
            Command::ShowSecretValues {
                secret: secret.clone()
            },
        ]
    );
    // What the UI does with every command it sends: a read of values is under way.
    let mut data = HostData::default();
    for command in &commands {
        if let Some(asked) = asked(command) {
            sent(&mut data.secret_values, asked);
        }
    }
    assert_eq!(
        state_of(&data.secret_values, &secret),
        Some(&ValuesState::Reading)
    );
    // So the answer is taken, and drawn in the detail the palette opened.
    event(&mut data, shown(&secret));
    let mut fixture = secret_fixture();
    fixture.data.secret_values = data.secret_values.clone();
    let html = render(fixture, ui);
    assert_eq!(html.matches(FAKE_VALUE).count(), 1);
}

#[test]
fn odd_values_render_without_panic() {
    let big = "x".repeat(1 << 20);
    let odd: Vec<(&str, RevealedEncoding, &str)> = vec![
        ("multi", RevealedEncoding::Text, "héllo wörld 🦀 日本語"),
        ("crlf", RevealedEncoding::Text, "line one\r\nline two"),
        ("nul", RevealedEncoding::Text, "a\0b"),
        ("bidi", RevealedEncoding::Text, "abc\u{202E}def\u{2066}x"),
        ("big", RevealedEncoding::Text, big.as_str()),
        ("bytes", RevealedEncoding::Base64, "/w=="),
    ];
    let values = odd
        .iter()
        .map(|(key, encoding, text)| secret_value(key, *encoding, text))
        .collect();
    let html = render(values_fixture(ValuesState::Shown { values }), secret_ui());
    assert!(html.contains("kd-secret-value-5"), "every row drawn");
    assert!(html.contains(&esc("héllo wörld 🦀 日本語")));
    assert!(html.contains(&"x".repeat(1 << 20)), "never cut");
    assert!(!html.contains('\u{202E}'), "no bidi control");
    assert!(!html.contains('\0'), "no NUL");
    for value in attribute_values(&html) {
        assert!(!value.contains("héllo"), "{value}");
        assert!(!value.contains("line two"), "{value}");
        assert!(
            !value.contains("xxxxxxxxxxxxxxxx"),
            "an attribute holds a value"
        );
    }
}
