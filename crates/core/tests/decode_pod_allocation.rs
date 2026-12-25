//! Skipped Pod fields are never allocated: decoding a Pod
//! with 1 MiB in each env literal value, annotation outside the allowlist, command,
//! termination message and status message allocates far less than 1 MiB.
//!
//! This file is its own test binary, with a single test, because it installs a counting
//! global allocator: other tests running at the same time would disturb the count.

// A global allocator implements `GlobalAlloc`, an unsafe trait. It forwards every call to
// the system allocator unchanged.
#![allow(unsafe_code)]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use kd_core::decode_pod::decode_pod;
use kd_core::model::Interner;
use serde_json::Value;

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

/// Decoding the whole Pod must allocate less than this (metadata, references, statuses).
const BUDGET_BYTES: usize = 64 * 1024;

/// Bytes allocated while running `work`.
fn bytes_allocated_by<T>(work: impl FnOnce() -> T) -> (usize, T) {
    let before = ALLOCATED_BYTES.load(Ordering::SeqCst);
    let result = work();
    let after = ALLOCATED_BYTES.load(Ordering::SeqCst);
    (after - before, result)
}

/// A 1 MiB JSON string holding the witness.
fn one_mib_of_witness() -> Value {
    let unit = "kd-witness ";
    Value::String(unit.repeat(ONE_MIB / unit.len()))
}

/// `full-pod.yaml` with 1 MiB planted in every field the decoder must skip.
fn pod_with_large_skipped_fields() -> (String, usize) {
    let json = common::fixture_as_json("pods/full-pod.yaml");
    let mut pod: Value = serde_json::from_str(&json).expect("fixture JSON");
    let skipped_fields = [
        "/metadata/annotations/example.com~1token",
        "/metadata/annotations/kubectl.kubernetes.io~1last-applied-configuration",
        "/spec/initContainers/0/env/1/value",
        "/spec/containers/0/env/2/value",
        "/spec/ephemeralContainers/0/env/0/value",
        "/spec/containers/0/args/0",
        // `image` is kept since the generic browser: not planted.
        "/status/message",
        "/status/initContainerStatuses/0/state/terminated/message",
        "/status/initContainerStatuses/0/lastState/terminated/message",
        "/status/ephemeralContainerStatuses/0/state/terminated/message",
    ];
    for pointer in skipped_fields {
        let field = pod
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("{pointer} is in the fixture"));
        *field = one_mib_of_witness();
    }
    let json = serde_json::to_string(&pod).expect("JSON");
    (json, skipped_fields.len() * ONE_MIB)
}

#[test]
fn skipped_pod_fields_are_not_allocated() {
    let (json, planted_bytes) = pod_with_large_skipped_fields();
    let mut interner = Interner::new();
    let (allocated, result) = bytes_allocated_by(|| decode_pod(&json, &mut interner));
    let pod = result.expect("the Pod decodes");
    assert_eq!(pod.meta.name.as_str(), "api-6d5f-x2k9");
    assert!(
        allocated < BUDGET_BYTES,
        "decoding allocated {allocated} bytes for {planted_bytes} bytes of skipped fields"
    );
}
