# Secret and ConfigMap metadata fixtures

Secrets and ConfigMaps in `PartialObjectMetadata` form (`apiVersion: meta.k8s.io/v1`), and
`PartialObjectMetadataList`s, in YAML (the API server form, timestamps in RFC 3339). Read by
`decode_meta` in `tests/engine/decode_meta_secrets.rs` and
`tests/decode_meta_allocation.rs`.

| File | Case | Expected |
|---|---|---|
| `secret-managed-fields.yaml` | three managers write `f:data` and `f:stringData` (with a duplicate key), plus a non-allowlisted ESO annotation and an ExternalSecret owner | keys `host`, `password`, `token`, `user`; one annotation kept |
| `secret-keys-unknown.yaml` | `managedFields` name only `f:metadata` and `f:type` | `KeyNames::Unknown` (never "key absent") |
| `secret-witness.list.yaml` | a list whose items carry `kd-witness` in `last-applied-configuration` and in `example.com/blob` | only allowlisted annotations kept; no witness in `Debug` or serde output |
| `secret-full.yaml` | negative: a full `Secret` with `data` and `stringData` holding the witness (a watch event object or a targeted GET) | `watch.metadata_unsupported` at `kind`, nothing interned |
| `secret-full.list.yaml` | negative: a full `SecretList` with `data` holding the witness | `watch.metadata_unsupported`, no item decoded |
| `configmap-binary.yaml` | keys from `f:data` and `f:binaryData` | keys `app.yaml`, `logo.png` |
| `configmap.list.yaml` | one good item, one invalid `creationTimestamp` | one item kept, one undecoded (`decode.invalid_timestamp` at `metadata.creationTimestamp`) |
| `configmap-full-item.list.yaml` | negative: a good item, then a full `ConfigMap` item with `data` holding the witness | `watch.metadata_unsupported` at `items[1].kind`, no item decoded, nothing interned |

The 1 MiB annotation is not stored in the fixture: the tests replace the value of
`example.com/blob` (and, in the allocation test, of `last-applied-configuration` and of the
full list `data`) with 1 MiB of witness text before decoding. The allocation test checks that
decoding allocates less than 64 KiB, which proves that skipped values are never allocated.

Any `kind` or `apiVersion` other than the metadata-only ones, on a list, on one of its items
or on a single object, refuses the whole response with `watch.metadata_unsupported`: the
caller stops the watch. Only real decode failures of a metadata item
(an invalid timestamp, a missing name) are recorded as undecoded.

Naming: `secret-<case>.yaml`, `configmap-<case>.yaml`, lists as `<name>.list.yaml`.
