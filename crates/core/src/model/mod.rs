//! The compact model shared by every module (always compiled).
//!
//! Modules depend on each other only through this model and `kd-api`.
//!
//! Conventions:
//! - timestamps are [`kd_api::UnixMillis`]; RFC 3339 parsing uses `jiff` ([`time`]);
//! - repeated strings are [`Sym`]s from the engine [`Interner`];
//! - UIDs are [`Uid`]s (16 bytes);
//! - raw messages from the cluster are [`RawMessage`]s (sanitized);
//! - no type of this module can hold a Secret value, a `last-applied-configuration`, a
//!   provider configuration value, a template body or an env literal value.

pub mod condition;
pub mod delta;
pub mod eso;
pub mod event;
#[cfg(any(test, feature = "testkit"))]
pub mod fixture;
pub mod interner;
pub mod meta;
pub mod pod;
pub mod pod_index;
pub mod pod_status;
pub mod quantity;
pub mod secret;
pub mod state;
pub mod text;
pub mod time;
pub mod uid;
pub mod undecoded;
pub mod wire;

pub use condition::{Condition, ConditionStatus};
pub use delta::{Delta, DeltaOp};
pub use eso::{ExternalSecret, SecretStore, StoreScope, sync_state};
pub use event::EventCompact;
#[cfg(any(test, feature = "testkit"))]
pub use fixture::StateFixture;
pub use interner::{Interner, Sym};
pub use meta::{KeyNames, Meta, OwnerRef, Pairs};
pub use pod::Pod;
pub use pod_index::PodIndex;
pub use pod_status::{PodDisplayStatus, display_status};
pub use secret::{ConfigMapMeta, SecretMeta};
pub use state::{FirstList, State};
pub use text::RawMessage;
pub use uid::Uid;
pub use undecoded::{DecodeError, DecodedList, Undecoded};
