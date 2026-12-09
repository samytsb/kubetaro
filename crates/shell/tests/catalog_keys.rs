//! The catalog keys named by kd-shell types exist in kd-catalog and render as French
//! text without a missing parameter. The French sentences of the chains are checked on
//! the live host (`live_runtime/tests.rs`).

use kd_catalog::Catalog;
use kd_shell::{AuthKind, HostError};

#[test]
fn every_auth_kind_has_a_label() {
    let catalog = Catalog::french_utc();
    let kinds = [
        AuthKind::Exec {
            plugin: "aws".to_string(),
        },
        AuthKind::Token,
        AuthKind::ClientCertificate,
        AuthKind::Oidc,
        AuthKind::Anonymous,
        AuthKind::Unsupported {
            name: "gcp".to_string(),
        },
    ];
    for auth in kinds {
        let key = auth.catalog_key();
        let plugin = auth.plugin().unwrap_or_default();
        let name = auth.unsupported_name().unwrap_or_default();
        let label = catalog.text_with(key, &[("plugin", plugin), ("name", name)]);
        assert_ne!(label, key, "{auth:?} has no catalog entry");
        assert!(!label.contains('{') && !label.contains('?'), "{label}");
        if let Some(plugin) = auth.plugin() {
            assert!(label.contains(plugin), "{label}");
        }
        if let Some(name) = auth.unsupported_name() {
            assert!(label.contains(name), "{label}");
        }
    }
}

#[test]
fn every_host_error_has_a_sentence() {
    let catalog = Catalog::french_utc();
    let errors = [
        HostError::EngineFailed {
            code: kd_api::Code::StoreIo,
        },
        HostError::SpawnFailed,
        HostError::EnginePanicked,
        HostError::Stopped,
    ];
    for error in errors {
        let text = catalog.text(error.catalog_key());
        assert_ne!(text, error.catalog_key(), "{error:?} has no entry");
        assert!(!text.contains('{') && !text.contains('?'), "{text}");
    }
}
