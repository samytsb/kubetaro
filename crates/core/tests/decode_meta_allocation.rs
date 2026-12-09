//! Skipped values are never allocated: decoding Secret metadata
//! whose annotations hold 1 MiB allocates far less than 1 MiB, and a refused full
//! `SecretList` with 1 MiB of `data` allocates almost nothing.
//!
//! This file is its own test binary, with a single test, because it installs a counting
//! global allocator: other tests running at the same time would disturb the count.

// A global allocator implements `GlobalAlloc`, an unsafe trait. This is the only unsafe
// code of the crate; it forwards every call to the system allocator unchanged.
#![allow(unsafe_code)]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use kd_api::Code;
use kd_core::decode_meta::decode_secret_meta_list;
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

/// Decoding must allocate less than this (key names, metadata, interned symbols).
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

/// The witness list with 1 MiB in a non-allowlisted annotation and 1 MiB in
/// `last-applied-configuration` of its first item.
fn metadata_list_with_large_annotations() -> String {
    let json = common::fixture_as_json("meta/secret-witness.list.yaml");
    let mut list: serde_json::Value = serde_json::from_str(&json).expect("fixture JSON");
    let annotations = &mut list["items"][0]["metadata"]["annotations"];
    annotations["example.com/blob"] = one_mib_of_witness();
    annotations["kubectl.kubernetes.io/last-applied-configuration"] = one_mib_of_witness();
    serde_json::to_string(&list).expect("JSON")
}

/// The full SecretList with 1 MiB of `data` in its first item.
fn full_list_with_large_data() -> String {
    let json = common::fixture_as_json("meta/secret-full.list.yaml");
    let mut list: serde_json::Value = serde_json::from_str(&json).expect("fixture JSON");
    list["items"][0]["data"]["password"] = one_mib_of_witness();
    serde_json::to_string(&list).expect("JSON")
}

#[test]
fn skipped_values_are_never_allocated() {
    // The counter works: a 1 MiB buffer is seen.
    let (counted, buffer) = bytes_allocated_by(|| vec![0u8; ONE_MIB]);
    assert!(counted >= ONE_MIB);
    drop(buffer);

    let metadata_json = metadata_list_with_large_annotations();
    assert!(metadata_json.len() > 2 * ONE_MIB);
    let mut interner = Interner::new();
    let (counted, list) =
        bytes_allocated_by(|| decode_secret_meta_list(&metadata_json, &mut interner));
    let list = list.unwrap();
    assert_eq!(list.items.len(), 2);
    assert!(
        counted < BUDGET_BYTES,
        "decoding allocated {counted} bytes for {} bytes of input",
        metadata_json.len()
    );

    let full_json = full_list_with_large_data();
    let mut interner = Interner::new();
    let (counted, result) =
        bytes_allocated_by(|| decode_secret_meta_list(&full_json, &mut interner));
    assert_eq!(result.unwrap_err().code, Code::WatchMetadataUnsupported);
    assert!(counted < BUDGET_BYTES, "refusing allocated {counted} bytes");
}
