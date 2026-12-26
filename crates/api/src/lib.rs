//! Data, commands, events, codes and catalog keys shared by the core and the UI.
//!
//! No Kubernetes types live here, and this package never depends on `kube` or
//! `k8s-openapi`. The UI crates depend on this package only.
//!
//! Conventions shared by every type of this crate:
//! - timestamps are [`UnixMillis`] (milliseconds since the Unix epoch, UTC);
//! - text shown to a user is never produced here: the core emits [`codes::Code`]s and
//!   [`codes::Params`], and the UI renders sentences from a catalog ([`catalog`]);
//! - the only free text allowed is a raw message copied from the cluster (kubelet message,
//!   condition message), already sanitized by the core.

pub mod access;
pub mod application;
pub mod application_set;
pub mod argo_rollout;
pub mod assistant;
pub mod catalog;
pub mod chain;
pub mod changes;
pub mod charts;
pub mod clusters;
pub mod codes;
pub mod compare;
pub mod compliance;
pub mod connection;
pub mod create;
pub mod debug_shell;
pub mod deletion;
pub mod detail;
pub mod edit;
pub mod fleet;
pub mod freshness;
pub mod group;
pub mod helm;
pub mod helm_change;
pub mod incident;
pub mod issues;
pub mod key;
pub mod messages;
pub mod overview;
pub mod pod_files;
pub mod pod_shell;
pub mod port_forward;
pub mod protected;
pub mod reach;
pub mod resources;
pub mod rollout;
pub mod rows;
pub mod scaling;
pub mod scans;
pub mod search;
pub mod secret_values;
pub mod sizing;
pub mod talk;
pub mod text;
pub mod time;
pub mod upgrade;
pub mod usage;
pub mod usage_history;
pub mod view;
pub mod volume_usage;

pub use chain::ChainDocument;
pub use changes::{ChangeList, ChangeQuery};
pub use codes::{Code, Params};
pub use connection::{
    ConnectionCommand, ConnectionEvent, ConnectionState, ConnectionStatus, IdentityStatus,
};
pub use detail::{DetailView, LogLine, LogPods, LogState, LogTarget, YamlText};
pub use edit::{EditCause, EditChange, EditDraft, EditFacts};
pub use freshness::Freshness;
pub use group::{GroupAction, GroupConfirmation, GroupProgress, GroupReport};
pub use issues::{Issue, IssueId, IssueList};
pub use key::{Kind, ObjectKey, Scope};
pub use messages::{Command, CommandMessage, Envelope, Event, EventMessage, Generation};
pub use overview::{OverviewRange, OverviewSeries, OverviewSummary};
pub use protected::{ConfirmationRequest, ProtectedAction};
pub use resources::{GenericRow, KindList, ResourceId, ResourceKind};
pub use rows::{ExternalSecretRow, PodRow};
pub use secret_values::RevealedValue;
pub use time::UnixMillis;
pub use view::{CheckChange, NamespaceFilter, TableChecks, TableId, TableSnapshot, ViewCell};
