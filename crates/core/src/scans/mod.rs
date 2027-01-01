//! What Trivy Operator and the policy engines wrote about what runs (rules X1 to X10 of
//! `docs/behaviour.md`).
//!
//! - [`ReportKinds`]: the kinds of reports the cluster serves. None of them: nothing is read.
//! - [`read_lists`]: every report, as the columns the API server makes of it. These objects are
//!   huge, and their columns have the counts.
//! - [`Board`]: the reports brought to what runs, from the Pods the app already watches.
//! - [`read_image`], [`read_rules`]: one whole report, for what the columns do not say: the
//!   flaws that have a fix, and the rules that are broken.
//! - [`Subject`], [`read_workload`]: what is about one workload.
//!
//! `ExposedSecretReport` says where Trivy found secrets in the images, with the text around them:
//! Trivy masks them, and the app still does not read it. It is in no list of this module, and
//! the app does not offer the kind either (`crate::kinds::tells_secrets_found`). Nothing is asked
//! again by itself, and nothing is stored nor logged.

mod board;
mod image;
mod read;
mod runs;
mod wire;
mod workload;

#[cfg(test)]
mod tests;

pub use self::board::{Board, Wholes};
pub use self::read::{
    ImageHead, Lists, MAX_REPORT_BYTES, Missing, ReportKind, ReportKinds, ReportRef, RuleHead, gap,
    read_image, read_lists, read_rules,
};
pub(crate) use self::runs::{Named, Runs, key_of};
pub use self::wire::{About, ImageReport, RuleReport, RuleResult, RuleSkip};
pub(crate) use self::wire::{clean, message};
pub use self::workload::{Subject, read_workload};
