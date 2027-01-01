"""External Secrets and cert-manager with their real operators: what is in place, a resync, a store
that fails with its "Pourquoi ?" and its repair, a Certificate, its chain and its renewal.

The rules are L8 (the popups), D4 (the values of a Secret) and R9 (the "Pourquoi ?" of a Certificate)
of docs/behaviour.md. The objects are the ones of crates/shell/tests/kind/kind_external_secrets.rs and
kind_cert_manager.rs. The provider of the secrets is `fake`: its values are written in the store.
"""

import base64
import datetime
import json
import re
import tempfile
import time

from argo import above
from cluster import BUSYBOX
from network import never_well
from second import second_app
from window import clipboard

SECRETS = "kd-win-secrets"
FAILS = "kd-win-secrets-fails"
SOURCE = "kd-win-secrets-source"
MANY = "kd-win-secrets-many"
CERTS = "kd-win-certs"

FIRST, SECOND, THIRD = "first-witness", "second-witness", "third-witness"
REPAIRED = "repaired-witness"
ALONE = "alone-witness"
# What an address holds before its host, and no message may show. The password has signs that end an
# address in a sentence.
SIGNED_IN = "user-witness:pass,w'o)rd-witness@"

# The title of the popup of any action.
PROTECTED = "Action protégée sur kind-kd-it"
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


def store(name, value):
    return f"""
apiVersion: external-secrets.io/v1
kind: SecretStore
metadata: {{name: {name}}}
spec: {{provider: {{fake: {{data: [{{key: db/password, value: {value}}}]}}}}}}
"""


def provider_has(cluster, value):
    """The owner of the provider writes `value`: External Secrets reads it at the next refresh."""
    cluster.apply(store("vault", value), SECRETS)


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


def whole_list(window, page):
    """The list `page`, all of it: a step that failed may have left another view."""
    window.go(page)
    window.tab("Tous")


def open_object(window, page, name, tab=None):
    """An object of a custom resource, from its whole list."""
    whole_list(window, page)
    window.open_object(page, name, tab)


def badges(window):
    """The badges beside the name of the open object, without their number, and the colour of the mark of each:
    the most vivid one, since the others are its edge."""
    def vivid(colour):
        parts = [int(colour[at:at + 2], 16) for at in (1, 3, 5)]
        return max(parts) - min(parts), colour

    nodes = window.nodes()
    start = next(at for at, node in enumerate(nodes) if node.id == "detail-name")
    header = nodes[start + 1:next(at for at, node in enumerate(nodes) if at > start and node.role == "page tab list")]
    return {re.sub(r" \d.*", "", words.name): max(window.colours(*mark.box), key=vivid)
            for mark, words in zip(header, header[1:])
            if mark.role == words.role == "section" and not mark.name and words.name}


def says(window, name, text, timeout=60):
    """The row of `name` says `text`. A state comes with the next event of the watch."""
    window.wait_for(
        f"the row {name!r} does not say {text!r}",
        lambda: text in window.row(name).words(), timeout,
    )


def view_shows(window, view, there, away):
    """A saved view of the list keeps the row `there` and leaves `away` out."""
    window.tab(view)

    def look():
        cells = [cell for row in window.rows() for cell in row]
        return there in cells and away not in cells
    window.wait_for(f"the view {view!r} does not show {there!r} without {away!r}", look)


def ask(window, action, *way):
    """Opens the popup of `action` by the clicks `way`: its button, or the menu of a row then its line."""
    for name in way:
        window.click(name, whole=False)
    window.popup(PROTECTED, action)


def cancel_twice(window, action, *way):
    """Escape, then "Annuler": both close the popup."""
    ask(window, action, *way)
    window.key("Escape")
    window.closed(PROTECTED)
    ask(window, action, *way)
    window.press("Annuler")
    window.closed(PROTECTED)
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
        whole_list(window, "External Secrets")
        says(window, "db", "Synchronisé")
        says(window, "db", SECRETS)
        says(window, "db", "vault")
        says(window, "once", "Synchronisé")
        says(window, "orders", "En échec")

    with window.step("keep the ExternalSecrets that fail"):
        whole_list(window, "External Secrets")
        view_shows(window, "En échec", there="orders", away="db")
        window.tab("Tous")
        window.row("db")

    with window.step("read an ExternalSecret"):
        open_object(window, "External Secrets", "db")
        window.see("Synchronisé", "ExternalSecret dans", SECRETS)
        # Written "1h" in the object, and said so: an age of kubectl would be "60m".
        window.see("SecretStore vault", "Secret cible db", "toutes les 1h", "Clés demandées", "password")
        assert window.find("Pourquoi", role="page tab", whole=False) is None, "nothing fails here"
        assert FIRST not in window.said(), "the value shows without being asked for"

    with window.step("read the value of its Secret, copy it, hide it"):
        open_object(window, "External Secrets", "db")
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
        open_object(window, "External Secrets", "db")
        cancel_twice(window, f"{RESYNC} db", "Resynchroniser…")
        assert not asked_again(cluster, "db"), "a cancelled resync was sent"
        assert secret_value(cluster, "db", "password", SECRETS) == FIRST

    with window.step("resync an ExternalSecret: its Secret gets the new value"):
        provider_has(cluster, SECOND)
        open_object(window, "External Secrets", "db")
        ask(window, f"{RESYNC} db", "Resynchroniser…")
        window.see("Mettre l'annotation force-sync à l'heure actuelle",
                   "External Secrets relit le fournisseur maintenant")
        assert "Il n'a pas de rafraîchissement périodique" not in window.said()
        window.shot("the popup of a resync")
        window.press("Resynchroniser")
        window.see("Resynchronisation demandée : ExternalSecret db")
        cluster.wait("nobody asked for a resync", lambda: asked_again(cluster, "db"))
        written(cluster, SECOND)
        window.see("Synchronisé")

    with window.step("the values shown go when the Secret changes"):
        open_object(window, "External Secrets", "db")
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
        open_object(window, "External Secrets", "once")
        window.see("pas de synchro périodique")
        ask(window, f"{RESYNC} once", "Resynchroniser…")
        window.see("Il n'a pas de rafraîchissement périodique")
        window.key("Escape")
        window.closed(PROTECTED)
        assert not asked_again(cluster, "once"), "a cancelled resync was sent"

    with window.step("see why an ExternalSecret fails"):
        open_object(window, "External Secrets", "orders")
        window.see("En échec")
        window.tab("Pourquoi")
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
        open_object(window, "External Secrets", "orders", "Pourquoi")
        window.click("Ouvrir le SecretStore", role="push button")
        window.wait_for("the store is not open", lambda: window.object() == "source")
        window.see("Pas prêt", "Provider", "Liés", "orders")
        window.shot("a store that fails")
        window.key("ctrl+bracketleft")
        window.wait_for("the ExternalSecret did not come back", lambda: window.object() == "orders")

    with window.step("see why the Pod does not start: from its Secret up to the store"):
        window.open_object("Pods", "api", "Pourquoi")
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
        whole_list(window, "External Secrets")
        ask(window, f"{RESYNC} orders", "Actions sur orders", "Resynchroniser…")
        window.press("Resynchroniser")
        window.see("Resynchronisation demandée : ExternalSecret orders")
        written(cluster, REPAIRED, "orders", FAILS)
        says(window, "orders", "Synchronisé")

    with window.step("nothing fails any more"):
        whole_list(window, "External Secrets")
        window.tab("En échec")
        window.see("Rien dans « En échec »")
        open_object(window, "External Secrets", "orders")
        window.see("Synchronisé")
        assert window.find("Pourquoi", role="page tab", whole=False) is None, "it still says it fails"
        # The kubelet tries again by itself.
        cluster.wait(
            "the Pod does not start with its Secret",
            lambda: cluster.get("pod", "api", FAILS)["status"]["phase"] == "Running", timeout=150,
        )
        window.go("Pods")
        says(window, "api", "Running")

    # Around the step, here and below: its picture is the one of an object that is still there. Nothing
    # catches an error there: a clean-up that fails would end the scenario.
    try:
        with window.step("read a Secret that no ExternalSecret writes: its keys are counted, not named"):
            cluster.apply(f"""
apiVersion: v1
kind: Secret
metadata: {{name: alone}}
stringData: {{one-key: {ALONE}}}
""", SOURCE)
            window.open_object("Secrets", "alone")
            window.see("Nombre de clés 1", "Noms des clés non lus")
            said = window.said()
            assert "one-key" not in said and ALONE not in said, "it was read without being asked for"
            window.shot("a Secret whose keys were not read")
            window.click("Afficher les valeurs", role="push button")
            window.see("one-key", ALONE)
            # The button that was pressed says "Masquer" now: the keys are still read (V10, Focus).
            window.key("Escape")
            window.wait_for("the page of the Secret stays", lambda: not window.object())
            assert "selected" in window.row("alone").states, "it is not the current row"
    finally:
        cluster.kubectl("-n", SOURCE, "delete", "secret", "alone", "--ignore-not-found", check=False)

    # The app looks for this folder when it starts.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as home, second_app(
            window, "no-downloads", "open the app for somebody who has no Downloads folder",
            cluster.kubeconfig, cluster.context, says="", more={"HOME": home}) as other:
        with other.step("until the Certificates are read, the overview does not say that all is well (O1)"):
            # No request of it can be issued: a problem before the app opens, among the numbered ones.
            never_well(other, re.compile(r"\b\d+\. later\b"))
            # `short` lives an hour: it ends soon since it is valid, and not since 7 days before its end.
            valid = cluster.get("certificate", "short", CERTS)["status"]["notBefore"]
            since = datetime.datetime.fromisoformat(valid).astimezone().strftime("%H:%M")
            other.wait_for(f"short does not end soon since {since}", lambda: other.find(re.compile(
                rf"^\d+\. short expire dans [^,]+, {CERTS}/short, depuis (\d\d/\d\d )?{since}, \d+ min$")), timeout=60)

        with other.step("the files of a container, with no folder to copy them to: the page says so (F6)"):
            reason = "Pas de dossier Téléchargements où enregistrer"
            other.open_object("Pods", "api", "Fichiers")
            other.click(other.row("etc"))
            other.row("passwd")
            other.see(reason)
            other.gone("Une copie va dans Téléchargements")
            button = other.find("Télécharger le dossier", role="push button")
            assert "disabled" in button.states and reason in button.tip, repr(button)

    # Alone in its namespace, which goes at the end: its rows would push the others out of sight.
    try:
        with window.step("open a store that many ExternalSecrets read: 12 of them, and how many more"):
            readers = [f"reader-{number:02}" for number in range(1, 15)]
            cluster.apply("---".join([store("shared", FIRST), *(
                external_secret(name, "shared", "{key: db/password}", "1h") for name in readers)]), MANY)
            is_ready(cluster, "externalsecret", readers[-1], MANY)
            open_object(window, "External Secrets", readers[0])
            window.click(window.wait_for("no link to the store", lambda: next(
                (node for node in window.nodes()
                 if node.role == "link" and node.tip == "Ouvrir SecretStore shared"), None)))
            window.wait_for("the store is not open", lambda: window.object() == "shared")
            window.see("Prêt", "Liés", "2 de plus")
            named = [node.name for node in window.nodes()
                     if node.role == "link" and node.tip.startswith("Ouvrir ExternalSecret ")]
            assert named == readers[:12], named
    finally:
        cluster.kubectl("delete", "namespace", MANY, "--wait=false", "--ignore-not-found", check=False)

    # --- cert-manager ---------------------------------------------------------------------------

    with window.step("read the list of the Certificates and its views"):
        whole_list(window, "Certificates")
        says(window, "web", "True")
        says(window, "later", "False")
        view_shows(window, "Pas prêts", there="later", away="web")
        view_shows(window, "Expirent bientôt", there="short", away="web")
        window.tab("Tous")
        window.row("web")

    with window.step("read a Certificate"):
        open_object(window, "Certificates", "web")
        window.see("Certificate dans", CERTS, "Prêt", "Expire dans", "ClusterIssuer kd-it-self-signed",
                   "web-tls", "web.kd-it.test", "Révision 1")
        # What is linked has the words of the pages, not the ones of the condition.
        window.see("Liés CertificateRequest Prêt")
        assert "Ready=" not in window.said(), "a linked object has its raw condition"
        assert window.find("Pourquoi", role="page tab", whole=False) is None, "nothing fails here"

    with window.step("a Certificate that ends soon has the same badges from its list and from Problèmes"):
        open_object(window, "Certificates", "short")
        window.see("Révision 1")
        from_its_list = badges(window)
        assert list(from_its_list) == ["Prêt", "Expire dans"], from_its_list
        window.go("Problèmes")
        problem = re.compile("^short expire dans")
        window.click(problem, role="list item")
        window.wait_for("the problem is not open", lambda: window.find(problem, role="heading"))
        window.click("Ouvrir le Certificate", role="push button")

        def read():
            """Its page is there before the cluster gave the Certificate."""
            said = window.header()
            assert "Non émis" not in said, f"not issued, before it is read: {said}"
            return window.object() == "short" and any(name.startswith("Expire dans") for name in said)

        window.wait_for("its badges do not come", read)
        window.see("Révision 1")
        window.shot("a Certificate that ends soon, from its problem")
        assert badges(window) == from_its_list, f"from Problèmes {badges(window)}, from its list {from_its_list}"

    with window.step("ask for a renewal from the menu of the row, then cancel it"):
        whole_list(window, "Certificates")
        cancel_twice(window, RENEW, "Actions sur web", "Renouveler…")
        issuing = condition(cluster, "certificate", "web", CERTS, "Issuing")
        assert issuing.get("status") != "True", "a cancelled renewal was sent"
        assert cluster.get("certificate", "web", CERTS)["status"]["revision"] == 1

    with window.step("renew a Certificate"):
        before = secret_value(cluster, "web-tls", "tls.crt", CERTS)
        revision = cluster.get("certificate", "web", CERTS)["status"]["revision"]
        open_object(window, "Certificates", "web")
        window.see(f"Révision {revision}")
        ask(window, RENEW, "Renouveler…")
        window.see("Mettre la condition Issuing dans son status (cmctl renew)",
                   "L'actuel reste dans le Secret jusqu'à l'émission du nouveau.")
        window.shot("the popup of a renewal")
        window.press("Renouveler")
        window.see("Renouvellement demandé : Certificate web")
        cluster.wait(
            "the Certificate has no new revision",
            lambda: cluster.get("certificate", "web", CERTS)["status"]["revision"] == revision + 1,
        )
        assert secret_value(cluster, "web-tls", "tls.crt", CERTS) != before, "the same certificate"
        # The detail that is open follows it.
        window.see(f"Révision {revision + 1}", "Prêt", timeout=60)
        # Its events are of the same second: what was said last is above.
        window.wait_for("the events of the renewal are not the last first", lambda: above(
            window, "The certificate has been successfully issued",
            f'Created new CertificateRequest resource "web-{revision + 1}"'), timeout=60)

    with window.step("see why a Certificate is not issued"):
        open_object(window, "Certificates", "later")
        window.see("Pas prêt", "Non émis", "Liés CertificateRequest Pas prêt")
        assert "Ready=" not in window.said(), "a linked object has its raw condition"
        window.tab("Pourquoi")
        # Its request waits for an Issuer that is not there. A Certificate that is not ready is critical (I2).
        window.see("Critique", "n'est pas prête", "CertificateRequest", f"{CERTS}/later-1", "demande",
                   f"{CERTS}/later", "not found")
        window.shot("the chain of a Certificate")
        window.click("Copier la chaîne", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        assert f"{CERTS}/later-1" in copied and "not found" in copied, copied

    with window.step("open the request that waits, then come back"):
        open_object(window, "Certificates", "later", "Pourquoi")
        window.click("Ouvrir la CertificateRequest", role="push button")
        window.wait_for("the request is not open", lambda: window.object() == "later-1")
        window.see("CertificateRequest dans")
        window.shot("a request that waits")
        window.key("ctrl+bracketleft")
        window.wait_for("the Certificate did not come back", lambda: window.object() == "later")

    with window.step("its Issuer comes: the Certificate is issued"):
        whole_list(window, "Certificates")
        cluster.apply("""
apiVersion: cert-manager.io/v1
kind: Issuer
metadata: {name: later}
spec: {selfSigned: {}}
""", CERTS)
        is_ready(cluster, "certificate", "later", CERTS)
        says(window, "later", "True")
        window.tab("Pas prêts")
        window.see("Rien dans « Pas prêts »")
        open_object(window, "Certificates", "later")
        window.see("Prêt", "Révision 1")
        window.gone("Non émis", "Rapport d'incident…")

    # Last: what fails here would be in the views and in the counts of the steps above.
    try:
        with window.step("an Issuer whose server does not answer: its message hides who signs in"):
            cluster.apply(f"""
apiVersion: cert-manager.io/v1
kind: Issuer
metadata: {{name: acme}}
spec:
  acme:
    server: https://{SIGNED_IN}acme.kd-it.invalid/directory
    privateKeySecretRef: {{name: acme-key}}
    solvers: [{{http01: {{ingress: {{}}}}}}]
""", CERTS)
            cluster.wait("the Issuer does not say why it is not ready", lambda: (
                "acme.kd-it.invalid" in condition(cluster, "issuer", "acme", CERTS).get("message", "")), 120)
            assert "user-witness" in condition(cluster, "issuer", "acme", CERTS)["message"], "nothing to hide"
            window.open_object("Issuers", "acme")
            window.wait_for("no condition says why", lambda: window.find(
                re.compile(r"^Ready\b.*acme\.kd-it\.invalid")), 60)
            # Neither the condition nor the address that somebody wrote in the Issuer.
            window.see("Serveur https://acme.kd-it.invalid/directory")
            window.shot("the condition of an Issuer that fails")
            assert "-witness" not in window.said(), "the page says who signs in"
            # cert-manager writes the same text in an event.
            window.tab("Événements")
            window.see("acme.kd-it.invalid", timeout=60)
            assert "-witness" not in window.said(), "an event says who signs in"
    finally:
        for kind, name in (("issuer", "acme"), ("secret", "acme-key")):
            cluster.kubectl("-n", CERTS, "delete", kind, name, "--ignore-not-found", check=False)

    try:
        with window.step("a request that an issuer of somebody else refuses: its message hides the address"):
            # cert-manager leaves the requests of another group alone: what is written here stays.
            cluster.apply(certificate("outside", "{name: elsewhere, kind: Issuer, group: kd-it.test}"), CERTS)
            cluster.wait("no request for the Certificate outside",
                         lambda: cluster.get("certificaterequest", "outside-1", CERTS))
            cluster.kubectl("-n", CERTS, "patch", "certificaterequest", "outside-1", "--subresource=status",
                            "--type=merge", "-p", json.dumps({"status": {"conditions": [{
                                "type": "Ready", "status": "False", "reason": "Pending",
                                "lastTransitionTime": "2026-12-27T00:00:00Z",
                                "message": f'Post "https://{SIGNED_IN}pki.kd-it.invalid/sign?token='
                                           'query-witness": no such host',
                            }]}}))
            open_object(window, "Certificates", "outside", "Pourquoi")
            window.see("n'est pas prête", f"{CERTS}/outside-1", "pki.kd-it.invalid/sign")
            assert "-witness" not in window.said(), "the chain says who signs in"
    finally:
        cluster.kubectl("-n", CERTS, "delete", "certificate", "outside", "--ignore-not-found", check=False)

    # The very last: nothing is issued without the controller. Its webhook lives beside it, and takes what
    # is created here.
    controller = "deployment/cert-manager"
    try:
        with window.step("a Certificate that has no Ready condition yet is not ready (I3)"):
            cluster.kubectl("-n", "cert-manager", "scale", controller, "--replicas=0")
            cluster.wait("the controller still runs", lambda: not cluster.kubectl(
                "-n", "cert-manager", "get", "pods", "-l", "app.kubernetes.io/component=controller", "-o", "name"))
            cluster.apply(certificate("untouched", "{name: absent, kind: Issuer}"), CERTS)
            whole_list(window, "Certificates")
            view_shows(window, "Pas prêts", there="untouched", away="web")
            window.shot("a Certificate without a condition in its list")
            open_object(window, "Certificates", "untouched")
            window.wait_for("nothing beside its name says that it is not ready",
                            lambda: any("Prêt · inconnu" in said for said in window.header()))
            window.shot("the page of a Certificate without a condition")
            window.tab("Pourquoi")
            window.see("Critique", "untouched n'est pas prêt", "Prêt · inconnu")
            assert not condition(cluster, "certificate", "untouched", CERTS), "it has a condition: this proves nothing"
    finally:
        cluster.kubectl("-n", CERTS, "delete", "certificate", "untouched", "--ignore-not-found", check=False)
        cluster.kubectl("-n", "cert-manager", "scale", controller, "--replicas=1", check=False)
