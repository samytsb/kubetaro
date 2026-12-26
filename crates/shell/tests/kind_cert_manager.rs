//! cert-manager with its real controllers and an issuer that signs itself: a Certificate, its
//! issuance, and its renewal.
//!
//! Opt-in: `KD_IT_KIND=1 KD_IT_TOOLS=cert-manager` after `tests/kind/it.sh up` and
//! `KD_IT_PULL=1 tests/kind/tools.sh cert-manager` (see `kind_support`).

mod kind_support;

use kd_api::ProtectedAction;
use kd_api::resources::cert_manager::{ChainRead, certificates, fields};
use kind_support::drive::{
    LONG, Session, apply, field, namespace, object, resource, secret_value, summary_field, until,
    wants,
};

#[test]
fn a_certificate_is_read_and_renewed() {
    if !wants("a_certificate_is_read_and_renewed", "cert-manager") {
        return;
    }
    let ns = "kd-it-cert";
    namespace(ns);
    apply(&format!(
        "apiVersion: cert-manager.io/v1\n\
         kind: Certificate\n\
         metadata: {{name: web, namespace: {ns}}}\n\
         spec:\n\
         \x20 secretName: web-tls\n\
         \x20 dnsNames: [web.kd-it.test]\n\
         \x20 issuerRef: {{name: kd-it-self-signed, kind: ClusterIssuer}}\n"
    ));
    let revision = || field(ns, "certificate/web", "{.status.revision}");
    until("the first certificate", LONG, || {
        (revision() == "1").then_some(())
    });
    let key = secret_value(ns, "web-tls", "tls.key");
    let serial = secret_value(ns, "web-tls", "tls.crt");

    let web = object("cert-manager.io", "certificates", ns, "web");
    let mut session = Session::start();
    session.open_kind(certificates());
    let issued = session.detail(&web, "the issuance", |view| {
        let chain = resource(view)?.issuance.clone()?;
        let done = chain.request.as_ref()?.ready.as_deref() == Some("True");
        (done && summary_field(view, fields::REVISION)? == "1").then_some(chain)
    });
    assert_eq!(issued.requests_read, ChainRead::Listed);
    assert_eq!(issued.older_requests, 0);
    assert_eq!(issued.order, None, "no ACME");

    // Renewed as `cmctl renew` does; the open detail follows it.
    session.act(ProtectedAction::Renew {
        object: web.clone(),
    });
    until("the second certificate", LONG, || {
        (revision() == "2").then_some(())
    });
    session.follow(&web, "the second issuance", |view| {
        let chain = resource(view)?.issuance.as_ref()?;
        let done = chain.request.as_ref()?.ready.as_deref() == Some("True");
        (done && summary_field(view, fields::REVISION)? == "2").then_some(())
    });
    assert_ne!(secret_value(ns, "web-tls", "tls.crt"), serial);

    // The private key, wherever its lines are cut.
    let line = key.lines().nth(1).expect("a line of the key").to_string();
    session.end(&[&line]);
}
