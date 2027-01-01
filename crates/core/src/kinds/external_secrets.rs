//! External Secrets (group `external-secrets.io`): the hooks of its stores in the generic
//! browser. The severity of a row comes from the `Ready` column the CRDs print: a store that is
//! not ready fails, as in "Problèmes" (rule I3).
//!
//! The ExternalSecrets have a page of their own, and the other kinds of the group the default
//! hooks ([`super::enricher_for`]).

use kd_api::resources::{KindCategory, ResourceKind};
use kd_api::rows::Severity;
use kd_api::view::ListView;

use super::cert_manager::{columns, ready_severity};
use super::{KindEnricher, KindRef, RowCells};

/// The hooks of the SecretStores and the ClusterSecretStores.
#[derive(Debug, Clone, Copy, Default)]
pub struct SecretStoreKinds;

impl KindEnricher for SecretStoreKinds {
    fn views(&self, _: &ResourceKind) -> &'static [ListView] {
        super::FAILING
    }

    fn category(&self) -> KindCategory {
        KindCategory::Custom
    }

    fn kinds(&self) -> &'static [KindRef] {
        &[]
    }

    fn severity(&self, _: &ResourceKind, row: RowCells<'_>) -> Severity {
        ready_severity(row.text(columns::READY))
    }
}
