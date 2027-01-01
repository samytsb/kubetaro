//! The locale files (`locales/<code>.json`) and the rules of each locale.
//!
//! English is the source of truth: every other file has exactly its keys, the same
//! placeholders and the same number of templates per code entry. These tests are what a
//! translator runs (`cargo test -p kd-catalog --test locales`).

use std::collections::{BTreeMap, BTreeSet};

use kd_api::catalog::{
    CONNECTION_KEYS, DETAIL_KEYS, OVERVIEW_KEYS, PROTECTED_KEYS, column_key, eso_state_key,
    freshness_key,
};
use kd_api::freshness::AbsenceProof;
use kd_api::rows::EsoSyncState;
use kd_api::view::SortColumn;
use kd_api::{Code, Freshness, Params};
use kd_catalog::codes::{CLUSTER_SCOPE_PREFIX, code_key_prefix, singular_key_prefix};
use kd_catalog::tables::{self, Entry, Table};
use kd_catalog::{Catalog, Locale, PluralForm, code_params, keys, strings, template};
use serde_json::Value;

/// 2026-11-14T18:31:00Z.
const NOW: i64 = 1_794_681_060_000;
const DAY: i64 = 86_400_000;

fn table(locale: Locale) -> &'static Table {
    tables::table(locale)
}

fn english() -> &'static Table {
    table(Locale::En)
}

/// The placeholder names of a template, as a set (word order differs between
/// languages).
fn names(template: &str) -> BTreeSet<&str> {
    template::placeholders(template).into_iter().collect()
}

// ---------------------------------------------------------------- (1) the files

#[test]
fn every_file_parses_into_texts_and_non_empty_lists() {
    for locale in Locale::ALL {
        let parsed = tables::parse(tables::source(locale));
        assert!(parsed.is_ok(), "{locale}.json: {parsed:?}");
        let parsed = parsed.unwrap_or_default();
        assert!(!parsed.is_empty(), "{locale}.json is empty");
        assert_eq!(&parsed, table(locale), "{locale}");
        for (key, entry) in &parsed {
            for text in entry.templates() {
                assert!(!text.trim().is_empty(), "{locale}.json: {key} is empty");
            }
        }
    }
    assert!(tables::parse("[]").is_err());
    assert!(tables::parse(r#"{"a": 1}"#).is_err());
    assert!(tables::parse(r#"{"a": []}"#).is_err());
    assert!(tables::parse(r#"{"a": ["x", 2]}"#).is_err());
    assert!(tables::parse(r#"{"a": "x", "b": ["y"]}"#).is_ok());
}

#[test]
fn every_file_is_sorted_pretty_printed_with_a_final_newline() {
    for locale in Locale::ALL {
        let source = tables::source(locale);
        let value: Value = serde_json::from_str(source).unwrap_or(Value::Null);
        let sorted: BTreeMap<String, Value> = value
            .as_object()
            .map(|object| {
                object
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let canonical = format!(
            "{}\n",
            serde_json::to_string_pretty(&sorted).unwrap_or_default()
        );
        // A no-break space may be written as it is or as ` `.
        let written = source.replace("\\u00a0", "\u{a0}");
        assert!(
            written == canonical,
            "{locale}.json is not in the canonical form: keys sorted, one key per line, \
             two-space indent, UTF-8 (no \\u escapes but \\u00a0), a final newline"
        );
    }
}

#[test]
fn no_break_spaces_of_the_french_file_survive() {
    let french = |key: &str| strings::lookup(Locale::Fr, key).unwrap_or_default();
    assert_eq!(french("overview.range.week"), "7\u{a0}j");
    assert_eq!(french(keys::FORMAT_PERCENT), "{value}\u{a0}%");
    assert_eq!(french("sidebar.failing"), "En échec\u{a0}: {count}");
}

// ---------------------------------------------------------------- (2) and (3) parity

#[test]
fn every_locale_has_exactly_the_english_keys() {
    let expected: BTreeSet<&String> = english().keys().collect();
    for locale in Locale::ALL {
        let keys: BTreeSet<&String> = table(locale).keys().collect();
        let missing: Vec<_> = expected.difference(&keys).collect();
        let extra: Vec<_> = keys.difference(&expected).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "{locale}.json: missing {missing:?}, not in en.json {extra:?}"
        );
    }
}

#[test]
fn every_entry_has_the_english_shape_and_placeholders() {
    for locale in Locale::ALL {
        for (key, entry) in table(locale) {
            let Some(source) = english().get(key) else {
                continue;
            };
            let (own, theirs) = (entry.templates(), source.templates());
            assert_eq!(
                matches!(entry, Entry::Text(_)),
                matches!(source, Entry::Text(_)),
                "{locale}.json: {key} is not a {} as in en.json",
                if matches!(source, Entry::Text(_)) {
                    "text"
                } else {
                    "list"
                }
            );
            assert_eq!(
                own.len(),
                theirs.len(),
                "{locale}.json: {key} has {} templates, en.json {}",
                own.len(),
                theirs.len()
            );
            for (index, (template, english)) in own.iter().zip(theirs).enumerate() {
                assert!(
                    template::is_well_formed(template),
                    "{locale}.json: {key}[{index}] is not well formed: {template}"
                );
                assert_eq!(
                    names(template),
                    names(english),
                    "{locale}.json: {key}[{index}] uses other placeholders than en.json"
                );
            }
        }
    }
}

// ---------------------------------------------------------------- (4) codes

/// The code entries of a locale file: (key, code) for every `code.*` list of a code.
fn code_entries(locale: Locale) -> Vec<(String, Code, &'static [String])> {
    let table = table(locale);
    let mut entries = Vec::new();
    for code in Code::ALL {
        let mut prefixes = vec![code_key_prefix(code), singular_key_prefix(code)];
        if code == Code::RbacForbidden {
            prefixes.push(CLUSTER_SCOPE_PREFIX.to_string());
        }
        for prefix in prefixes {
            for part in ["message", "action", "label"] {
                let key = format!("{prefix}.{part}");
                if let Some(Entry::Templates(templates)) = table.get(&key) {
                    entries.push((key, code, templates.as_slice()));
                }
            }
        }
    }
    entries
}

#[test]
fn code_templates_only_use_the_parameters_of_their_code() {
    for locale in Locale::ALL {
        for (key, code, templates) in code_entries(locale) {
            let spec = code_params(code);
            for template in templates {
                for name in template::placeholders(template) {
                    assert!(
                        spec.allows(name),
                        "{locale}.json: {key} uses {{{name}}}, not a parameter of {code}"
                    );
                }
            }
            let last = templates.last().map(String::as_str).unwrap_or_default();
            for name in template::placeholders(last) {
                assert!(
                    spec.required.contains(&name),
                    "{locale}.json: the last template of {key} uses optional {{{name}}}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------- (5) counted keys

#[test]
fn every_counted_key_has_both_forms_in_every_locale() {
    for locale in Locale::ALL {
        let table = table(locale);
        for key in table.keys() {
            if key.starts_with("code.") {
                continue;
            }
            if let Some(base) = key.strip_suffix(".one") {
                assert!(
                    table.contains_key(&format!("{base}.other")),
                    "{locale}.json: {key} without {base}.other"
                );
            }
        }
        for key in registry_keys() {
            if strings::is_counted(key) {
                for form in ["one", "other"] {
                    assert!(
                        table.contains_key(&format!("{key}.{form}")),
                        "{locale}.json: {key}.{form} is missing"
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------- (6) no dead key

/// Every key a kd-api key function can give.
fn api_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = Vec::new();
    keys.extend_from_slice(CONNECTION_KEYS);
    keys.extend_from_slice(DETAIL_KEYS);
    keys.extend_from_slice(PROTECTED_KEYS);
    keys.extend_from_slice(OVERVIEW_KEYS);
    for freshness in [
        Freshness::Live,
        Freshness::Cache { at: NOW },
        Freshness::PossiblyStale { last_proof: NOW },
        Freshness::Forbidden { at: NOW },
        Freshness::Absent {
            proof: AbsenceProof::Get { verified_at: NOW },
        },
        Freshness::Absent {
            proof: AbsenceProof::LiveList { at: NOW },
        },
        Freshness::Absent {
            proof: AbsenceProof::CachedList { list_at: NOW },
        },
        Freshness::AbsentUnconfirmed { list_at: None },
        Freshness::Untracked,
    ] {
        keys.push(freshness_key(&freshness));
    }
    for state in [
        EsoSyncState::Failing,
        EsoSyncState::Late,
        EsoSyncState::Synced,
        EsoSyncState::Unknown,
    ] {
        keys.push(eso_state_key(state));
    }
    for column in [
        SortColumn::Severity,
        SortColumn::Name,
        SortColumn::Namespace,
        SortColumn::Ready,
        SortColumn::Status,
        SortColumn::Restarts,
        SortColumn::Cpu,
        SortColumn::Memory,
        SortColumn::Filled,
        SortColumn::FullIn,
        SortColumn::Node,
        SortColumn::Age,
        SortColumn::Store,
        SortColumn::State,
        SortColumn::LastSuccess,
        SortColumn::Cell(0),
    ] {
        keys.push(column_key(column));
    }
    keys
}

/// Every key of the registries of the catalog and of kd-api (counted keys without
/// their suffix).
fn registry_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = Vec::new();
    keys.extend_from_slice(kd_catalog::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::overview::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::application::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::argo_rollout::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::application_set::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::lists::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::group::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::pod_files::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::release_changes::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::pod_shell::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::debug_shell::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::operate::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::reach::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::rights::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::scans::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::compliance::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::sizing::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::rollout::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::talk::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::upgrade::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::clusters::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::compare::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::create::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::incident::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::room::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::usage::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::usage_history::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::volume_fill::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::notify::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::new_version::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::detail::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::why::ALL_KEYS);
    keys.extend_from_slice(kd_catalog::issues::ALL_KEYS);
    keys.extend(kd_catalog::kinds::all_keys());
    keys.extend(kd_catalog::changes::all_keys());
    keys.extend_from_slice(kd_catalog::deletion::ALL_KEYS);
    keys.extend(kd_catalog::deletion::known_keys());
    keys.extend_from_slice(kd_catalog::scaling::ALL_KEYS);
    keys.extend(api_keys());
    keys
}

#[test]
fn every_used_key_resolves_in_english_and_english_has_no_dead_key() {
    let api: BTreeSet<&str> = api_keys().into_iter().collect();
    let mut allowed: BTreeSet<String> = BTreeSet::new();
    for key in registry_keys() {
        let plain = english().contains_key(key);
        let counted = strings::is_counted(key);
        assert!(plain || counted, "en.json has no text for {key}");
        // A catalog key is plain or counted; a kd-api key keeps its plain form next to
        // the counted ones for the callers of the kd-api key function.
        assert!(
            !(plain && counted) || api.contains(key),
            "en.json has both {key} and {key}.one/.other: a key is plain or counted"
        );
        if plain {
            allowed.insert(key.to_string());
        }
        if counted {
            allowed.insert(format!("{key}.one"));
            allowed.insert(format!("{key}.other"));
        }
    }
    let mut code_prefixes: Vec<String> = vec![CLUSTER_SCOPE_PREFIX.to_string()];
    for code in Code::ALL {
        let message = format!("{}.message", code_key_prefix(code));
        assert!(
            matches!(english().get(&message), Some(Entry::Templates(_))),
            "en.json has no {message}"
        );
        code_prefixes.push(code_key_prefix(code));
        // Only a code with a `count` parameter ever reads its singular entries.
        if code_params(code).allows("count") {
            code_prefixes.push(singular_key_prefix(code));
        }
    }
    assert!(english().contains_key(&format!("{CLUSTER_SCOPE_PREFIX}.message")));
    for prefix in code_prefixes {
        for part in ["message", "action", "label"] {
            allowed.insert(format!("{prefix}.{part}"));
        }
    }
    let dead: Vec<&String> = english()
        .keys()
        .filter(|key| !allowed.contains(*key))
        .collect();
    assert!(
        dead.is_empty(),
        "en.json has keys no registry, kd-api key or code uses: {dead:?}"
    );
}

/// The kinds of Kubernetes stay in English (`DESIGN.md`): a Node has one name in the app.
#[test]
fn a_node_is_called_node_in_every_language() {
    let others = ["nœud", "nœuds", "nodo", "nodos", "nó", "nós", "knoten"];
    for locale in Locale::ALL {
        for (key, entry) in table(locale) {
            for text in entry.templates() {
                let text = text.to_lowercase();
                let mut words = text.split(|letter: char| !letter.is_alphabetic());
                let found = words.find(|word| others.contains(word));
                assert_eq!(found, None, "{locale}.json: {key}: {text}");
            }
        }
    }
}

#[test]
fn code_entries_are_lists_and_other_entries_are_texts() {
    for (key, entry) in english() {
        if key.starts_with("code.") {
            assert!(
                matches!(entry, Entry::Templates(_)),
                "en.json: {key} must be a list of templates"
            );
        } else {
            assert!(
                matches!(entry, Entry::Text(_)),
                "en.json: {key} must be a text, not a list"
            );
        }
    }
}

// ---------------------------------------------------------------- (8) locale rules

#[test]
fn a_number_with_a_decimal_has_the_plural_of_its_language() {
    use PluralForm::{One, Other};
    let cases = [
        (Locale::En, [Other, Other, One, Other, Other]),
        (Locale::Fr, [One, One, One, One, Other]),
        (Locale::Es, [Other, Other, One, Other, Other]),
        (Locale::De, [Other, Other, One, Other, Other]),
        (Locale::Pt, [One, One, One, One, Other]),
    ];
    for (locale, expected) in cases {
        let forms = [0.0, 0.5, 1.0, 1.5, 2.0].map(|shown| locale.plural_form_of(shown));
        assert_eq!(forms, expected, "{locale}");
    }
    let english = Catalog::english_utc();
    let cores = |shown, value| {
        english.text_amount(kd_catalog::room::keys::CORES, shown, &[("value", value)])
    };
    assert_eq!(
        [cores(1.0, "1"), cores(1.5, "1.5")],
        ["1 core", "1.5 cores"]
    );
}

#[test]
fn plural_forms_follow_cldr() {
    use PluralForm::{One, Other};
    let cases = [
        (Locale::En, [Other, One, Other]),
        (Locale::Fr, [One, One, Other]),
        (Locale::Es, [Other, One, Other]),
        (Locale::De, [Other, One, Other]),
        (Locale::Pt, [One, One, Other]),
    ];
    for (locale, expected) in cases {
        assert_eq!(
            [0, 1, 2].map(|n| locale.plural_form(n)),
            expected,
            "{locale}"
        );
        assert_eq!(locale.plural_form(1_000_000), Other, "{locale}");
        // `text_count` reads the form of the locale.
        let catalog = Catalog::english_utc().with_locale(locale);
        for count in [0, 1, 2] {
            let form = locale.plural_form(count).suffix();
            let formatted = catalog.count(count);
            assert_eq!(
                catalog.text_count(keys::CHAIN_GROUP_HIDDEN, count, &[]),
                catalog.text_with(
                    &format!("{}.{form}", keys::CHAIN_GROUP_HIDDEN),
                    &[("count", &formatted)]
                ),
                "{locale} {count}"
            );
        }
    }
    // Code messages that count a noun follow the same rule.
    let zero: Params = [("count", "0"), ("total", "4")]
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    assert_eq!(
        Catalog::french_utc().message(Code::RbacNamespaceCap, &zero, NOW),
        "0 namespace sur 4 (plafond)"
    );
}

#[test]
fn numbers_follow_the_locale() {
    let cases = [
        (Locale::En, ["1,234", "12,345", "1,234,567", "1.2k"]),
        (
            Locale::Fr,
            ["1\u{a0}234", "12\u{a0}345", "1\u{a0}234\u{a0}567", "1,2k"],
        ),
        (Locale::Es, ["1234", "12.345", "1.234.567", "1,2k"]),
        (Locale::De, ["1.234", "12.345", "1.234.567", "1,2k"]),
        (Locale::Pt, ["1.234", "12.345", "1.234.567", "1,2k"]),
    ];
    for (locale, [four, five, seven, compact]) in cases {
        let catalog = Catalog::english_utc().with_locale(locale);
        assert_eq!(catalog.count(1_234), four, "{locale}");
        assert_eq!(catalog.count(12_345), five, "{locale}");
        assert_eq!(catalog.count(1_234_567), seven, "{locale}");
        // The compact form keeps its k / M suffixes and the decimal separator.
        assert_eq!(
            catalog.header_resync(1_200, 50_000),
            catalog.text_with(
                keys::HEADER_RESYNC,
                &[("received", compact), ("expected", "50k")]
            ),
            "{locale}"
        );
    }
}

#[test]
fn dates_follow_the_locale_and_times_stay_24_hour() {
    let yesterday = NOW - DAY;
    let last_year = NOW - 400 * DAY;
    let cases = [
        (Locale::En, "Nov 13", "Oct 10, 2025", "Nov 13 18:31"),
        (Locale::Fr, "13/11", "10/10/2025", "13/11 18:31"),
        (Locale::Es, "13/11", "10/10/2025", "13/11 18:31"),
        (Locale::De, "13.11.", "10.10.2025", "13.11. 18:31"),
        (Locale::Pt, "13/11", "10/10/2025", "13/11 18:31"),
    ];
    for (locale, day, other_year, dated) in cases {
        let catalog = Catalog::english_utc().with_locale(locale);
        assert_eq!(catalog.date(yesterday, NOW), day, "{locale}");
        assert_eq!(catalog.date(last_year, NOW), other_year, "{locale}");
        assert_eq!(catalog.date_time(yesterday, NOW), dated, "{locale}");
        assert_eq!(catalog.date_time(NOW - 60_000, NOW), "18:30", "{locale}");
        assert_eq!(catalog.time(NOW), "18:31", "{locale}");
        // kubectl ages, and kubectl's own "<invalid>" for a start in the future.
        assert_eq!(catalog.age(NOW - 3 * 3_600_000, NOW), "3h", "{locale}");
        assert_eq!(catalog.age(NOW + 5_000, NOW), "<invalid>", "{locale}");
    }
}

#[test]
fn percents_use_the_template_and_the_decimal_separator_of_the_locale() {
    let french = Catalog::french_utc();
    assert_eq!(french.percent_number(49_268.0 * 100.0 / 50_000.0), "98,5");
    assert_eq!(french.percent_number(224.0 * 100.0 / 231.0), "97");
    assert_eq!(french.percent_number(499.0 * 100.0 / 500.0), "99,8");
    assert_eq!(french.percent_number(99.99), "99,9");
    assert_eq!(french.percent(98.536), "98,5\u{a0}%");
    assert_eq!(french.percent(100.0), "100\u{a0}%");
    let english = Catalog::english_utc();
    assert_eq!(english.percent_number(98.536), "98.5");
    assert_eq!(english.percent(98.536), "98.5%");
    assert_eq!(english.percent(0.0), "0%");
    let german = french.with_locale(Locale::De);
    assert_eq!(german.percent_number(98.536), "98,5");
}

#[test]
fn french_spacing_applies_in_french_only() {
    for locale in Locale::ALL {
        let catalog = Catalog::english_utc().with_locale(locale);
        let raw = strings::lookup(locale, keys::HINT_WHY).unwrap_or_default();
        let text = catalog.text(keys::HINT_WHY);
        if locale == Locale::Fr {
            assert_eq!(text, template::french_spacing(raw));
            assert_eq!(text, "pourquoi\u{a0}?");
        } else {
            assert_eq!(text, raw, "{locale}");
        }
        // Values are never spaced, in any locale.
        let segments =
            catalog.text_segments(keys::CONTEXT_SWITCH_BODY, &[("from", "a ?"), ("to", "b ?")]);
        assert!(
            segments
                .iter()
                .any(|segment| segment.mono && segment.text == "a ?"),
            "{locale}"
        );
    }
}

#[test]
fn elision_applies_in_french_only() {
    for locale in Locale::ALL {
        let catalog = Catalog::english_utc().with_locale(locale);
        let plain = catalog.text_with(keys::ACTION_OPEN_KIND, &[("kind", "ExternalSecret")]);
        let elided =
            catalog.text_with(keys::ACTION_OPEN_KIND_ELIDED, &[("kind", "ExternalSecret")]);
        let expected = if locale == Locale::Fr { elided } else { plain };
        assert_eq!(catalog.open_kind("ExternalSecret"), expected, "{locale}");
        assert_eq!(
            catalog.open_kind("SecretStore"),
            catalog.text_with(keys::ACTION_OPEN_KIND, &[("kind", "SecretStore")]),
            "{locale}"
        );
        // So does the gender of a kind.
        let plain = catalog.text_with(keys::ACTION_OPEN_KIND, &[("kind", "Gateway")]);
        let same = catalog.open_kind("Gateway") == plain;
        assert_eq!(same, locale != Locale::Fr, "{locale}");
    }
    assert_eq!(
        Catalog::french_utc().open_kind("ExternalSecret"),
        "Ouvrir l'ExternalSecret"
    );
    assert_eq!(
        Catalog::french_utc().open_kind("NetworkPolicy"),
        "Ouvrir la NetworkPolicy"
    );
}

#[test]
fn the_catalog_carries_its_locale() {
    assert_eq!(Catalog::default().locale(), Locale::En);
    assert_eq!(Catalog::english().locale(), Locale::En);
    assert_eq!(Catalog::english_utc().locale(), Locale::En);
    assert_eq!(Catalog::french().locale(), Locale::Fr);
    assert_eq!(Catalog::french_utc().locale(), Locale::Fr);
    assert_eq!(Catalog::french_with_offset_hours(1).locale(), Locale::Fr);
    assert_eq!(Catalog::new(Locale::De).locale(), Locale::De);
    // `with_locale` keeps the time zone.
    let paris = Catalog::french_with_offset_hours(1).with_locale(Locale::En);
    assert_eq!(
        (paris.locale(), paris.time(NOW).as_str()),
        (Locale::En, "19:31")
    );
    // An unknown key reads as itself in every locale.
    for locale in Locale::ALL {
        assert_eq!(
            Catalog::english_utc()
                .with_locale(locale)
                .text("no.such.key"),
            "no.such.key"
        );
    }
    // The plurals of the kinds without a Kubernetes kind read in the locale.
    let french = Catalog::french_utc();
    assert_eq!(french.kind_plural(kd_api::Kind::Owner), "propriétaires");
    assert_eq!(french.kind_plural(kd_api::Kind::Pod), "Pods");
}
