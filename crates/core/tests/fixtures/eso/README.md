# ESO fixtures

ExternalSecret, SecretStore and ClusterSecretStore objects in YAML, as the API server
sends them (`external-secrets.io/v1` first, `v1beta1` as the other supported version;
any other version must come out undecoded), plus ESO CRDs for `preferred_version`. Tests convert them with `common::fixture_as_json` and decode them
with `kd_core::decode_eso`. The test `now` is 2026-11-14T10:00:00Z.

Read by `tests/engine/decode_eso_fixtures.rs` (line 2 of the checklist in
[`crates/core/README.md`](../../../README.md#core-checklist)),
`tests/engine/decode_eso_leak.rs` and `tests/decode_eso_allocation.rs`.

## Files

| File | Case |
|---|---|
| `externalsecret-synced.yaml` | v1, healthy, every kept field set, `refreshInterval: 1h0m0s`, `Ready=True`, `refreshTime`, `binding.name`; witness in `last-applied-configuration` |
| `externalsecret-sync-error.yaml` | `Ready=False` (`SecretSyncedError`), `refreshInterval: 1h30m` |
| `externalsecret-datafrom-template.yaml` | `dataFrom` (`extract`, `find` + `rewrite`), `target.template`, `creationPolicy: Merge`; witnesses in template bodies, rewrite template, True condition message, `last-applied-configuration` |
| `externalsecret-source-refs.yaml` | per-entry `sourceRef.storeRef` (ClusterSecretStore) and `sourceRef.generatorRef` (Password), `dataFrom` with `sourceRef`, `creationPolicy: Orphan` |
| `externalsecret-creation-none.yaml` | `creationPolicy: None`, `refreshInterval: 0s` (no cadence), `refreshTime: null` |
| `externalsecret-unknown-enums.yaml` | v1beta1, unknown store kind, `creationPolicy` and condition status (`Other`), no `refreshInterval` |
| `externalsecret-mixed.list.yaml` | `ExternalSecretList`: one good item (kind and apiVersion from the list), six bad ones becoming `Undecoded` records: malformed fields, no namespace, an unsupported `external-secrets.io/v2` item (`decode.unsupported_version`), and no `secretStoreRef` with an entry that needs it (`decode.missing_field`); witnesses in the bad values |
| `secretstore-kubernetes-healthy.yaml` | SecretStore v1, kubernetes provider, `Ready=True`; base64 witness in the CA bundle |
| `secretstore-access-denied.yaml` | SecretStore v1, aws provider, `Ready=False` with an AccessDenied message holding an access key id (redacted); witness in a session tag |
| `clustersecretstore-fake.yaml` | ClusterSecretStore v1, fake provider; witnesses in `spec.provider.fake.data[].value` and `valueMap` |
| `clustersecretstore.list.yaml` | `ClusterSecretStoreList` (items without kind), one malformed item; witnesses in provider config |
| `crd-externalsecrets-v1.yaml` | storage `v1`, `v1beta1` served: gives `v1` |
| `crd-externalsecrets-v1beta1.yaml` | storage `v1beta1`, `v1alpha1` served: gives `v1beta1` |
| `crd-externalsecrets-future-storage.yaml` | storage `v2`, `v1` served: gives `v1` (the API server converts) |
| `crd-externalsecrets-unsupported.yaml` | only `v1alpha1`: `decode.unsupported_version` |

## Rules

- Only the provider name may be kept from `spec.provider` (`fake`, `aws`, `vault`,
  `kubernetes`); template bodies are never kept, only `has_template`.
- Witnesses (`kd-witness`, base64 `a2Qtd2l0bmVzcw==`) go only in values that must be
  skipped, never in names, labels or references, which are kept.
- Quote condition statuses (`status: "True"`) and `creationPolicy: "None"`.

Naming: `<kind>-<case>.yaml`, lists as `<kind>[-<case>].list.yaml`, CRDs as
`crd-<case>.yaml`.
