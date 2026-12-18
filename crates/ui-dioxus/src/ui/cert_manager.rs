//! The words of cert-manager: the time left of a Certificate (the expiry badge of its
//! drawer). Certificates list in the generic table of `certificates.cert-manager.io`
//! ([`super::kinds::table`]), the entry of their kind in "Custom resources"; their
//! `Ready` and `Expires` cells carry their tone, and their "Why?" is the Why tab of
//! their detail.

use kd_api::UnixMillis;
use kd_catalog::Catalog;
use kd_catalog::format::human_duration;
use kd_catalog::kinds::cert_manager::keys as cert_keys;

/// The time left of a certificate, in words (the expiry badge of its drawer).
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
