//! The cert-manager view, a list like the others (Triage): the table of Certificates
//! under its main bar (the saved views Not ready and Expiring, counted by the core) and
//! its filter row, and the peek of the Certificate picked, whose chain view (`w`) is
//! the shared "Why?" ([`super::why`], its cert-manager adapter
//! [`crate::why_chain::cert_chain`]: the Certificate, its newest CertificateRequest, the
//! ACME Order and the Challenges of that Order).
//!
//! The table is the generic table of `certificates.cert-manager.io`
//! ([`super::kinds::table`]): filter, sort, namespace token, keyboard and detail work
//! as on any kind; its `Ready` and `Expires` cells carry their tone.

use dioxus::prelude::*;
use kd_api::UnixMillis;
use kd_api::resources::cert_manager;
use kd_catalog::Catalog;
use kd_catalog::format::human_duration;
use kd_catalog::kinds::cert_manager::keys as cert_keys;

use super::View;

/// The cert-manager view: the list of Certificates (the generic table of
/// `certificates.cert-manager.io`), its saved views in the main bar.
pub fn cert_manager_screen(view: &View) -> Element {
    super::kinds::table::list_page(view, cert_manager::certificates())
}

/// The time left of a certificate, in words (the expiry badge of its peek).
pub(super) fn expiry_text(
    catalog: &Catalog,
    expires: Option<UnixMillis>,
    now: UnixMillis,
) -> String {
    match expires {
        None => catalog.text(cert_keys::EXPIRY_NONE),
        Some(at) if at > now => catalog.text_with(
            cert_keys::EXPIRES_IN,
            &[("duration", &human_duration(at - now))],
        ),
        Some(at) => catalog.text_with(
            cert_keys::EXPIRED_SINCE,
            &[("duration", &human_duration(now - at))],
        ),
    }
}
