"""External Secrets and cert-manager with their real operators: what is in place, a resync, a store
that fails with its "Pourquoi ?" and its repair, a Certificate, its chain and its renewal.

The rules are L8 (the popups), D4 (the values of a Secret) and R9 (the "Pourquoi ?" of a Certificate)
of docs/behaviour.md. The objects are the ones of crates/shell/tests/kind_external_secrets.rs and
kind_cert_manager.rs. The provider of the secrets is `fake`: its values are written in the store.
"""

import base64
import re
import time

from cluster import BUSYBOX
from window import clipboard

SECRETS = "kd-win-secrets"
FAILS = "kd-win-secrets-fails"
SOURCE = "kd-win-secrets-source"
CERTS = "kd-win-certs"

FIRST, SECOND, THIRD = "first-witness", "second-witness", "third-witness"
REPAIRED = "repaired-witness"

RESYNC = "Resynchroniser ExternalSecret"
RENEW = "Renouveler Certificate web"


def external_secret(name, store, remote, interval):
    return f"""
apiVersion: external-secrets.io/v1
kind: ExternalSecret
metadata: {{name: {name}}}
spec:
  refreshInterval: {interval}
  secretStoreRef: {{kind: SecretStore, name: {store}}}
  target: {{name: {name}}}
  data: [{{secretKey: password, remoteRef: {remote}}}]
"""


def provider_has(cluster, value):
    """The owner of the provider writes `value`: External Secrets reads it at the next refresh."""
    cluster.apply(f"""
apiVersion: external-secrets.io/v1
kind: SecretStore
metadata: {{name: vault}}
spec: {{provider: {{fake: {{data: [{{key: db/password, value: {value}}}]}}}}}}
""", SECRETS)


# The store reads the Secrets of another namespace, as a ServiceAccount that has no right there.
FAILING_STORE = f"""
apiVersion: v1
kind: ServiceAccount
metadata: {{name: reader}}
---
apiVersion: external-secrets.io/v1
kind: SecretStore
metadata: {{name: source}}
spec:
  provider:
    kubernetes:
      remoteNamespace: {SOURCE}
      server: {{caProvider: {{type: ConfigMap, name: kube-root-ca.crt, key: ca.crt}}}}
      auth: {{serviceAccount: {{name: reader}}}}
---
{external_secret("orders", "source", "{key: orders, property: password}", "1h")}
---
apiVersion: v1
kind: Pod
metadata: {{name: api}}
spec:
  terminationGracePeriodSeconds: 0
  containers:
    - name: api
      image: {BUSYBOX}
      command: [sleep, "86400"]
      env: [{{name: PASSWORD, valueFrom: {{secretKeyRef: {{name: orders, key: password}}}}}}]
"""


def certificate(name, issuer, more=""):
    return f"""
apiVersion: cert-manager.io/v1
kind: Certificate
metadata: {{name: {name}}}
spec:
  secretName: {name}-tls
  dnsNames: [{name}.kd-it.test]
  issuerRef: {issuer}
  {more}
"""


# --- what the cluster became ----------------------------------------------------------------


def condition(cluster, kind, name, namespace, wanted="Ready"):
    """The condition `wanted` of an object, or an empty one."""
    found = cluster.get(kind, name, namespace) or {}
    conditions = found.get("status", {}).get("conditions", [])
    return next((one for one in conditions if one["type"] == wanted), {})


def is_ready(cluster, kind, name, namespace, status="True", timeout=120):
    cluster.wait(
        f"{kind} {name} is not Ready={status}",
        lambda: condition(cluster, kind, name, namespace).get("status") == status, timeout,
    )


def secret_value(cluster, name, key, namespace):
    data = (cluster.get("secret", name, namespace) or {}).get("data") or {}
    return base64.b64decode(data.get(key, "")).decode()


def written(cluster, value, name="db", namespace=SECRETS):
    """External Secrets wrote `value` in the Secret `name`."""
    cluster.wait(
        f"the Secret {name} does not have its value",
        lambda: secret_value(cluster, name, "password", namespace) == value,
    )


def asked_again(cluster, name):
    """A resync was asked on this ExternalSecret."""
    found = cluster.get("externalsecret", name, SECRETS)
    return "force-sync" in found["metadata"].get("annotations", {})


# --- what somebody does ---------------------------------------------------------------------


def open_kind(window, page, group):
    """The whole list of a custom resource: its API group is folded in the sidebar at first."""
    if window.find(re.compile(rf"^{re.escape(page)}( [\d\s]+)?$"), role="link") is None:
        window.click(re.compile(rf"^{re.escape(group)}( [\d\s]+)?$"), role="push button")
    window.go(page)
    # A step that failed may have left another view.
    every = window.wait_for("the list has no saved views",
                            lambda: window.find("Tous", role="page tab", whole=False))
    if "selected" not in every.states:
        window.click(every)


def external_secrets(window):
    open_kind(window, "External Secrets", "external-secrets.io")


def certificates(window):
    open_kind(window, "Certificates", "cert-manager.io")


def says(window, name, text, timeout=60):
    """The row of `name` says `text`. A state comes with the next event of the watch."""
    window.wait_for(
        f"the row {name!r} does not say {text!r}",
        lambda: text in window.row(name).words(), timeout,
    )


def view_shows(window, view, there, away):
    """A saved view of the list keeps the row `there` and leaves `away` out."""
    window.click(view, role="page tab", whole=False)

    def look():
        cells = [cell for row in window.rows() for cell in row]
        return there in cells and away not in cells
    window.wait_for(f"the view {view!r} does not show {there!r} without {away!r}", look)


def open_row(window, name):
    """The detail of an object, in the place of its list."""
    window.click(window.row(name))
    window.wait_for(f"the detail of {name!r} is not open", lambda: window.find(name, role="heading"))


def open_why(window):
    window.click("Pourquoi", role="page tab", whole=False)


def popup(window, action, title):
    """Opens the popup of an action. Its button ignores the first 500 ms (L8)."""
    window.click(action, whole=False)
    window.see(title)
    time.sleep(0.7)


def cancel_twice(window, action, title):
    """Escape, then "Annuler": both close the popup."""
    popup(window, action, title)
    window.key("Escape")
    window.gone(title)
    popup(window, action, title)
    window.click("Annuler", role="push button")
    window.gone(title)
    # A request that should not have left would be there by now.
    time.sleep(1)


def play(window, cluster):
    with window.step("prepare what External Secrets and cert-manager read"):
        provider_has(cluster, FIRST)
        cluster.apply(external_secret("db", "vault", "{key: db/password}", "1h"), SECRETS)
        cluster.apply(external_secret("once", "vault", "{key: db/password}", '"0"'), SECRETS)
        cluster.apply(f"""
apiVersion: v1
kind: Secret
metadata: {{name: orders}}
stringData: {{password: {REPAIRED}}}
""", SOURCE)
        cluster.apply(FAILING_STORE, FAILS)
        shared = "{name: kd-it-self-signed, kind: ClusterIssuer}"
        cluster.apply(certificate("web", shared), CERTS)
        # The shortest that cert-manager accepts: it ends soon as soon as it is there.
        cluster.apply(certificate("short", shared, "duration: 1h"), CERTS)
        # Its Issuer does not exist yet.
        cluster.apply(certificate("later", "{name: later, kind: Issuer}"), CERTS)
        written(cluster, FIRST)
        written(cluster, FIRST, "once")
        is_ready(cluster, "secretstore", "source", FAILS, "False")
        is_ready(cluster, "externalsecret", "orders", FAILS, "False")
        is_ready(cluster, "certificate", "web", CERTS)
        is_ready(cluster, "certificate", "short", CERTS)
        cluster.wait(
            "the request of the Certificate later does not say why it waits",
            lambda: "not found" in condition(
                cluster, "certificaterequest", "later-1", CERTS).get("message", ""),
        )

    # --- External Secrets ---------------------------------------------------------------------

    with window.step("read the list of the ExternalSecrets"):
        external_secrets(window)
        says(window, "db", "Synchronisé")
        says(window, "db", SECRETS)
        says(window, "db", "vault")
        says(window, "once", "Synchronisé")
        says(window, "orders", "En échec")

    with window.step("keep the ExternalSecrets that fail"):
        external_secrets(window)
        view_shows(window, "En échec", there="orders", away="db")
        window.click("Tous", role="page tab", whole=False)
        window.row("db")

    with window.step("read an ExternalSecret"):
        external_secrets(window)
        open_row(window, "db")
        window.see("Synchronisé", "ExternalSecret dans", SECRETS)
        # Written "1h" in the object. The app writes it as an age of kubectl: no rule says which one.
        window.see("SecretStore vault", "Secret cible db", re.compile(r"toutes les (1h|60m)\b"),
                   "Clés écrites", "password")
        assert window.find("Pourquoi", role="page tab", whole=False) is None, "nothing fails here"
        assert FIRST not in window.said(), "the value shows without being asked for"

    with window.step("read the value of its Secret, copy it, hide it"):
        external_secrets(window)
        open_row(window, "db")
        window.click("db", role="link")
        window.see("Afficher les valeurs")
        assert FIRST not in window.said(), "the value shows without being asked for"
        window.click("Afficher les valeurs", role="push button")
        window.see(FIRST)
        window.click("Copier", role="push button")
        window.see("Copié · pensez à vider le presse-papiers")
        assert clipboard() == FIRST, "the clipboard has something else"
        window.click("Masquer", role="push button")
        window.gone(FIRST)
        window.see("Afficher les valeurs")

    with window.step("ask for a resync, then cancel it"):
        provider_has(cluster, SECOND)
        external_secrets(window)
        open_row(window, "db")
        cancel_twice(window, "Resynchroniser…", f"{RESYNC} db")
        assert not asked_again(cluster, "db"), "a cancelled resync was sent"
        assert secret_value(cluster, "db", "password", SECRETS) == FIRST

    with window.step("resync an ExternalSecret: its Secret gets the new value"):
        provider_has(cluster, SECOND)
        external_secrets(window)
        open_row(window, "db")
        popup(window, "Resynchroniser…", f"{RESYNC} db")
        window.see("Mettre l'annotation force-sync à l'heure actuelle",
                   "External Secrets relit le fournisseur maintenant")
        assert "Il n'a pas de rafraîchissement périodique" not in window.said()
        window.shot("the popup of a resync")
        window.click("Resynchroniser", role="push button")
        window.see("Resynchronisation demandée : ExternalSecret db")
        cluster.wait("nobody asked for a resync", lambda: asked_again(cluster, "db"))
        written(cluster, SECOND)
        window.see("Synchronisé")

    with window.step("the values shown go when the Secret changes"):
        external_secrets(window)
        open_row(window, "db")
        window.click("db", role="link")
        window.click("Afficher les valeurs", role="push button")
        window.see("Masquer")
        shown = secret_value(cluster, "db", "password", SECRETS)
        window.see(shown)
        provider_has(cluster, THIRD)
        cluster.kubectl("-n", SECRETS, "annotate", "--overwrite", "externalsecret/db", "force-sync=again")
        written(cluster, THIRD)
        window.see("Le Secret a changé : valeurs masquées")
        said = window.said()
        assert shown not in said and THIRD not in said, "a value is still on the page"

    with window.step("a resync of an ExternalSecret without a periodic refresh warns"):
        external_secrets(window)
        open_row(window, "once")
        window.see("pas de synchro périodique")
        popup(window, "Resynchroniser…", f"{RESYNC} once")
        window.see("Il n'a pas de rafraîchissement périodique")
        window.key("Escape")
        window.gone(f"{RESYNC} once")
        assert not asked_again(cluster, "once"), "a cancelled resync was sent"

    with window.step("see why an ExternalSecret fails"):
        external_secrets(window)
        open_row(window, "orders")
        window.see("En échec")
        open_why(window)
        # The store is the cause, the ExternalSecret is where the question starts.
        window.see("Critique", "Le store est en erreur", "Cause racine", "SecretStore",
                   f"{FAILS}/source", f"{FAILS}/orders")
        window.shot("the chain of a store that fails")
        window.click("Copier la chaîne", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        for text in ("Pourquoi `orders` échoue ?", f"Contexte : `{cluster.context}`", f"{FAILS}/source"):
            assert text in copied, f"{text!r} is not in the copy:\n{copied}"

    with window.step("open the store that fails, then come back"):
        external_secrets(window)
        open_row(window, "orders")
        open_why(window)
        window.click("Ouvrir le SecretStore", role="push button")
        window.wait_for("the store is not open", lambda: window.find("source", role="heading"))
        window.see("Ready · non", "Provider")
        window.key("ctrl+bracketleft")
        window.wait_for("the ExternalSecret did not come back",
                        lambda: window.find("orders", role="heading"))

    with window.step("see why the Pod does not start: from its Secret up to the store"):
        window.go("Pods")
        open_row(window, "api")
        open_why(window)
        window.see("Cause racine", "SecretStore", f"{FAILS}/source", "ExternalSecret",
                   f"{FAILS}/orders", f"{FAILS}/api", "Le Secret est absent")

    with window.step("repair the store, then resync from the menu of the row"):
        cluster.kubectl("-n", SOURCE, "create", "role", "reader",
                        "--verb=get,list,watch", "--resource=secrets")
        cluster.kubectl("-n", SOURCE, "create", "rolebinding", "reader", "--role=reader",
                        f"--serviceaccount={FAILS}:reader")
        # External Secrets looks at a store again when it changes.
        cluster.kubectl("-n", FAILS, "annotate", "secretstore/source", "looked-at=1")
        is_ready(cluster, "secretstore", "source", FAILS)
        external_secrets(window)
        window.click("Actions sur orders")
        popup(window, "Resynchroniser…", f"{RESYNC} orders")
        window.click("Resynchroniser", role="push button")
        window.see("Resynchronisation demandée : ExternalSecret orders")
        written(cluster, REPAIRED, "orders", FAILS)
        says(window, "orders", "Synchronisé")

    with window.step("nothing fails any more"):
        external_secrets(window)
        window.click("En échec", role="page tab", whole=False)
        window.see("Rien dans « En échec »")
        window.click("Tous", role="page tab", whole=False)
        open_row(window, "orders")
        window.see("Synchronisé")
        assert window.find("Pourquoi", role="page tab", whole=False) is None, "it still says it fails"
        # The kubelet tries again by itself.
        cluster.wait(
            "the Pod does not start with its Secret",
            lambda: cluster.get("pod", "api", FAILS)["status"]["phase"] == "Running", timeout=150,
        )
        window.go("Pods")
        says(window, "api", "Running")

    # --- cert-manager ---------------------------------------------------------------------------

    with window.step("read the list of the Certificates and its views"):
        certificates(window)
        says(window, "web", "True")
        says(window, "later", "False")
        view_shows(window, "Pas prêts", there="later", away="web")
        view_shows(window, "Expirent bientôt", there="short", away="web")
        window.click("Tous", role="page tab", whole=False)
        window.row("web")

    with window.step("read a Certificate"):
        certificates(window)
        open_row(window, "web")
        window.see("Certificate dans", CERTS, "Prêt", "Expire dans", "ClusterIssuer kd-it-self-signed",
                   "web-tls", "web.kd-it.test", "Révision 1")
        assert window.find("Pourquoi", role="page tab", whole=False) is None, "nothing fails here"

    with window.step("ask for a renewal from the menu of the row, then cancel it"):
        certificates(window)
        window.click("Actions sur web")
        popup(window, "Renouveler…", RENEW)
        window.key("Escape")
        window.gone(RENEW)
        window.click("Actions sur web")
        popup(window, "Renouveler…", RENEW)
        window.click("Annuler", role="push button")
        window.gone(RENEW)
        time.sleep(1)
        issuing = condition(cluster, "certificate", "web", CERTS, "Issuing")
        assert issuing.get("status") != "True", "a cancelled renewal was sent"
        assert cluster.get("certificate", "web", CERTS)["status"]["revision"] == 1

    with window.step("renew a Certificate"):
        before = secret_value(cluster, "web-tls", "tls.crt", CERTS)
        revision = cluster.get("certificate", "web", CERTS)["status"]["revision"]
        certificates(window)
        open_row(window, "web")
        window.see(f"Révision {revision}")
        popup(window, "Renouveler…", RENEW)
        window.see("Mettre la condition Issuing dans son status (cmctl renew)",
                   "L'actuel reste dans le Secret jusqu'à l'émission du nouveau.")
        window.shot("the popup of a renewal")
        window.click("Renouveler", role="push button")
        window.see("Renouvellement demandé : Certificate web")
        cluster.wait(
            "the Certificate has no new revision",
            lambda: cluster.get("certificate", "web", CERTS)["status"]["revision"] == revision + 1,
        )
        assert secret_value(cluster, "web-tls", "tls.crt", CERTS) != before, "the same certificate"
        # The detail that is open follows it.
        window.see(f"Révision {revision + 1}", "Prêt", timeout=60)

    with window.step("see why a Certificate is not issued"):
        certificates(window)
        open_row(window, "later")
        window.see("Pas prêt", "Non émis")
        open_why(window)
        # Its request waits for an Issuer that is not there.
        window.see("n'est pas prête", "CertificateRequest", f"{CERTS}/later-1", "demande",
                   f"{CERTS}/later", "not found")
        window.shot("the chain of a Certificate")
        window.click("Copier la chaîne", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        assert f"{CERTS}/later-1" in copied and "not found" in copied, copied

    with window.step("open the request that waits, then come back"):
        certificates(window)
        open_row(window, "later")
        open_why(window)
        window.click("Ouvrir le CertificateRequest", role="push button")
        window.wait_for("the request is not open", lambda: window.find("later-1", role="heading"))
        window.see("CertificateRequest dans")
        window.key("ctrl+bracketleft")
        window.wait_for("the Certificate did not come back", lambda: window.find("later", role="heading"))

    with window.step("its Issuer comes: the Certificate is issued"):
        certificates(window)
        cluster.apply("""
apiVersion: cert-manager.io/v1
kind: Issuer
metadata: {name: later}
spec: {selfSigned: {}}
""", CERTS)
        is_ready(cluster, "certificate", "later", CERTS)
        says(window, "later", "True")
        window.click("Pas prêts", role="page tab", whole=False)
        window.see("Rien dans « Pas prêts »")
        window.click("Tous", role="page tab", whole=False)
        open_row(window, "later")
        window.see("Prêt", "Révision 1")
        window.gone("Non émis", "Rapport d'incident…")
