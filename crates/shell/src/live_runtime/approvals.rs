//! Exec plugin approvals kept in `exec-approvals.toml` of the data folder: each plugin is
//! approved once, for the fingerprint of its program, arguments, environment and
//! kubeconfig file.

use std::path::PathBuf;
use std::sync::Mutex;

use kd_core::auth::{ApprovalFingerprint, ApprovalStore};

use crate::settings::{load_approvals, save_approvals};

/// An [`ApprovalStore`] over the approvals file. The file is read at each check, so an
/// approval given by another window (or removed by hand) is seen at once.
#[derive(Debug)]
pub(crate) struct FileApprovals {
    path: PathBuf,
    /// Serializes the read-modify-write of [`ApprovalStore::approve`].
    writing: Mutex<()>,
}

impl FileApprovals {
    /// The approvals of `path` (a missing file approves nothing).
    pub(crate) fn new(path: PathBuf) -> Self {
        FileApprovals {
            path,
            writing: Mutex::new(()),
        }
    }
}

impl ApprovalStore for FileApprovals {
    fn is_approved(&self, fingerprint: &ApprovalFingerprint) -> bool {
        let (approvals, _) = load_approvals(&self.path);
        approvals.contains(&fingerprint.0)
    }

    fn approve(&self, fingerprint: &ApprovalFingerprint) -> std::io::Result<()> {
        let _guard = match self.writing.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let (mut approvals, _) = load_approvals(&self.path);
        if approvals.contains(&fingerprint.0) {
            return Ok(());
        }
        if !approvals.insert(&fingerprint.0) {
            // Not a SHA-256 hex digest.
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        }
        save_approvals(&self.path, &approvals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_is_kept_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exec-approvals.toml");
        let store = FileApprovals::new(path.clone());
        let fingerprint = ApprovalFingerprint("e".repeat(64));
        assert!(!store.is_approved(&fingerprint));
        store.approve(&fingerprint).unwrap();
        assert!(FileApprovals::new(path).is_approved(&fingerprint));
        // Not a fingerprint: refused.
        assert!(
            store
                .approve(&ApprovalFingerprint("x".to_string()))
                .is_err()
        );
    }
}
