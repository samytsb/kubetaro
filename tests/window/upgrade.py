"""Before another version of Kubernetes, the diagnostic report, the newer versions of the app, and the
assistant that nobody has set up.

Rules U1 to U9, N1, C1 and C2 of docs/behaviour.md. The cluster of the runner is one version away from
the last one the app knows, so it has one target only. The choice of a target is played in a second
window, on the same cluster behind a small server that gives it an older version. That window has no
way out to GitHub either: what it asks for is counted there.
"""

import base64
import contextlib
import datetime
import gzip
import json
import os
import pathlib
import re
import socket
import socketserver
import subprocess
import tempfile
import threading
import time
from unittest import mock

from capacity import claim, clear, deployment, kept, tab_named, titled
from cluster import BUSYBOX
from window import clipboard, flat, open_app

NS = "kd-win-upgrade"
NODE = "kd-it-control-plane"
TITLE = "Avant une mise à jour"
SWITCH = re.compile(r"^Signaler les nouvelles versions")
OLD_DEVICES = "resource.k8s.io/v1beta1"
# In the values and in the manifest of a release: the page keeps neither.
WITNESS = "kd-win-witness-release-90ce"


# --- the objects --------------------------------------------------------------------------------


def budget(name, app, needs):
    return f"""
apiVersion: policy/v1
kind: PodDisruptionBudget
metadata: {{name: {name}}}
spec: {{minAvailable: {needs}, selector: {{matchLabels: {{app: {app}}}}}}}
---"""


DRAIN = "".join([
    deployment("never"), budget("never", "never", 1),
    # Three Pods that must be two, and one of them is never ready.
    deployment("waits", replicas=2), budget("waits", "waits", 2),
    f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: late}}
spec:
  selector: {{matchLabels: {{app: waits, late: "true"}}}}
  template:
    metadata: {{labels: {{app: waits, late: "true"}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: late
          image: {BUSYBOX}
          command: [sleep, "86400"]
          readinessProbe: {{exec: {{command: ["false"]}}}}
---""",
    deployment("twice", replicas=2), budget("twice-a", "twice", 1), budget("twice-b", "twice", 1),
    claim("disk"),
    f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: tied}}
spec:
  selector: {{matchLabels: {{app: tied}}}}
  template:
    metadata: {{labels: {{app: tied}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: tied
          image: {BUSYBOX}
          command: [sleep, "86400"]
          volumeMounts: [{{name: disk, mountPath: /disk}}]
      volumes: [{{name: disk, persistentVolumeClaim: {{claimName: disk}}}}]
---
apiVersion: v1
kind: Pod
metadata: {{name: alone}}
spec:
  terminationGracePeriodSeconds: 0
  containers:
    - name: alone
      image: {BUSYBOX}
      command: [sleep, "86400"]
      volumeMounts: [{{name: work, mountPath: /work}}]
  volumes: [{{name: work, emptyDir: {{}}}}]
""",
])

# It would refuse the Pods of a namespace that nobody has.
WEBHOOK = f"""
apiVersion: v1
kind: Service
metadata: {{name: gone, namespace: {NS}}}
spec: {{selector: {{app: nobody}}, ports: [{{port: 443}}]}}
---
apiVersion: admissionregistration.k8s.io/v1
kind: ValidatingWebhookConfiguration
metadata: {{name: kd-win-down}}
webhooks:
  - name: down.kd-win.invalid
    failurePolicy: Fail
    sideEffects: None
    admissionReviewVersions: [v1]
    namespaceSelector: {{matchLabels: {{kd-win/never: "true"}}}}
    clientConfig: {{service: {{name: gone, namespace: {NS}, path: /}}}}
    rules: [{{apiGroups: [""], apiVersions: [v1], operations: [CREATE], resources: [pods]}}]
"""


def release(name, api_version, kind):
    """What Helm keeps of the first revision of a release, made without a chart: the app only reads the
    Secret, and no chart installs an API that the cluster does not serve."""
    manifest = (f"---\napiVersion: {api_version}\nkind: {kind}\nmetadata:\n  name: {name}\n"
                f"  annotations: {{note: {WITNESS}}}\n")
    held = {"name": name, "namespace": NS, "version": 1, "manifest": manifest, "config": {"password": WITNESS},
            "info": {"status": "deployed"}, "chart": {"metadata": {"name": name, "version": "1.0.0"}}}
    packed = base64.b64encode(gzip.compress(json.dumps(held).encode()))
    return {
        "apiVersion": "v1", "kind": "Secret", "type": "helm.sh/release.v1",
        "metadata": {"name": f"sh.helm.release.v1.{name}.v1",
                     "labels": {"owner": "helm", "name": name, "status": "deployed", "version": "1"}},
        "data": {"release": base64.b64encode(packed).decode()},
    }


RELEASES = [
    release("old-policy", "policy/v1beta1", "PodDisruptionBudget"),
    release("old-claim", OLD_DEVICES, "ResourceClaim"),
    release("clean", "v1", "ConfigMap"),
]

# --- the page -----------------------------------------------------------------------------------


def opened(window):
    window.wait_for(f"the page {TITLE!r} is not open", lambda: window.heading() == TITLE)
    window.see("Lu à ", timeout=90)


def page(window, tab="Tout", again=False):
    """Opens the page from the list of the Nodes, on one of its tabs. `again`: the cluster is read
    again; an answer holds for five minutes."""
    clear(window)
    window.go("Nodes")
    window.click(TITLE, role="push button")
    opened(window)
    if again:
        window.click("Relire le cluster", role="push button")
        opened(window)
    window.click(re.compile(rf"^{tab}( \d+)?$"), role="page tab")


def lines(window):
    """The lines of the page, each with all it says."""
    return [(node, " ".join(part.name for part in node.all() if part.name))
            for node in window.nodes() if node.role == "list item" and node.shown()]


def listed(window, *pieces, timeout=20):
    """The line of the page that says all of `pieces`."""
    return window.wait_for(
        f"no line with {pieces}",
        lambda: next((node for node, said in lines(window) if all(piece in said for piece in pieces)), None),
        timeout,
    )


def under(window, name, but):
    """The lines that name `name` and do not say `but`: the objects of a line that is unfolded."""
    return [said for _, said in lines(window) if name in said and but not in said]


# The Markdown that "Copier en Markdown" takes is in the page, out of sight: the text of the page has all
# of the answer on every tab. So what a tab shows is read in its elements.
PARTS = ("Versions", "API retirées", "Manifestes des releases Helm", "Drain des Nodes", "Webhooks d'admission")


def parts(window, *wanted):
    """Waits until the page shows these parts, in this order, and no other."""
    window.wait_for(f"the parts of the page are not {wanted}", lambda: wanted == tuple(
        name for name in PARTS if window.find(name, role="heading", whole=False)))


def shows(window, pattern, role="paragraph"):
    """The element of the page that says `pattern`."""
    return window.wait_for(f"no {role} {pattern!r}", lambda: window.find(re.compile(pattern), role=role))


def targets(window):
    """The versions the page offers, and whether each is the one picked."""
    return {node.name: "pressed" in node.states for node in window.nodes()
            if node.role == "toggle button" and node.shown() and re.fullmatch(r"1\.\d+", node.name)}


def picked(window, *offered, target):
    """Waits until the page offers these versions, `target` being the one picked."""
    wanted = {version: version == target for version in offered}
    window.wait_for(f"the target is not {target}: {targets(window)}", lambda: targets(window) == wanted)


def menu(window, item):
    """Opens the menu at the foot of the sidebar, and gives its item."""
    if not window.find(SWITCH):
        window.click("Plus", role="combo box")
    return window.wait_for(f"no item {item!r}", lambda: window.find(item))


def before_an_upgrade(window, cluster):
    with window.step("make budgets, Pods, a webhook and Helm releases that an upgrade would meet"):
        cluster.apply(DRAIN, NS)
        cluster.apply(json.dumps({"apiVersion": "v1", "kind": "List", "items": RELEASES}), NS)
        cluster.apply(WEBHOOK)
        for name in ("never", "waits", "twice", "tied"):
            cluster.ready("deployment", name, NS)
        cluster.kubectl("-n", NS, "wait", "--for=condition=Ready", "pod/alone", "--timeout=90s")

        def held(name):
            status = cluster.get("pdb", name, NS).get("status", {})
            return [status.get(key) for key in ("desiredHealthy", "currentHealthy", "expectedPods")]
        wanted = {"never": [1, 1, 1], "waits": [2, 2, 3], "twice-a": [1, 2, 2], "twice-b": [1, 2, 2]}

        def worked_out():
            # When a Pod of two budgets changes, Kubernetes counts again for one of the two only: the other
            # keeps what it said before the Pods were ready, until somebody touches it.
            cluster.kubectl("-n", NS, "annotate", "pdb", "twice-a", "twice-b", f"kd-win/touched={time.time()}",
                            "--overwrite")
            return all(held(name) == status for name, status in wanted.items())
        cluster.wait("Kubernetes did not work out the budgets", worked_out)

    with window.step("open the page from the list of the Nodes: how much there is to settle"):
        page(window, again=True)
        window.see("Passer de 1.37 à")
        parts(window, "Versions", "API retirées", "Drain des Nodes", "Webhooks d'admission")
        # Two budgets, the Pods of two budgets, the Pod alone and the webhook.
        shows(window, r"^5 points à régler avant de passer en 1\.38$", role="status bar")
        # The Pod whose volume is on its Node.
        shows(window, r"^1 autre à vérifier\. \d+ workloads s'arrêteront un moment pendant le drain de leur Node\.$")
        window.shot("before an upgrade")

    with window.step("the page says what it does not check"):
        page(window)
        shows(window, "^Ce que cette page ne vérifie pas$", role="heading")
        for text in ("Argo CD, External Secrets, cert-manager et les autres contrôleurs",
                     "Les retraits viennent de la documentation de Kubernetes, jusqu'à la 1.38.",
                     "Le compteur est celui d'une seule API server, depuis son démarrage."):
            shows(window, "^" + re.escape(text))

    with window.step("open it from the palette"):
        clear(window)
        window.go("Pods")
        window.palette("Avant une mise")
        opened(window)

    with window.step("one version ahead only: p stays on it"):
        page(window)
        picked(window, "1.38", target="1.38")
        window.key("p")
        picked(window, "1.38", target="1.38")

    with window.step("the versions: the API server, and the kubelets that the target accepts"):
        page(window)
        window.key("2")
        parts(window, "Versions")
        said = cluster.get("node", NODE)["status"]["nodeInfo"]["kubeletVersion"]
        assert said.startswith("v1.37."), said
        listed(window, "1.35", "1.36", "1.37", "1.38", "API server", "Kubelets", "1 Node",
               "Acceptés par une API server 1.38")
        listed(window, "1 Node à 3 versions au plus de la 1.38")
        window.shot("the versions")

    with window.step("the APIs that go away in the next version"):
        page(window, "API")
        parts(window, "API retirées")
        shows(window, r"^API retirées en 1\.38$", role="heading")
        if OLD_DEVICES in cluster.kubectl("api-versions").split():
            listed(window, "DeviceClass en v1beta1 : servie")
        else:
            listed(window, "Ce cluster ne sert aucune des 4 API qui partent", "DeviceClass v1beta1")

    with window.step("read the manifests of the Helm releases: two name an API that goes away"):
        page(window, "API", again=True)
        listed(window, "3 releases Helm n'ont pas été lues.", "Leurs manifestes sont dans des Secrets.")
        assert "old-policy" not in window.said(), "a manifest was read before anybody asked"
        tab_named(window, "API")
        window.click("Lire les manifestes", role="push button")
        listed(window, "old-policy", timeout=60)
        parts(window, "API retirées", "Manifestes des releases Helm")
        shows(window, r"^Manifestes des releases Helm 2 3 lus à \d\d:\d\d, aucune valeur gardée$", role="heading")
        window.see("policy/v1beta1 déjà retirée en 1.25, devient policy/v1 servie depuis la 1.21")
        listed(window, "old-policy", "Release Helm", NS,
               "La révision 1 la nomme : la prochaine mise à jour de la release échouera")
        listed(window, "old-claim", "La révision 1 la nomme : une fois le cluster en 1.38, "
                                    "la prochaine mise à jour de la release échouera")
        listed(window, "1 autre release : aucune API retirée jusqu'à la 1.38")
        tab_named(window, "API 2")
        assert WITNESS not in window.said(), "a value of a release shows"
        window.shot("the manifests of the releases")

    with window.step("open a release from its line, and come back"):
        page(window, "API")
        if window.find("Lire les manifestes", role="push button"):
            window.click("Lire les manifestes", role="push button")
        window.click(listed(window, "old-policy", "La révision 1 la nomme", timeout=60))
        window.wait_for("the release is not open", lambda: titled(window, "old-policy"))
        window.key("ctrl+bracketleft")
        opened(window)

    with window.step("what a drain of the Nodes meets"):
        page(window, "Drain")
        parts(window, "Drain des Nodes")
        tab_named(window, "Drain 5")
        listed(window, "never", "Exige 1 Pod prêt sur 1 : n'autorise jamais d'en arrêter un",
               "PodDisruptionBudget", NS, NODE)
        listed(window, "waits", "Exige 2 Pods prêts, 2 pour l'instant : débloqué quand 1 Pod de plus sera prêt")
        listed(window, "2 Pods", "Choisi par 2 budgets, twice-a et twice-b : Kubernetes refuse l'éviction")
        listed(window, "alone", "Sans contrôleur : le drain s'arrête, et rien ne le recrée si on le supprime")
        listed(window, "tied-", "Son volume est sur ce Node : il ne peut pas repartir ailleurs")
        listed(window, "2 budgets laissent chacun partir au moins 1 Pod")
        listed(window, "avec un emptyDir : son contenu est perdu avec le Pod")
        window.shot("the drain")

    with window.step("unfold the Pods of two budgets with a click, then fold them"):
        page(window, "Drain")
        assert not under(window, "twice-", but="Choisi par"), "it is unfolded already"
        window.click(listed(window, "2 Pods", "Choisi par 2 budgets"))
        window.wait_for("the two Pods do not show", lambda: len(under(window, "twice-", but="Choisi par")) == 2)
        window.click(listed(window, "2 Pods", "Choisi par 2 budgets"))
        window.wait_for("the two Pods still show", lambda: not under(window, "twice-", but="Choisi par"))

    with window.step("with the keyboard: the last line unfolds with the right arrow and folds with the left"):
        page(window, "Drain")
        assert not under(window, "alone", but="Sans contrôleur"), "it is unfolded already"
        window.key("End")
        window.key("Right")
        window.wait_for("the Pod with an emptyDir does not show",
                        lambda: under(window, "alone", but="Sans contrôleur"))
        window.key("Left")
        window.wait_for("the Pod with an emptyDir still shows",
                        lambda: not under(window, "alone", but="Sans contrôleur"))

    with window.step("open a budget from its line, and come back to the same tab"):
        page(window, "Drain")
        window.click(listed(window, "never", "n'autorise jamais d'en arrêter un"))
        window.wait_for("the budget is not open", lambda: titled(window, "never"))
        window.key("ctrl+bracketleft")
        window.wait_for("the budget is still open", lambda: not titled(window, "never"))
        # The step with the release asks that one press is enough: this one is about the tab.
        if window.heading() != TITLE:
            window.key("ctrl+bracketleft")
        opened(window)
        parts(window, "Drain des Nodes")

    with window.step("a webhook that nobody answers"):
        page(window, "Webhooks")
        tab_named(window, "Webhooks 1")
        listed(window, "down.kd-win.invalid", "Refuse les Pods : aucun Pod prêt derrière gone",
               "ValidatingWebhook", NS)
        parts(window, "Webhooks d'admission")
        window.shot("a webhook that nobody answers")

    with window.step("copy the page: all of it, whatever the tab"):
        page(window, "Webhooks")
        window.click("Copier en Markdown", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = flat(clipboard())
        for text in (f"# {TITLE}", "de 1.37 à 1.38", "- [ ] **never** (PodDisruptionBudget",
                     "- [ ] **alone** (Pod", "- [x] **2 budgets**", "## Ce que cette page ne vérifie pas"):
            assert text in copied, f"{text!r} is not in {copied}"
        assert WITNESS not in copied, "a value of a release is in the copy"

    with window.step("settle two of them: the answer stays until the cluster is read again"):
        page(window, "Drain", again=True)
        tab_named(window, "Drain 5")
        cluster.kubectl("-n", NS, "patch", "pdb", "never", "--type=merge", "-p", '{"spec": {"minAvailable": 0}}')
        cluster.kubectl("-n", NS, "delete", "pod", "alone", "--wait=true")
        cluster.wait("the budget lets nothing go",
                     lambda: cluster.get("pdb", "never", NS)["status"]["disruptionsAllowed"] == 1)
        page(window, "Drain")
        listed(window, "alone", "Sans contrôleur")
        window.key("r")
        window.gone("Sans contrôleur", "n'autorise jamais d'en arrêter un", timeout=60)
        listed(window, "Aucun Pod sans contrôleur")
        listed(window, "3 budgets laissent chacun partir au moins 1 Pod")
        tab_named(window, "Drain 3")

    with window.step("y copies what the page says now"):
        page(window, "Drain")
        window.key("y")
        window.wait_for("the new answer is not copied", lambda: "- [x] **3 budgets**" in clipboard())
        assert "**never**" not in clipboard(), clipboard()

    with window.step("take the webhook away: nothing refuses everything any more"):
        cluster.kubectl("delete", "validatingwebhookconfiguration", "kd-win-down")
        page(window, "Webhooks", again=True)
        listed(window, "Aucun webhook ne refuse tout quand il ne répond pas", timeout=60)
        window.gone("down.kd-win.invalid")
        tab_named(window, "Webhooks")


# --- the app itself -----------------------------------------------------------------------------


def diagnostic_report(window, cluster):
    def shown():
        return next((node for node in window.nodes() if node.id == "diagnostic-report"), None)

    with window.step("read the diagnostic report, then copy it: it names nothing of the cluster"):
        clear(window)
        window.go("Pods")
        window.click(menu(window, "Rapport de diagnostic…"))
        window.see("À joindre à un signalement de problème.", "[last panic]")
        window.shot("the diagnostic report")
        read = shown().words()
        window.click("Copier le rapport", role="push button")
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        assert flat(copied) == read, "what is copied is not what is on the page"
        version = json.loads(cluster.kubectl("get", "--raw", "/version"))["gitVersion"]
        for text in ("Kubetaro diagnostic report", "[connection]", "context: ctx-", f"server version: {version}",
                     "engine: live", "[objects]", "[watches]"):
            assert text in copied, f"{text!r} is not in {copied}"
        for name in (cluster.context, "kubernetes-admin", "127.0.0.1", "kd-win", NODE):
            assert name not in copied, f"{name!r} is in the report"

    with window.step("open the report from the palette, and close it with Escape"):
        clear(window)
        window.go("Pods")
        window.palette("Rapport de diagnostic")
        window.wait_for("the report is not open", shown)
        window.key("Escape")
        window.wait_for("the report is still open", lambda: not shown())


def assistant(window):
    """Not set up. A key is never typed, and a question is never sent."""
    off = "L'assistant est désactivé"

    def settings():
        return window.find("Réglages de l'assistant", role="heading")

    def closed():
        """The page of the Pods, with neither the panel nor its settings."""
        clear(window)
        window.go("Pods")
        window.gone(off)

    def saved():
        return re.findall(r"^(?:base_url|model|key_saved) = .*$", kept(), re.M)

    with window.step("open the assistant from the sidebar: it is off, and says what it would send"):
        closed()
        window.click("Assistant", role="push button", whole=False)
        window.see(off, "Il ne reçoit jamais les valeurs des Secrets.",
                   "L'assistant ne fait que lire et proposer. Toute action passe par la confirmation de l'app.")
        assert "disabled" in window.find("Nouvelle conversation", role="push button").states
        assert not window.find("Envoyer", role="push button"), "a question can be sent"
        window.shot("the assistant is off")
        window.key("Escape")
        window.gone(off)

    with window.step("Ctrl+J opens it and closes it, and Enter there opens its settings"):
        closed()
        window.key("ctrl+j")
        window.see(off)
        window.key("ctrl+j")
        window.gone(off)
        window.key("ctrl+j")
        window.see(off)
        window.key("Return")
        window.wait_for("the settings are not open", settings)
        # Escape closes the settings, then the panel.
        window.key("Escape")
        window.wait_for("the settings are still open", lambda: not settings())
        window.see(off)
        window.key("Escape")
        window.gone(off)

    wrong = "Utilisez https, ou http pour 127.0.0.1 ou localhost, sans utilisateur, requête ni fragment."
    no_key, no_model = "Saisissez la clé d'API.", "Saisissez le nom du modèle (1 à 200 caractères)."

    def open_settings():
        closed()
        window.click(menu(window, "Réglages de l'assistant…"))
        window.wait_for("the settings are not open", settings)

    def dropped():
        """"Annuler" closes the settings, nothing of them is kept, and the assistant is still off."""
        window.click("Annuler", role="push button")
        window.wait_for("the settings are still open", lambda: not settings())
        assert not saved(), saved()
        window.key("ctrl+j")
        window.see(off)
        window.key("Escape")
        window.gone(off)

    with window.step("save its settings with a wrong address: they stay open, and nothing is saved"):
        open_settings()
        window.see("Ce qui est envoyé")
        for address in ("http://assistant.invalid/v1", "https://reader@assistant.invalid/v1"):
            window.fill("URL de base", address, role="entry")
            window.click("Enregistrer", role="push button")
            assert settings(), f"the settings closed with {address}"
            assert not saved(), saved()
        window.shot("the settings of the assistant refuse")
        dropped()

    with window.step("each field of its settings that is refused says why under it"):
        open_settings()
        for address in ("http://assistant.invalid/v1", "https://reader@assistant.invalid/v1"):
            window.fill("URL de base", address, role="entry")
            window.gone(wrong)
            window.click("Enregistrer", role="push button")
            window.see(wrong, no_model, no_key)
        window.fill("URL de base", "https://assistant.invalid/v1", role="entry")
        window.click("Enregistrer", role="push button")
        window.see(no_model, no_key)
        window.gone(wrong)
        dropped()

    with window.step("save and test its settings without a key: nothing is sent, and nothing is saved"):
        open_settings()
        window.fill("URL de base", "https://assistant.invalid/v1", role="entry")
        window.fill("Modèle", "witness-model", role="entry")
        window.click("Enregistrer et tester", role="push button")
        assert settings(), "the settings closed without a key"
        # A test that is on its way, then its result, have a line of their own there.
        assert not window.find(re.compile(r"\S"), role="status bar"), "a test was sent"
        dropped()


# --- a second window: an older cluster, and no way to GitHub ------------------------------------


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True

    def __init__(self, handler):
        super().__init__(("127.0.0.1", 0), handler)
        self.port = self.server_address[1]
        threading.Thread(target=self.serve_forever, daemon=True).start()


class ClosedDoor(socketserver.StreamRequestHandler):
    """The proxy of a network that lets nothing out: it keeps the address, and refuses."""

    def handle(self):
        with contextlib.suppress(OSError):
            asked = self.rfile.readline().decode(errors="replace").split()
            self.server.asked.append(" ".join(asked[:2]))
            self.wfile.write(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")


class OlderCluster(socketserver.StreamRequestHandler):
    """The way to the API server of the runner, but for its version, that is 1.34. One request for
    each connection: a second one would go through unread."""

    def handle(self):
        with contextlib.suppress(OSError):
            head = [self.rfile.readline()]
            while head[-1].strip():
                head.append(self.rfile.readline())
            if len(head) < 2:
                return
            if head[0].split()[1].split(b"?")[0] == b"/version":
                body = json.dumps(self.server.version).encode()
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n"
                                 b"Content-Length: %d\r\n\r\n%s" % (len(body), body))
                return
            lines = [line for line in head[:-1] if not line.lower().startswith(b"connection:")]
            with socket.create_connection(self.server.behind) as there:
                there.sendall(b"".join([*lines, b"Connection: close\r\n\r\n"]))
                threading.Thread(target=self.send, args=[there], daemon=True).start()
                while data := there.recv(65536):
                    self.wfile.write(data)
            # It wakes `send`, which holds the reader that is closed after this.
            self.connection.shutdown(socket.SHUT_RDWR)

    def send(self, there):
        """The body of the request; then the app went away, and the answer stops too."""
        with contextlib.suppress(OSError):
            while data := self.rfile.read1(65536):
                there.sendall(data)
            there.shutdown(socket.SHUT_RDWR)


@contextlib.contextmanager
def older_cluster(cluster):
    """The kubeconfig of the same cluster, that says it is in version 1.34."""
    proxy = subprocess.Popen(
        ["kubectl", "--kubeconfig", cluster.kubeconfig, "--context", cluster.context, "proxy", "--port=0"],
        stdout=subprocess.PIPE, text=True,
    )
    try:
        # "Starting to serve on 127.0.0.1:41234"
        port = int(proxy.stdout.readline().rsplit(":", 1)[1])
        server = Server(OlderCluster)
        server.behind = ("127.0.0.1", port)
        server.version = json.loads(cluster.kubectl("get", "--raw", "/version"))
        server.version.update(minor="34", gitVersion="v1.34.0")
        with tempfile.TemporaryDirectory() as folder:
            config = pathlib.Path(folder, "config.json")
            config.write_text(json.dumps({
                "apiVersion": "v1", "kind": "Config", "current-context": "older",
                "clusters": [{"name": "older", "cluster": {"server": f"http://127.0.0.1:{server.port}"}}],
                "users": [{"name": "nobody", "user": {}}],
                "contexts": [{"name": "older", "context": {"cluster": "older", "user": "nobody"}}],
            }))
            yield str(config)
        server.shutdown()
    finally:
        proxy.terminate()
        proxy.wait(timeout=20)


@contextlib.contextmanager
def second_window(window, name, config, pictures, saved=""):
    """The app a second time, with folders of its own, its settings `saved`, and a proxy that refuses
    everything. Its steps go in the report of the first. Gives the window, what it asked the proxy
    for, and its settings."""
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        home = pathlib.Path(folder)
        door = Server(ClosedDoor)
        door.asked = []
        told = {f"XDG_{what}_HOME": str(home / what.lower()) for what in ("CONFIG", "DATA", "STATE", "CACHE")}
        told |= {"HTTPS_PROXY": f"http://127.0.0.1:{door.port}", "NO_PROXY": "127.0.0.1,localhost"}
        settings = home / "config" / "kubetaro" / "preferences.toml"
        if saved:
            settings.parent.mkdir(mode=0o700, parents=True)
            settings.write_text(saved)
        with mock.patch.dict(os.environ, told):
            other = open_app(window.app.args[0], window.out / name, "--kubeconfig", config, "--context", "older",
                             "--lang", "fr", "--window-bounds", "0,0,1440,900")
        # The numbers of the pictures of the windows must not meet.
        other.out, other.steps, other.pictures = window.out, window.steps, pictures
        try:
            yield other, door.asked, lambda: settings.read_text() if settings.exists() else ""
        finally:
            other.app.terminate()
            with contextlib.suppress(subprocess.TimeoutExpired):
                other.app.wait(20)
            door.shutdown()
            window.front()


GITHUB = "CONNECT github.com:443"


def older(other, asked, settings):
    offered = ("1.35", "1.36", "1.37")

    with other.step("a cluster in 1.34: three versions are offered, and the page opens on the next one"):
        page(other)
        other.see("Passer de 1.34 à")
        shows(other, r"^API retirées en 1\.35$", role="heading")
        picked(other, *offered, target="1.35")
        listed(other, "Aucune API ne part jusqu'à la 1.35")
        listed(other, f"{NODE} en 1.37",
               "Plus récent que la 1.35 : un kubelet n'est jamais plus récent que son API server")

    with other.step("choose the last one: the page says the versions on the way"):
        page(other)
        other.click("1.37", role="toggle button")
        picked(other, *offered, target="1.37")
        shows(other, r"^API retirées jusqu'à la 1\.37$", role="heading")
        listed(other, "L'API server passe par chaque version, l'une après l'autre : 1.35, 1.36, 1.37")
        listed(other, "Ce cluster ne sert aucune des 3 API qui partent", "ServiceCIDR v1beta1")
        listed(other, "1 Node à 3 versions au plus de la 1.37")
        other.gone("un kubelet n'est jamais plus récent que son API server")
        other.shot("another target")

    with other.step("p goes to the next version, and from the last one to the first"):
        page(other)
        other.click("1.35", role="toggle button")
        for target in ("1.36", "1.37", "1.35"):
            other.key("p")
            picked(other, *offered, target=target)

    with other.step("ask for the newer versions of the app without a network: one request, and no message"):
        clear(other)
        other.go("Pods")
        assert not asked, f"something left before anybody asked: {asked}"
        assert "[new_version]" not in settings().splitlines(), settings()
        item = menu(other, SWITCH)
        assert "Demande la dernière à GitHub, une fois par jour au plus" in item.words(), item
        assert "checked" not in item.states, "it is on already"
        other.click(item)
        other.wait_for("the menu is closed, or the switch is off",
                       lambda: "checked" in getattr(other.find(SWITCH), "states", ()))
        other.wait_for("nothing asks GitHub", lambda: asked, timeout=60)
        other.wait_for("the choice is not saved", lambda: re.search(
            r'^\[new_version\]\non = true\nchecked = "', settings(), re.M))
        other.shot("the switch of the newer versions")
        assert "est sorti" not in other.said(sidebar=True), "a version came from nowhere"
        other.key("Escape")
        other.wait_for("the menu is still open", lambda: not other.find(SWITCH))

    with other.step("turn it off, then on again the same day: nothing more is asked"):
        clear(other)
        other.go("Pods")
        for on in (False, True):
            other.click(menu(other, SWITCH))
            other.wait_for(f"the choice is not saved: {on}",
                           lambda on=on: ("\non = true\n" in settings()) == on and "\nchecked = " in settings())
        other.key("Escape")
        # The first request left within the time of these pages.
        for name in ("Deployments", "Nodes", "Pods"):
            other.go(name)
        assert asked == [GITHUB], asked


def told_before(other, asked, settings, old):
    notice = "Kubetaro 9.9.9 est sorti"

    with other.step("a newer version that is known shows again without a network"):
        other.wait_for(f"nothing says {notice!r}", lambda: notice in other.said(sidebar=True), timeout=60)
        assert other.find("Voir les nouveautés", role="link", whole=False), "no way to what is new"
        # Two days have passed: it asks once more, and nothing of the refusal shows.
        other.wait_for("nothing asks GitHub", lambda: asked, timeout=60)
        other.wait_for("the time of the request is not saved",
                       lambda: "\nchecked = " in settings() and old not in settings())
        assert notice in other.said(sidebar=True), "the refusal took the notice away"
        other.shot("a newer version")

    with other.step("silence that version with its cross"):
        other.click("Ne plus afficher la 9.9.9", role="push button")
        other.wait_for("the notice is still there", lambda: notice not in other.said(sidebar=True))
        other.wait_for("the choice is not saved", lambda: 'dismissed = "9.9.9"' in settings())
        assert asked == [GITHUB], asked


def play(window, cluster):
    try:
        before_an_upgrade(window, cluster)
    finally:
        # It is of the whole cluster: it goes even when a step failed.
        cluster.kubectl("delete", "validatingwebhookconfiguration", "kd-win-down", "--ignore-not-found")
    diagnostic_report(window, cluster)
    assistant(window)

    with window.step("the same app on an older cluster, without a network"):
        with older_cluster(cluster) as config:
            with second_window(window, "older", config, 500) as (other, asked, settings):
                older(other, asked, settings)
            two_days = datetime.datetime.now(datetime.UTC) - datetime.timedelta(days=2)
            old = two_days.strftime("%Y-%m-%dT%H:%M:%SZ")
            saved = f'[new_version]\non = true\nchecked = "{old}"\nlatest = "9.9.9"\n'
            with second_window(window, "newer", config, 600, saved) as (other, asked, settings):
                told_before(other, asked, settings, old)
