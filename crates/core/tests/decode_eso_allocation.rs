//! Skipped ESO values are never allocated:
//! decoding a ClusterSecretStore whose `spec.provider.fake.data[].value` holds 1 MiB, or
//! an ExternalSecret whose template body, `rewrite` template and
//! `last-applied-configuration` hold 1 MiB each, allocates far less than 1 MiB.
//!
//! This file is its own test binary, with a single test, because it installs a counting
//! global allocator: other tests running at the same time would disturb the count.

// A global allocator implements `GlobalAlloc`, an unsafe trait. This test forwards every
// call to the system allocator unchanged.
#![allow(unsafe_code)]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use kd_core::decode_eso::{decode_external_secret_list, decode_secret_store};
use kd_core::model::Interner;

/// Total bytes requested from the allocator since the start of the program.
static ALLOCATED_BYTES: AtomicUsize = AtomicUsize::new(0);

/// The system allocator, counting the bytes it hands out.
struct CountingAllocator;

// SAFETY: every method forwards to `System` with the arguments it received, so the
// `GlobalAlloc` contract holds exactly as it does for `System`.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATED_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller upholds the contract of `GlobalAlloc::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: `pointer` was returned by `alloc` above, that is by `System`.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

/// One mebibyte.
const ONE_MIB: usize = 1024 * 1024;

/// Decoding must allocate less than this (metadata, kept fields, interned symbols).
const BUDGET_BYTES: usize = 64 * 1024;

/// Bytes allocated while running `work`.
fn bytes_allocated_by<T>(work: impl FnOnce() -> T) -> (usize, T) {
    let before = ALLOCATED_BYTES.load(Ordering::SeqCst);
    let result = work();
    let after = ALLOCATED_BYTES.load(Ordering::SeqCst);
    (after - before, result)
}

/// A 1 MiB JSON string value holding the witness.
fn one_mib_of_witness() -> serde_json::Value {
    let unit = "kd-witness ";
    serde_json::Value::String(unit.repeat(ONE_MIB / unit.len()))
}

/// The fake ClusterSecretStore with 1 MiB in its first provider data value.
fn store_with_large_provider_value() -> String {
    let json = common::fixture_as_json("eso/clustersecretstore-fake.yaml");
    let mut store: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    store["spec"]["provider"]["fake"]["data"][0]["value"] = one_mib_of_witness();
    serde_json::to_string(&store).expect("serializable")
}

/// An `ExternalSecretList` holding the template fixture with 1 MiB in its template body,
/// 1 MiB in its `rewrite` template and 1 MiB in `last-applied-configuration`.
fn list_with_large_templates() -> String {
    let json = common::fixture_as_json("eso/externalsecret-datafrom-template.yaml");
    let mut item: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    item["spec"]["target"]["template"]["data"]["dsn"] = one_mib_of_witness();
    item["spec"]["dataFrom"][1]["rewrite"][1]["transform"]["template"] = one_mib_of_witness();
    item["metadata"]["annotations"]["kubectl.kubernetes.io/last-applied-configuration"] =
        one_mib_of_witness();
    let list = serde_json::json!({
        "apiVersion": "external-secrets.io/v1",
        "kind": "ExternalSecretList",
        "metadata": {"resourceVersion": "1"},
        "items": [item],
    });
    serde_json::to_string(&list).expect("serializable")
}

#[test]
fn skipped_eso_values_are_never_allocated() {
    // The counter works: a 1 MiB buffer is seen.
    let (counted, buffer) = bytes_allocated_by(|| vec![0u8; ONE_MIB]);
    assert!(counted >= ONE_MIB);
    drop(buffer);

    let store_json = store_with_large_provider_value();
    assert!(store_json.len() > ONE_MIB);
    let mut interner = Interner::new();
    let (counted, store) = bytes_allocated_by(|| decode_secret_store(&store_json, &mut interner));
    assert_eq!(store.unwrap().provider.as_deref(), Some("fake"));
    assert!(
        counted < BUDGET_BYTES,
        "decoding the store allocated {counted} bytes for {} bytes of input",
        store_json.len()
    );

    let list_json = list_with_large_templates();
    assert!(list_json.len() > 3 * ONE_MIB);
    let mut interner = Interner::new();
    let (counted, list) =
        bytes_allocated_by(|| decode_external_secret_list(&list_json, &mut interner));
    let list = list.unwrap();
    assert_eq!(list.items.len(), 1);
    assert!(list.items[0].has_template);
    assert!(
        counted < BUDGET_BYTES,
        "decoding the ExternalSecret list allocated {counted} bytes for {} bytes of input",
        list_json.len()
    );
}
