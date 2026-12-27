//! Coverage of the catalog: every code, every kd-api key and every UI key has a text in
//! every locale, rendering never leaves a raw placeholder, and the French texts read as
//! the plan.

use kd_api::catalog::{column_key, eso_state_key, freshness_key};
use kd_api::freshness::AbsenceProof;
use kd_api::rows::EsoSyncState;
use kd_api::view::SortColumn;
use kd_api::{Code, Freshness, Params};
use kd_catalog::{ALL_KEYS, Catalog, Locale, code_params, strings, template};

const NOW: i64 = 1_794_681_060_000;

/// Parameters with a plausible value for every name a code allows.
fn full_params(code: Code) -> Params {
    let spec = code_params(code);
    spec.required
        .iter()
        .chain(spec.optional)
        .map(|name| {
            let value = match *name {
                "at" => (NOW - 60_000).to_string(),
                "count" | "total" | "seconds" | "exit_code" => "3".to_string(),
                other => format!("v-{other}"),
            };
            (name.to_string(), value)
        })
        .collect()
}

/// Only the required parameters.
fn required_params(code: Code) -> Params {
    let all = full_params(code);
    all.into_iter()
        .filter(|(name, _)| code_params(code).required.contains(&name.as_str()))
        .collect()
}

/// The catalog of every locale, times in UTC.
fn catalogs() -> Vec<Catalog> {
    Locale::ALL
        .into_iter()
        .map(|locale| Catalog::french_utc().with_locale(locale))
        .collect()
}

#[test]
fn every_code_renders_a_message_without_placeholders_in_every_locale() {
    for catalog in catalogs() {
        let locale = catalog.locale();
        for code in Code::ALL {
            for params in [full_params(code), required_params(code)] {
                let message = catalog.message(code, &params, NOW);
                assert!(!message.trim().is_empty(), "{locale} {code}: empty message");
                assert!(
                    !message.contains('{'),
                    "{locale} {code}: raw placeholder in {message}"
                );
                // `?` would mark a missing value: no code message has a real question
                // mark.
                assert!(
                    !message.contains('?'),
                    "{locale} {code}: missing value in {message}"
                );
                let label = catalog.label(code, &params, NOW);
                assert!(
                    !label.contains('{') && !label.trim().is_empty(),
                    "{locale} {code}: {label}"
                );
                if let Some(action) = catalog.action(code, &params, NOW) {
                    assert!(
                        !action.contains('{') && !action.trim().is_empty(),
                        "{locale} {code}"
                    );
                }
            }
        }
    }
}

#[test]
fn every_api_key_has_an_entry() {
    let freshness = [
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
    ];
    for locale in Locale::ALL {
        for value in &freshness {
            assert!(
                strings::lookup(locale, freshness_key(value)).is_some(),
                "{locale} {value:?}"
            );
        }
        for state in [
            EsoSyncState::Failing,
            EsoSyncState::Late,
            EsoSyncState::Synced,
            EsoSyncState::Unknown,
        ] {
            assert!(
                strings::lookup(locale, eso_state_key(state)).is_some(),
                "{locale} {state:?}"
            );
        }
        every_column_has_an_entry(locale);
    }
}

fn every_column_has_an_entry(locale: Locale) {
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
        assert!(
            strings::lookup(locale, column_key(column)).is_some(),
            "{locale} {column:?}"
        );
    }
}

#[test]
fn every_connection_key_has_a_well_formed_entry() {
    use kd_api::catalog::{CONNECTION_KEYS, access_limit_key, connection_state_key, identity_key};
    use kd_api::connection::{
        AccessLimitReason, ConnectionFailure, ConnectionState, IdentityStatus,
    };
    for locale in Locale::ALL {
        for key in CONNECTION_KEYS {
            let text = strings::lookup(locale, key)
                .unwrap_or_else(|| panic!("{locale}: missing entry for {key}"));
            assert!(template::is_well_formed(text), "{locale} {key}: {text}");
        }
    }
    let states = [
        ConnectionState::Offline,
        ConnectionState::Starting,
        ConnectionState::AwaitingApproval {
            plugin: "aws".to_string(),
        },
        ConnectionState::Connecting {
            plugin: None,
            stderr_tail: Vec::new(),
        },
        ConnectionState::Interactive {
            plugin: "kubelogin".to_string(),
            url: Some("https://microsoft.com/devicelogin".to_string()),
            device_code: Some("ABCD".to_string()),
            stderr_tail: Vec::new(),
        },
        ConnectionState::Connected,
        ConnectionState::Failed {
            failure: ConnectionFailure::new(Code::AuthPluginTimeout, Params::new()),
        },
    ];
    for state in &states {
        assert!(CONNECTION_KEYS.contains(&connection_state_key(state)));
    }
    for identity in [
        IdentityStatus::Unconfirmed,
        IdentityStatus::Unavailable,
        IdentityStatus::Confirmed {
            user: "u".to_string(),
            groups: Vec::new(),
        },
    ] {
        assert!(CONNECTION_KEYS.contains(&identity_key(&identity)));
    }
    let cap = AccessLimitReason::NamespaceCap {
        tracked: 50,
        total: 83,
        untracked: Vec::new(),
    };
    let catalog = Catalog::french_utc();
    assert_eq!(
        catalog.text_with(access_limit_key(&cap), &[("count", "50"), ("total", "83")]),
        "50 namespaces sur 83 (plafond)"
    );
    let interactive = catalog.text_with(
        connection_state_key(&states[4]),
        &[
            ("context", "aks-shared-dev"),
            ("url", "https://microsoft.com/devicelogin"),
            ("code", "ABCD"),
        ],
    );
    assert_eq!(
        interactive,
        "Connexion à aks-shared-dev\u{a0}: ouvrez https://microsoft.com/devicelogin et saisissez le code ABCD"
    );
}

#[test]
fn relogin_and_cluster_wide_refusals_read_as_the_plan() {
    let catalog = Catalog::french_utc();
    let params = |pairs: &[(&str, &str)]| -> Params {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    };
    let expired = params(&[
        ("context", "prod-eu-west"),
        ("plugin", "aws"),
        ("command", "aws sso login --profile prod"),
    ]);
    assert_eq!(
        catalog
            .action(Code::AuthCredentialsExpired, &expired, NOW)
            .as_deref(),
        Some("Relancer aws sso login --profile prod dans un terminal, puis réessayer")
    );
    let cluster = params(&[
        ("kind", "Secret"),
        ("verb", "list, watch"),
        ("resource", "secrets"),
        ("user", "dev"),
    ]);
    assert_eq!(
        catalog.message(Code::RbacForbidden, &cluster, NOW),
        "Accès refusé (403)\u{a0}: list, watch secrets sur tout le cluster pour dev"
    );
}

#[test]
fn every_ui_key_has_a_well_formed_entry() {
    for locale in Locale::ALL {
        for key in ALL_KEYS {
            let plain = strings::lookup(locale, key);
            let counted = strings::is_counted(key);
            assert!(
                plain.is_some() || counted,
                "{locale}: missing entry for {key}"
            );
            let one = || strings::lookup(locale, &format!("{key}.one")).unwrap_or_default();
            let templates: Vec<&str> = if counted {
                vec![
                    one(),
                    strings::lookup(locale, &format!("{key}.other")).unwrap_or_default(),
                ]
            } else {
                plain.into_iter().collect()
            };
            for text in templates {
                assert!(!text.trim().is_empty(), "{locale}: {key} is empty");
                assert!(template::is_well_formed(text), "{locale} {key}: {text}");
            }
            if counted {
                assert!(
                    template::placeholders(one()).contains(&"count"),
                    "{locale} {key}"
                );
            }
        }
    }
}

#[test]
fn ds2_edges_and_s1_badges_read_as_the_plan() {
    let catalog = Catalog::french_utc();
    let none = Params::new();
    assert_eq!(
        catalog.label(Code::EdgeEnvFrom, &none, NOW),
        "importe via envFrom"
    );
    assert_eq!(
        catalog.label(Code::EdgeImagePull, &none, NOW),
        "tire l'image avec"
    );
    assert_eq!(catalog.label(Code::EdgeOwnedBy, &none, NOW), "appartient à");
    assert_eq!(
        catalog.label(Code::RuleKeyMissingSyncFailed, &none, NOW),
        "clé absente, synchro en échec"
    );
    assert_eq!(
        catalog.label(Code::RuleKeyUnmapped, &none, NOW),
        "clé non mappée par l'ExternalSecret"
    );
}

#[test]
fn parity_pass_strings_are_listed_and_counted() {
    use kd_catalog::keys;
    let counted = [
        keys::CHAIN_GROUP_HIDDEN,
        keys::CONTEXT_FILE_COUNT,
        keys::CONTEXT_FROM_FILE,
        keys::CONTEXT_FROM_FILES,
        keys::CONTEXT_OPENED_DAYS_AGO,
        keys::CONTEXT_FILE_CONTEXTS,
    ];
    let plain = [
        keys::CHAIN_TITLE_POD_READY_WARNING,
        keys::CHAIN_COPY_CONTEXT,
        keys::ACTION_OPEN_KIND,
        keys::ACTION_OPEN_KIND_ELIDED,
        keys::CONTEXT_HEADING,
        keys::HINT_NAVIGATE,
        keys::HINT_OPEN,
        keys::HINT_WHY,
    ];
    for locale in Locale::ALL {
        for key in counted {
            assert!(ALL_KEYS.contains(&key), "{key} not in ALL_KEYS");
            assert!(strings::is_counted(key), "{key} is not counted");
            for form in ["one", "other"] {
                assert!(
                    strings::lookup(locale, &format!("{key}.{form}")).is_some(),
                    "{locale}: {key}.{form} has no text"
                );
            }
        }
        for key in plain {
            assert!(ALL_KEYS.contains(&key), "{key} not in ALL_KEYS");
            assert!(
                strings::lookup(locale, key).is_some(),
                "{locale}: {key} has no text"
            );
        }
        // Every key hint label exists.
        for hint in kd_catalog::PICKER_FOOTER_HINTS
            .iter()
            .chain(kd_catalog::PICKER_FILE_FOOTER_HINTS.iter())
        {
            assert!(
                strings::lookup(locale, hint.label).is_some(),
                "{locale}: {}",
                hint.label
            );
            assert!(!hint.keys.is_empty());
        }
    }
}

#[test]
fn parity_pass_strings_use_proper_french() {
    let catalog = Catalog::french_utc();
    assert_eq!(
        catalog.text(kd_catalog::keys::CHAIN_TITLE_POD_READY_WARNING),
        "Ce Pod est Ready, avec un avertissement"
    );
    assert_eq!(catalog.text(kd_catalog::keys::HINT_WHY), "pourquoi\u{a0}?");
}

#[test]
fn the_context_switch_confirmation_names_both_contexts_in_mono() {
    use kd_catalog::{joined_segments, keys};
    for key in [
        keys::CONTEXT_SWITCH_TITLE,
        keys::CONTEXT_SWITCH_BODY,
        keys::CONTEXT_SWITCH_CONFIRM,
        keys::CONTEXT_SWITCH_CANCEL,
    ] {
        assert!(ALL_KEYS.contains(&key), "{key} not in ALL_KEYS");
        for locale in Locale::ALL {
            assert!(
                strings::lookup(locale, key).is_some(),
                "{locale}: {key} has no text"
            );
        }
    }
    let catalog = Catalog::french_utc();
    let switch = catalog.context_switch("kind-s1", "prod-eu-west");
    assert_eq!(switch.title, "Changer de contexte\u{a0}?");
    assert_eq!(switch.confirm, "Ouvrir");
    assert_eq!(switch.cancel, "Annuler");
    assert_eq!(
        joined_segments(&switch.body),
        "Quitter kind-s1 pour ouvrir prod-eu-west\u{a0}? Le dialogue et la chaîne ouverts seront fermés."
    );
    let mono: Vec<&str> = switch
        .body
        .iter()
        .filter(|segment| segment.mono)
        .map(|segment| segment.text.as_str())
        .collect();
    assert_eq!(mono, ["kind-s1", "prod-eu-west"]);
    // A value is never spaced or filled again: a name with " ?" stays as it is.
    let odd = catalog.context_switch("a ?", "{to}");
    assert!(
        odd.body
            .iter()
            .any(|segment| segment.mono && segment.text == "a ?")
    );
    assert!(
        odd.body
            .iter()
            .any(|segment| segment.mono && segment.text == "{to}")
    );
    // A missing value is marked, an unknown key shows itself.
    let missing = catalog.text_segments(keys::CONTEXT_SWITCH_BODY, &[("from", "x")]);
    assert!(joined_segments(&missing).contains("ouvrir ?"));
    assert_eq!(
        joined_segments(&catalog.text_segments("no.such.key", &[])),
        "no.such.key"
    );
}

#[test]
fn counted_access_lines_agree_with_their_number() {
    use kd_api::connection::AccessLimitReason;
    use kd_catalog::keys;
    let catalog = Catalog::french_utc();
    let rights = |count: usize| AccessLimitReason::Rights {
        namespaces: (0..count).map(|index| format!("ns-{index}")).collect(),
        code: Code::RbacForbidden,
        params: Params::new(),
        can_i: None,
    };
    assert_eq!(
        catalog.access_limit(&rights(1)),
        "Vue limitée à 1 namespace (droits)"
    );
    assert_eq!(
        catalog.access_limit(&rights(3)),
        "Vue limitée à 3 namespaces (droits)"
    );
    let cap = |tracked: u32, total: u32| AccessLimitReason::NamespaceCap {
        tracked,
        total,
        untracked: Vec::new(),
    };
    assert_eq!(
        catalog.access_limit(&cap(1, 83)),
        "1 namespace sur 83 (plafond)"
    );
    assert_eq!(
        catalog.access_limit(&cap(50, 1_083)),
        "50 namespaces sur 1\u{a0}083 (plafond)"
    );
    let unreadable = AccessLimitReason::Unreadable {
        code: Code::RbacForbidden,
        params: Params::new(),
        can_i: None,
    };
    assert_eq!(
        catalog.access_limit(&unreadable),
        "non lisible\u{a0}: droits insuffisants"
    );
    assert_eq!(
        catalog.limited_view(1),
        "Vue limitée à 1 namespace (droits)"
    );
    assert_eq!(
        catalog.limited_view(2),
        "Vue limitée à 2 namespaces (droits)"
    );
    assert!(strings::is_counted(keys::EMPTY_LIMITED_VIEW));
    for key in ["access.limited_by_rights", "access.namespace_cap"] {
        assert!(strings::is_counted(key), "{key} is not counted");
        // The plain form stays for the callers of `access_limit_key`.
        for locale in Locale::ALL {
            assert!(strings::lookup(locale, key).is_some(), "{locale} {key}");
        }
    }
    // Code messages that count a noun agree too.
    let one = [("count", "1"), ("total", "4")]
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    assert_eq!(
        catalog.message(Code::RbacNamespaceCap, &one, NOW),
        "1 namespace sur 4 (plafond)"
    );
    let decode = [("count", "1"), ("kind", "Pod")]
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    assert_eq!(
        catalog.message(Code::IncompleteDecode, &decode, NOW),
        "Chaîne incomplète\u{a0}: 1 objet Pod non décodé"
    );
}

#[test]
fn every_code_also_renders_with_a_count_of_zero_and_one() {
    for catalog in catalogs() {
        let locale = catalog.locale();
        for code in Code::ALL {
            if !code_params(code).allows("count") {
                continue;
            }
            for count in ["0", "1"] {
                let mut params = full_params(code);
                params.insert("count".to_string(), count.to_string());
                let message = catalog.message(code, &params, NOW);
                assert!(
                    !message.contains('{') && !message.contains('?'),
                    "{locale} {code}: {message}"
                );
                assert!(!message.trim().is_empty(), "{locale} {code}");
            }
        }
    }
}

#[test]
fn cluster_scope_refusals_say_cluster_scope() {
    let catalog = Catalog::french_utc();
    let params = |pairs: &[(&str, &str)]| -> Params {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    };
    let store = params(&[
        ("kind", "ClusterSecretStore"),
        ("verb", "list, watch"),
        ("resource", "clustersecretstores"),
        ("user", "dev"),
    ]);
    assert_eq!(
        catalog.message(Code::RbacForbidden, &store, NOW),
        "Accès refusé (403)\u{a0}: list, watch clustersecretstores au niveau du cluster pour dev"
    );
    assert_eq!(
        catalog.action(Code::RbacForbidden, &store, NOW).as_deref(),
        Some("Vérifier les droits avec kubectl auth can-i")
    );
    let anonymous = params(&[
        ("kind", "ClusterSecretStore"),
        ("verb", "list, watch"),
        ("resource", "clustersecretstores"),
    ]);
    assert_eq!(
        catalog.message(Code::RbacForbidden, &anonymous, NOW),
        "Accès refusé (403)\u{a0}: list, watch clustersecretstores au niveau du cluster"
    );
    assert_eq!(
        catalog.message(
            Code::RbacForbidden,
            &params(&[("kind", "ClusterSecretStore")]),
            NOW
        ),
        "Lecture refusée (403)\u{a0}: ClusterSecretStore (ressource du cluster)"
    );
    // A namespaced kind refused cluster-wide keeps "sur tout le cluster".
    let pods = params(&[
        ("kind", "Pod"),
        ("verb", "list, watch"),
        ("resource", "pods"),
        ("user", "dev"),
    ]);
    assert_eq!(
        catalog.message(Code::RbacForbidden, &pods, NOW),
        "Accès refusé (403)\u{a0}: list, watch pods sur tout le cluster pour dev"
    );
}

#[test]
fn every_detail_key_has_a_well_formed_entry() {
    use kd_api::catalog::DETAIL_KEYS;
    for locale in Locale::ALL {
        for key in DETAIL_KEYS {
            let text = strings::lookup(locale, key)
                .unwrap_or_else(|| panic!("{locale}: missing entry for {key}"));
            assert!(!text.trim().is_empty(), "{locale}: {key} is empty");
            assert!(template::is_well_formed(text), "{locale} {key}: {text}");
        }
    }
    let catalog = Catalog::french_utc();
    let tabs: Vec<String> = kd_api::detail::DetailTab::ALL
        .into_iter()
        .map(|tab| catalog.detail_tab(tab))
        .collect();
    assert_eq!(
        tabs,
        [
            "Vue d'ensemble",
            "Pourquoi",
            "Ressources",
            "Historique",
            "Analyses",
            "Applications",
            "Scans",
            "Événements",
            "Logs",
            "Fichiers",
            "YAML"
        ]
        .map(str::to_string)
    );
}

fn params_of(pairs: &[(&str, &str)]) -> Params {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[test]
fn an_action_the_app_cannot_send_names_what_can_in_every_language() {
    let target = params_of(&[("kind", "ClusterRole"), ("name", "team:odd")]);
    for locale in Locale::ALL {
        let catalog = Catalog::french_utc().with_locale(locale);
        let action = catalog.action(Code::ProtectedInvalidTarget, &target, NOW);
        assert!(
            action.is_some_and(|action| action.contains("kubectl")),
            "{locale}"
        );
    }
}

#[test]
fn a_refused_reading_gives_the_command_the_host_knows_in_every_language() {
    let command = "kubectl auth can-i get pods --namespace=payments";
    // A kind without a namespace has words of its own.
    for kind in ["Pod", "ClusterSecretStore"] {
        let refused = params_of(&[("kind", kind), ("command", command)]);
        for locale in Locale::ALL {
            let catalog = Catalog::french_utc().with_locale(locale);
            let action = catalog.action(Code::RbacForbidden, &refused, NOW);
            assert!(
                action.is_some_and(|action| action.contains(command)),
                "{locale}, {kind}"
            );
        }
    }
}

#[test]
fn log_states_and_errors_read_as_the_plan() {
    use kd_api::detail::LogState;
    let catalog = Catalog::french_utc();
    let params = |pairs: &[(&str, &str)]| -> Params {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    };
    // A 403 names the permission `get pods/log`.
    let forbidden = LogState::Failed {
        code: Code::RbacForbidden,
        params: params(&[
            ("kind", "Pod"),
            ("verb", "get"),
            ("resource", "pods/log"),
            ("namespace", "payments"),
        ]),
    };
    assert_eq!(
        catalog.log_state(&forbidden, "app", NOW),
        "Accès refusé (403)\u{a0}: get pods/log dans payments"
    );
    // No previous container.
    let no_previous = LogState::Failed {
        code: Code::LogsNoPreviousContainer,
        params: params(&[("container", "app")]),
    };
    assert_eq!(
        catalog.log_state(&no_previous, "app", NOW),
        "Aucun conteneur précédent pour app"
    );
    // A cut stream offers "Reprendre" from the time of the cut.
    let cut = LogState::Cut {
        at: Some(NOW - 60_000),
        code: Code::WatchUnreachable,
    };
    assert_eq!(catalog.log_state(&cut, "app", NOW), "Flux coupé à 18:30");
    assert_eq!(catalog.text(kd_catalog::keys::LOGS_RESUME), "Reprendre");
    // The pill of a view that does not follow the end counts the new lines.
    assert_eq!(
        catalog.text_count(kd_catalog::detail::keys::LOGS_NEW_LINES, 12, &[]),
        "12 nouvelles lignes · reprendre"
    );
    assert_eq!(
        catalog.text_count(kd_catalog::detail::keys::LOGS_NEW_LINES, 1, &[]),
        "1 nouvelle ligne · reprendre"
    );
    // The level control, the run control and the toggles.
    assert_eq!(
        [
            kd_catalog::detail::keys::LOGS_LEVEL_ALL,
            kd_catalog::detail::keys::LOGS_LEVEL_ERROR,
            kd_catalog::detail::keys::LOGS_LEVEL_WARN,
            kd_catalog::detail::keys::LOGS_LEVEL_INFO,
            kd_catalog::detail::keys::LOGS_CURRENT,
            kd_catalog::detail::keys::LOGS_WRAP,
            kd_catalog::detail::keys::LOGS_PAUSED,
        ]
        .map(|key| catalog.text(key)),
        [
            "Tous",
            "Erreur",
            "Avert.",
            "Info",
            "Actuelle",
            "Retour à la ligne",
            "En pause"
        ]
        .map(str::to_string)
    );
    let waiting = LogState::WaitingToStart {
        reason: Some("ContainerCreating".to_string()),
    };
    assert_eq!(
        catalog.log_state(&waiting, "app", NOW),
        "Le conteneur app n'a pas encore démarré (ContainerCreating)"
    );
    assert_eq!(
        catalog.log_state(&LogState::Streaming, "app", NOW),
        "En direct"
    );
    for key in [
        kd_catalog::keys::LOGS_PREVIOUS,
        kd_catalog::keys::LOGS_FOLLOW,
        kd_catalog::keys::LOGS_SEARCH,
        kd_catalog::keys::ACTION_COPY,
    ] {
        assert!(ALL_KEYS.contains(&key), "{key} not in ALL_KEYS");
    }
    assert_eq!(
        [
            catalog.text(kd_catalog::keys::LOGS_PREVIOUS),
            catalog.text(kd_catalog::keys::LOGS_FOLLOW),
            catalog.text(kd_catalog::keys::LOGS_SEARCH),
            catalog.text(kd_catalog::keys::ACTION_COPY),
        ],
        ["Précédente", "Suivre", "Rechercher", "Copier"].map(str::to_string)
    );
    assert_eq!(
        catalog.text(kd_catalog::keys::DETAIL_KEYS_UNKNOWN),
        "clés inconnues"
    );
    assert_eq!(
        catalog.message(Code::DetailOffline, &Params::new(), NOW),
        "Hors ligne\u{a0}: le YAML et les logs demandent une connexion au cluster"
    );
}

#[test]
fn every_protected_key_has_a_well_formed_entry() {
    use kd_api::catalog::PROTECTED_KEYS;
    for locale in Locale::ALL {
        for key in PROTECTED_KEYS {
            let text = strings::lookup(locale, key)
                .unwrap_or_else(|| panic!("{locale}: missing entry for {key}"));
            assert!(!text.trim().is_empty(), "{locale}: {key} is empty");
            assert!(template::is_well_formed(text), "{locale} {key}: {text}");
        }
    }
}

#[test]
fn every_overview_range_has_a_label() {
    use kd_api::OverviewRange;
    use kd_api::catalog::{OVERVIEW_KEYS, overview_range_key};
    for range in OverviewRange::ALL {
        assert!(OVERVIEW_KEYS.contains(&overview_range_key(range)));
    }
    for locale in Locale::ALL {
        for key in OVERVIEW_KEYS {
            let text = strings::lookup(locale, key)
                .unwrap_or_else(|| panic!("{locale}: missing entry for {key}"));
            assert!(template::is_well_formed(text), "{locale} {key}: {text}");
        }
    }
    assert_eq!(
        strings::lookup(Locale::Fr, overview_range_key(OverviewRange::Week)),
        Some("7\u{a0}j")
    );
}

#[test]
fn protected_actions_read_as_the_plan() {
    use kd_api::protected::{ExecShellChoice, ProtectedAction};
    use kd_api::{Kind, ObjectKey};
    let catalog = Catalog::french_utc();
    let exec = ProtectedAction::Exec {
        pod: ObjectKey::namespaced(Kind::Pod, "payments", "api-0"),
        container: "app".to_string(),
        shell: ExecShellChoice::Bash,
        language: "fr".to_string(),
    };
    assert_eq!(
        catalog.protected_action(&exec),
        "Ouvrir un shell bash dans le conteneur app"
    );
    let deployment = ObjectKey::namespaced(
        Kind::Resource(kd_api::ResourceId::of("apps", "deployments")),
        "payments",
        "api",
    );
    assert_eq!(
        catalog.protected_action(&ProtectedAction::Scale {
            object: deployment.clone(),
            replicas: 5,
        }),
        "Mettre à l'échelle à 5"
    );
    assert_eq!(
        catalog.protected_action(&ProtectedAction::Restart {
            object: deployment.clone(),
        }),
        "Redémarrer les Pods (rollout restart)"
    );
    // A cordon and a suspend name the value they set; a trigger and a drain what runs.
    let node = ObjectKey::cluster(
        Kind::Resource(kd_api::ResourceId::of("", "nodes")),
        "worker-1",
    );
    let cron_job = ObjectKey::namespaced(
        Kind::Resource(kd_api::ResourceId::of("batch", "cronjobs")),
        "payments",
        "backup",
    );
    let application = ObjectKey::namespaced(
        Kind::Resource(kd_api::ResourceId::of("argoproj.io", "applications")),
        "argocd",
        "shop",
    );
    for (action, text) in [
        (
            ProtectedAction::Cordon {
                object: node.clone(),
                unschedulable: true,
            },
            "Mettre spec.unschedulable à true (kubectl cordon)",
        ),
        (
            ProtectedAction::Cordon {
                object: node.clone(),
                unschedulable: false,
            },
            "Mettre spec.unschedulable à false (kubectl uncordon)",
        ),
        (
            ProtectedAction::Suspend {
                object: cron_job.clone(),
                suspend: true,
            },
            "Mettre spec.suspend à true",
        ),
        (
            ProtectedAction::Suspend {
                object: cron_job.clone(),
                suspend: false,
            },
            "Mettre spec.suspend à false",
        ),
        (
            ProtectedAction::Trigger {
                object: cron_job.clone(),
            },
            "Créer maintenant un Job depuis son modèle (kubectl create job --from)",
        ),
        (
            ProtectedAction::Drain {
                object: node,
                language: "fr".to_string(),
            },
            "Lancer kubectl drain dans un terminal",
        ),
        (
            ProtectedAction::Sync {
                object: application.clone(),
                prune: false,
            },
            "Lancer une synchronisation sans prune (argocd app sync)",
        ),
        (
            ProtectedAction::Sync {
                object: application.clone(),
                prune: true,
            },
            "Lancer une synchronisation avec prune (argocd app sync --prune)",
        ),
        (
            ProtectedAction::RollBackApplication {
                object: application.clone(),
                version: 12,
                prune: false,
            },
            "Revenir à une version de l'historique sans prune (argocd app rollback)",
        ),
        (
            ProtectedAction::RollBackApplication {
                object: application,
                version: 12,
                prune: true,
            },
            "Revenir à une version de l'historique avec prune (argocd app rollback --prune)",
        ),
        (
            ProtectedAction::Rollback {
                object: deployment.clone(),
                revision: None,
            },
            "Remettre le modèle de Pod de la version précédente (kubectl rollout undo)",
        ),
        (
            ProtectedAction::Rollback {
                object: deployment,
                revision: Some(3),
            },
            "Remettre le modèle de Pod de la version 3 (kubectl rollout undo --to-revision=3)",
        ),
    ] {
        assert_eq!(catalog.protected_action(&action), text);
    }
    // A cordon of a Node (no namespace) names the Node alone; the drain script its
    // context as it is.
    let mut node_params = Params::new();
    node_params.insert("kind".to_string(), "Node".to_string());
    node_params.insert("name".to_string(), "worker-1".to_string());
    node_params.insert("user".to_string(), "jane".to_string());
    assert_eq!(
        catalog.message(Code::CordonForbidden, &node_params, NOW),
        "Cordonnage ou décordonnage de Node worker-1 refusé (403) pour jane"
    );
    let texts = catalog.drain_script_texts("worker-1", "prod: eu");
    assert_eq!(
        texts.header,
        "Drainage du Node worker-1 · contexte prod: eu"
    );
    assert_eq!(texts.press_enter, "Appuyez sur Entrée pour fermer");
    let mut forbidden = Params::new();
    forbidden.insert("namespace".to_string(), "payments".to_string());
    forbidden.insert("name".to_string(), "db".to_string());
    forbidden.insert(
        "command".to_string(),
        "kubectl auth can-i get secrets --namespace=payments --context=dev".to_string(),
    );
    assert_eq!(
        catalog.message(Code::RevealForbidden, &forbidden, NOW),
        "Lecture du Secret payments/db refusée (403)"
    );
    assert_eq!(
        catalog
            .action(Code::RevealForbidden, &forbidden, NOW)
            .as_deref(),
        Some(
            "Vérifier les droits\u{a0}: kubectl auth can-i get secrets --namespace=payments --context=dev"
        )
    );
    // The other failures of the full read name the Secret, never a key.
    let mut secret = Params::new();
    secret.insert("namespace".to_string(), "payments".to_string());
    secret.insert("name".to_string(), "db".to_string());
    for code in [
        Code::RevealSecretAbsent,
        Code::RevealTooLarge,
        Code::RevealInvalidAnswer,
    ] {
        let message = catalog.message(code, &secret, NOW);
        assert!(message.contains("payments/db"), "{code}: {message}");
    }
    let texts = catalog.exec_script_texts(kd_catalog::ExecScriptValues {
        namespace: "payments",
        pod: "api-0",
        container: "app",
        context: "dev",
        debug_command: "kubectl debug -it api-0",
    });
    assert_eq!(
        texts.no_shell_hint,
        "pas de shell dans ce conteneur\u{a0}? essayez kubectl debug -it api-0"
    );
    assert_eq!(texts.press_enter, "Appuyez sur Entrée pour fermer");
    assert_eq!(
        texts.header,
        "Shell dans payments/api-0 (app) · contexte dev"
    );
    // The login script of "Lancer dans un terminal": French spacing in the template
    // only, the command as it is.
    let login = catalog.login_script_texts("aws sso login --profile a:b");
    assert_eq!(
        login.header,
        "Reconnexion\u{a0}: aws sso login --profile a:b"
    );
    assert_eq!(
        login.retry,
        "Une fois connecté, revenez dans l'app et cliquez sur «\u{a0}Réessayer\u{a0}»"
    );
    assert_eq!(login.press_enter, "Appuyez sur Entrée pour fermer");
    let english = kd_catalog::Catalog::english().login_script_texts("az login");
    assert_eq!(english.header, "Sign in again: az login");
}
