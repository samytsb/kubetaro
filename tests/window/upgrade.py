"""Before another version of Kubernetes, the diagnostic report, the newer versions of the app, and the
assistant that nobody has set up.

Rules U1 to U9, N1, C1 and C2 of docs/behaviour.md. The cluster of the runner is one version away from
the last one the app knows, so it has one target only. The choice of a target is played in a second
window, on the same cluster behind a small server that gives it an older version, and that goes away
for a moment. That window has no way out to GitHub either: what it asks for is counted there.
"""

import base64
import contextlib
import datetime
import gzip
import json
import pathlib
import re
import socket
import socketserver
import subprocess
import tempfile
import threading
import time

from capacity import another_minute, claim, deployment, kept, read_at, tab_named
from cluster import BUSYBOX
from network import never_well, not_well, without_a_count
from rights import every_namespace, only_namespace
from second import Relay, second_app
from window import FIELDS, clipboard, flat, says

NS = "kd-win-upgrade"
NODE = "kd-it-control-plane"
TITLE = "Avant une mise à jour"
SWITCH = re.compile(r"^Signaler les nouvelles versions")
OLD_DEVICES = "resource.k8s.io/v1beta1"
# In the values and in the manifest of a release: the page keeps neither.
WITNESS = "kd-win-witness-release-90ce"
# A request about the objects, not about the kinds that the cluster serves.
OBJECTS = re.compile(rb"GET (/api/v1|/apis/[^/ ]+/[^/ ]+)/[^ ]")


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
                     "Les retraits viennent de la documentation de Kubernetes, jusqu'à la 1.38."):
            shows(window, "^" + re.escape(text))

    with window.step("open it from the palette"):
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
        window.wait_for("the release is not open", lambda: window.object() == "old-policy")
        window.key("ctrl+bracketleft")
        opened(window)

    with window.step("what a drain of the Nodes meets"):
        page(window, "Drain")
        parts(window, "Drain des Nodes")
        tab_named(window, "Drain 5")
        listed(window, "never", "Exige 1 Pod prêt sur 1 : n'autorise jamais d'en arrêter un",
               "PodDisruptionBudget", NS, NODE)
        listed(window, "waits", "Exige 2 Pods prêts, 2 pour l'instant : débloqué quand 1 Pod de plus sera prêt")
        listed(window, "2 Pods", "Dans 2 budgets, twice-a et twice-b : Kubernetes refuse l'éviction")
        listed(window, "alone", "Sans contrôleur : le drain s'arrête, et rien ne le recrée si on le supprime")
        listed(window, "tied-", "Son volume est sur ce Node : il ne peut pas repartir ailleurs")
        listed(window, "2 budgets laissent chacun partir au moins 1 Pod")
        listed(window, "avec un emptyDir : son contenu est perdu avec le Pod")
        window.shot("the drain")

    with window.step("unfold the Pods of two budgets with a click, then fold them"):
        page(window, "Drain")
        assert not under(window, "twice-", but="Dans 2 budgets"), "it is unfolded already"
        window.click(listed(window, "2 Pods", "Dans 2 budgets"))
        window.wait_for("the two Pods do not show", lambda: len(under(window, "twice-", but="Dans 2 budgets")) == 2)
        window.click(listed(window, "2 Pods", "Dans 2 budgets"))
        window.wait_for("the two Pods still show", lambda: not under(window, "twice-", but="Dans 2 budgets"))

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
        window.wait_for("the budget is not open", lambda: window.object() == "never")
        window.key("ctrl+bracketleft")
        window.wait_for("the budget is still open", lambda: window.object() != "never")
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

    with window.step("the word of a copy goes away with its tab"):
        page(window, "Webhooks")
        window.key("y")
        window.see("Copié dans le presse-papiers")
        # Nothing else takes it away: it would stay for as long as the page does.
        for tab in ("4", "5"):
            window.key(tab)
            window.gone("Copié dans le presse-papiers", timeout=2)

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
    title = "Rapport de diagnostic"

    with window.step("read the diagnostic report, then copy it: it names nothing of the cluster"):
        window.go("Pods")
        window.click(menu(window, "Rapport de diagnostic…"))
        window.popup(title, "À joindre à un signalement de problème.", "[last panic]")
        window.shot("the diagnostic report")
        read = next(node for node in window.nodes() if node.id == "diagnostic-report").words()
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
        window.click("Fermer", role="push button")
        window.closed(title)

    with window.step("open the report from the palette, and close it with Escape"):
        window.go("Pods")
        window.palette(title)
        window.popup(title)
        window.key("Escape")
        window.closed(title)


def assistant(window):
    """Not set up. A key is never typed, and a question is never sent."""
    off, settings = "L'assistant est désactivé", "Réglages de l'assistant"

    def closed():
        """The page of the Pods, without the panel: `window.clear` may leave it after a step that failed."""
        window.go("Pods")
        if window.find(off, role="heading"):
            window.click("Fermer", role="push button")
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
        window.popup(settings)
        # Escape closes the settings, then the panel.
        window.key("Escape")
        window.closed(settings)
        window.see(off)
        window.key("Escape")
        window.gone(off)

    wrong = "Utilisez https, ou http pour 127.0.0.1 ou localhost, sans utilisateur, requête ni fragment."
    no_key, no_model = "Saisissez la clé d'API.", "Saisissez le nom du modèle (1 à 200 caractères)."

    def open_settings():
        closed()
        window.click(menu(window, "Réglages de l'assistant…"))
        window.popup(settings)

    def dropped():
        """"Annuler" closes the settings, nothing of them is kept, and the assistant is still off."""
        window.click("Annuler", role="push button")
        window.closed(settings)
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
            assert window.dialog(settings), f"the settings closed with {address}"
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
        assert window.dialog(settings), "the settings closed without a key"
        window.see(no_key)
        # A test that is on its way says so, then what the server answered.
        said = window.said()
        assert "Test en cours" not in said and "a répondu" not in said, said
        dropped()


# --- a second window: an older cluster, and no way to GitHub ------------------------------------


class Server(socketserver.ThreadingTCPServer):
    daemon_threads, request_queue_size = True, 128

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
            path = head[0].split()[1].split(b"?")[0]
            failure = self.server.broken.get(path)
            if failure is not None:
                self.answer(b"500 Internal Server Error", failure)
                return
            if path == b"/metrics":
                # It has the counter of the calls to the deprecated APIs, which a step holds back.
                self.server.counter.wait(120)
            if OBJECTS.match(head[0]):
                # A step holds them back, then the Warning Events, which are asked for once the first list of
                # Events has come. The app gives an answer 30 s to begin.
                self.server.lists.wait(25)
                if b"type%3DWarning" in head[0]:
                    self.server.warnings.wait(25)
            if path == b"/version":
                self.answer(b"200 OK", self.server.version)
                return
            lines = [line for line in head[:-1] if not line.lower().startswith(b"connection:")]
            with socket.create_connection(self.server.behind) as there:
                there.sendall(b"".join([*lines, b"Connection: close\r\n\r\n"]))
                threading.Thread(target=self.send, args=[there], daemon=True).start()
                while data := there.recv(65536):
                    self.wfile.write(data)
            self.server.given.add(path)
            # It wakes `send`, which holds the reader that is closed after this.
            self.connection.shutdown(socket.SHUT_RDWR)

    def answer(self, status, value):
        """An answer that is not the one of the cluster: an object, or a plain text as the kubelet writes it."""
        plain = isinstance(value, str)
        kind, body = b"text/plain" if plain else b"application/json", (value if plain else json.dumps(value)).encode()
        self.wfile.write(b"HTTP/1.1 %s\r\nContent-Type: %s\r\nConnection: close\r\n"
                         b"Content-Length: %d\r\n\r\n%s" % (status, kind, len(body), body))

    def send(self, there):
        """The body of the request; then the app went away, and the answer stops too."""
        with contextlib.suppress(OSError):
            while data := self.rfile.read1(65536):
                there.sendall(data)
            there.shutdown(socket.SHUT_RDWR)


@contextlib.contextmanager
def older_cluster(cluster):
    """The kubeconfig of the same cluster, that says it is in version 1.34, the relay that is its network, and
    its server: events let its metrics, its objects and its Warning Events through, it fails the paths of
    `broken` with what they hold, and `given` has those that it answered."""
    proxy = subprocess.Popen(
        ["kubectl", "--kubeconfig", cluster.kubeconfig, "--context", cluster.context, "proxy", "--port=0"],
        stdout=subprocess.PIPE, text=True,
    )
    with contextlib.ExitStack() as held:
        held.callback(proxy.wait, timeout=20)
        held.callback(proxy.terminate)
        # "Starting to serve on 127.0.0.1:41234"
        port = int(proxy.stdout.readline().rsplit(":", 1)[1])
        server = held.enter_context(Server(OlderCluster))
        held.callback(server.shutdown)
        server.behind = ("127.0.0.1", port)
        server.counter, server.lists, server.warnings = (threading.Event() for _ in range(3))
        for held_back in (server.counter, server.lists, server.warnings):
            held_back.set()
        server.broken, server.given = {}, set()
        server.version = json.loads(cluster.kubectl("get", "--raw", "/version"))
        server.version.update(minor="34", gitVersion="v1.34.0")
        relay = Relay("127.0.0.1", server.port)
        held.callback(relay.cut)
        config = pathlib.Path(held.enter_context(tempfile.TemporaryDirectory()), "config.json")
        config.write_text(json.dumps({
            "apiVersion": "v1", "kind": "Config", "current-context": "older",
            "clusters": [{"name": "older", "cluster": {"server": f"http://127.0.0.1:{relay.port}"}}],
            "users": [{"name": "nobody", "user": {}}],
            "contexts": [{"name": "older", "context": {"cluster": "older", "user": "nobody"}}],
        }))
        yield config, relay, server


@contextlib.contextmanager
def without_github(window, name, title, config, saved=""):
    """`second_app` with its settings `saved`, and a proxy that refuses everything. Gives the window, what
    it asked the proxy for, and its settings."""
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as home, Server(ClosedDoor) as door:
        door.asked = []
        settings = pathlib.Path(home, "config", "kubetaro", "preferences.toml")
        if saved:
            settings.parent.mkdir(mode=0o700, parents=True)
            settings.write_text(saved)
        way_out = {"HTTPS_PROXY": f"http://127.0.0.1:{door.port}", "NO_PROXY": "127.0.0.1,localhost"}
        try:
            with second_app(window, name, title, config, "older", home=home, more=way_out) as other:
                yield other, door.asked, lambda: settings.read_text() if settings.exists() else ""
        finally:
            door.shutdown()


GITHUB = "CONNECT github.com:443"


def first_page(other, server):
    """What the first pages say before the cluster gave any object: the overview, on which the app opens,
    then "Problèmes". Then all but the Warning Events are read."""
    try:
        with other.step("nothing is read yet: neither the overview nor Problèmes says that all is well (O1, I2)"):
            other.see("Lecture du cluster…")
            not_well(other)
            without_a_count(other, timeout=2)
            other.shot("the overview, before the cluster has answered")
            other.go("Problèmes")
            other.see("Dans tout le cluster", "Nodes prêts —")
            not_well(other)
            # A number after one of these names would be a count of what nobody read.
            other.wait_for("a view counts its problems", lambda: all(other.find(name, role="page tab") for name in (
                "Ouverts", "En observation", "Résolus aujourd'hui")), timeout=2)
    finally:
        server.lists.set()

    try:
        with other.step("the cluster answers: until its problem is there, nothing says that all is well (I2)"):
            never_well(other, "late a 1 réplica indisponible")

        with other.step("its Warning Events are still on their way: nothing says that the rest is well (I2)"):
            # The last of what the problems are read from, but for them.
            other.wait_for("the claims are not read", lambda: b"/api/v1/persistentvolumeclaims" in server.given)
            end = time.time() + 5
            while time.time() < end:
                not_well(other)
            # They are held back up to here: before them it could have said it.
            other.see(re.compile(r"Événements récents (Tous les événements )?Lecture en cours…"), timeout=2)
            other.shot("Problèmes, before the Warning Events")
    finally:
        server.warnings.set()

    with other.step("the Warning Events have come: the rest is well"):
        other.see("Tout le reste va bien", timeout=60)
        other.gone("Lecture en cours…")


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
            # The keys left the button that was clicked: its ring does not stay on another version.
            at = other.focused()
            assert at and at.role != "toggle button", at

    with other.step("ask for the newer versions of the app without a network: one request, and no message"):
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


def offline(other, relay, counter):
    """The API server of this window goes away, then comes back. `objects.py` plays what is dimmed
    meanwhile, and why."""
    words = "Hors ligne · cache local"

    def is_offline():
        """The foot of the sidebar says it. The top bar has these words among others."""
        return other.find(words, role="section") is not None

    def without_a_server():
        relay.cut()
        other.wait_for("the foot does not say that the app is offline", is_offline, timeout=60)

    def is_back():
        return not is_offline() and other.find(re.compile("^Connecté"), role="section") is not None

    def shown():
        return {row[0] for row in other.rows() if len(row) > 1}

    def unreachable():
        """The foot says that a server does not answer. It is in the sidebar, which `see` leaves out."""
        return "Serveur injoignable" in other.said(sidebar=True)

    reason = "Hors ligne : cette action demande une connexion à older"
    uncounted = "Appels aux API dépréciées non lus."
    counting = "Lecture du compteur des appels aux API dépréciées…"

    with other.step("the network goes before the calls to the deprecated APIs are counted: the page says so (U3)"):
        page(other)
        other.gone(counting)
        try:
            counter.clear()
            other.click("Relire le cluster", role="push button")
            # The two at once: the cluster is read again, and its counter is not.
            other.wait_for("the counter is not waited for", lambda: (said := other.said())
                           and "Lu à " in said and says(said, counting), timeout=60)
            before = read_at(other)
            without_a_server()
        finally:
            counter.set()
        other.see(uncounted)
        # The network is what is missing, not an answer of the cluster.
        other.gone("Le cluster ne l'a pas donné", timeout=5)
        other.shot("offline, the calls that nobody counted")
        # The answer stays with its time, and the button says why it cannot be read again.
        another_minute()
        other.see(uncounted, "Drain des Nodes")
        assert read_at(other) == before, f"read at {before}, and offline at {read_at(other)}"
        button = other.find("Relire le cluster", role="push button")
        assert "disabled" in button.states and says(button.tip, reason), repr(button)
        other.key("r")
        other.see(reason)

    with other.step("the network is back: that page reads the cluster again by itself (L3)"):
        assert other.heading() == TITLE, f"the page {TITLE!r} is not open"
        before = read_at(other)
        relay.open()
        other.wait_for("the foot does not say that the app is connected", is_back, timeout=90)
        other.gone(uncounted, timeout=60)
        opened(other)
        assert read_at(other) != before, "the page has the answer from before"
        button = other.find("Relire le cluster", role="push button")
        assert "disabled" not in button.states, repr(button)

    with other.step("the network goes away under an open list: its rows stay, and the window says offline"):
        other.go("Pods")
        before = other.wait_for("no Pod in the list", shown)
        without_a_server()
        other.see(words, "watches périmées")
        other.wait_for("the foot does not say what is out of reach", unreachable)
        assert shown() == before, f"the rows changed: {before ^ shown()}"

    with other.step("offline, a namespace that is picked and a Pod that is opened do not say connected"):
        without_a_server()
        other.go("Pods")
        only_namespace(other, NS)
        other.wait_for("the Pods of the other namespaces stay",
                       lambda: (found := shown()) and f"kube-apiserver-{NODE}" not in found)
        assert is_offline(), "a namespace that is picked says that the app is connected"
        other.shot("offline, a namespace is picked")
        other.open_object("Pods", min(shown()))
        other.see(words)
        assert is_offline(), "a Pod that is opened says that the app is connected"
        other.shot("offline, a Pod is open")
        other.tab("YAML")
        again = other.wait_for("a YAML that nobody read has no button to ask again",
                               lambda: other.find("Réessayer", role="push button"), timeout=60)
        assert "disabled" in again.states and says(again.tip, reason), repr(again)
        # Nothing asks again by itself for what is read once.
        assert "Nouvelle tentative automatique" not in other.said(), "it promises a new try"
        other.shot("offline, a YAML that nobody read")
        other.go("Pods")
        every_namespace(other)

    with other.step("offline, the diagnostic report says it too"):
        without_a_server()
        other.go("Pods")
        other.click(menu(other, "Rapport de diagnostic…"))
        report = other.popup("Rapport de diagnostic", "[connection]", "state: offline")
        assert "state: connected" not in report.said(), "the report says that the app is connected"
        other.shot("offline, the diagnostic report")
        other.press("Fermer", within=report)

    with other.step("offline, a list that nobody has read says why it is empty, and not that it is loading"):
        without_a_server()
        # The first time that this window opens it.
        other.go("DaemonSets")
        other.see(re.compile(r"Lecture impossible \(\S+\), nouvel essai|Hors ligne : ce tableau se lit sur le cluster"),
                  timeout=60)
        other.gone("Chargement…", timeout=5)
        assert not shown(), shown()

    with other.step("the network is back: the window says so by itself, and the list comes"):
        without_a_server()
        other.go("DaemonSets")
        every_namespace(other)
        relay.open()
        # Nobody asks for it: the app tries again every 30 s at most.
        other.wait_for("the foot does not say that the app is connected", is_back, timeout=90)
        other.see(re.compile(r"live · \d\d:\d\d"), timeout=60)
        other.gone("Hors ligne")
        other.row("kube-proxy", timeout=60)
        # What was said of the watches that were lost goes with the cut: in the top bar, and in the foot.
        other.gone("watches périmées", timeout=60)
        other.wait_for("the foot still says that a server does not answer", lambda: not unreachable(), timeout=60)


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


def key_of_the_assistant(other, asked, settings):
    """The runner has no keyring. The key is none, its address is nobody's, and no question is sent as long as
    this window is there."""
    title, field, key = "Réglages de l'assistant", "Clé d'API", "witness-of-nobody"

    def open_settings():
        other.go("Pods")
        other.click(menu(other, "Réglages de l'assistant…"))
        return other.popup(title)

    def types_a_key():
        at = other.focused()
        return at is not None and at.role == "password text"

    with other.step("a key that cannot be saved: keep it until the app closes, replace it, forget it"):
        open_settings()
        other.fill("URL de base", "https://assistant.invalid/v1", role="entry")
        other.fill("Modèle", "witness-model", role="entry")
        other.fill(field, key, role="password text")
        other.press("Enregistrer")
        # A keyring that does not answer has 20 s.
        other.see(re.compile("n'offre aucun endroit sûr où enregistrer la clé|Le trousseau n'a pas donné accès"),
                  timeout=40)
        other.shot("a key that the system cannot save")
        other.press("Garder jusqu'à la fermeture")
        other.closed(title)
        # The button went away with the dialog: the page has the keys at once.
        other.key("slash")
        other.wait_for("the keys of the page do nothing", lambda: (at := other.focused()) and at.role in FIELDS)
        other.key("Escape")
        other.wait_for("the model is not saved", lambda: 'model = "witness-model"' in settings())
        for button in ("Remplacer", "Oublier"):
            open_settings()
            # Under the two buttons. The words beside them ("Gardée en mémoire…") have no element of their own.
            shown = other.popup(title, "Elle n'est écrite nulle part")
            other.shot(f"a key that is kept until the app closes, before {button}")
            tops = {name: other.find(name, role="push button", within=shown).box[1]
                    for name in ("Remplacer", "Oublier")}
            assert len(set(tops.values())) == 1, f"the two buttons are not on one line: {tops}"
            other.press(button)
            # Both buttons go away for the field of the key, which has the keys then.
            other.wait_for(f"after {button!r} the field of the key does not have the keys", types_a_key)
            other.press("Annuler", within=other.popup(title))
            other.closed(title)
        shown = open_settings()
        assert other.find(field, role="password text", within=shown), "the key is not forgotten"
        other.press("Annuler", within=shown)
        other.closed(title)
        assert key not in settings(), "the key is in a file"
        assert asked == [GITHUB], f"something was sent: {asked}"


# What the API server fails in the last window: two readings of the overview, and the Events of a Pod.
EVENTS = b"/api/v1/namespaces/%s/events" % NS.encode()
NOT_READ = dict.fromkeys((b"/api/v1/nodes", b"/api/v1/services", EVENTS), {
    "apiVersion": "v1", "kind": "Status", "status": "Failure", "reason": "InternalError",
    "message": "etcd is gone", "code": 500,
})
# What it says when the tunnel to the Nodes is down. A runtime has the same last words for an image without a shell.
NO_WAY = "error dialing backend: dial unix /run/tunnel.sock: connect: no such file or directory"


def not_read(other):
    """An API server that is there and fails: neither a right that misses nor the network."""
    with other.step("a reading that the API server fails: the overview names what it could not read (O3)"):
        other.go("Vue d'ensemble")
        services = re.compile(r"Lecture impossible \(services\), nouvel essai", re.I)
        # What fails is asked for again after a pause, 30 s at most.
        other.see("Nodes non lus (La surveillance des objets nodes a échoué)", services, timeout=90)
        other.shot("the overview without its Nodes and its Services")
        # The tree has the whole sentence when the page cuts it: then its "…" is at the end of its column.
        left, _, width, _ = other.find(re.compile(r"\d namespaces?$"), role="heading").box
        # The reason is its tooltip, which takes the place of its name.
        _, top, _, height = next(node.box for node in other.nodes()
                                 if node.role == "status bar" and services.search(f"{node.name} {node.text}"))
        end = other.colours(left + width - 24, top, 24, height)
        assert len(end) == 1, f"the sentence of the Services is cut: {len(end)} colours at the end of its column"

    with other.step("Problèmes and the report of a problem name what the API server failed too (I2, Y4)"):
        unread = "Impossible de lire les Nodes"
        other.go("Problèmes")
        other.see(unread, "Rien d'autre dans ce qui a pu être lu", timeout=60)
        not_well(other)
        assert "accès refusé" not in other.said(), "it says that a right misses"
        other.point(other.find(re.compile("^Nodes prêts"), role="push button"))
        other.see(f"Nodes prêts — {unread}")
        other.shot("Problèmes without the Nodes")
        late = "late a 1 réplica indisponible"
        other.click(re.compile(f"^{late}"), role="list item")
        other.wait_for("the problem is not open", lambda: other.find(late, role="heading"))
        other.key("shift+y")
        report = other.popup("Rapport d'incident", re.compile(rf"### Ce que l'app n'a pas vu\b[^#]*{unread}"))
        assert not says(report.said(), "rien ne manque"), report.said()
        other.shot("a report that names the Nodes")
        other.key("Escape")
        other.closed("Rapport d'incident")


def pod_not_reached(other, broken):
    """What the API server fails about one Pod: its Events, then the way to its Node."""
    def never():
        other.go("Pods")
        return other.wait_for("no Pod of `never` in the list", lambda: next(
            (row[0] for row in other.rows() if row[0].startswith("never-")), None), timeout=60)

    def without_a_way():
        """The same Pod, whose Node the API server does not reach."""
        name = never()
        broken[f"/api/v1/namespaces/{NS}/pods/{name}/exec".encode()] = NO_WAY
        return name

    def not_the_image(sentence):
        """The page has the words of the cluster, and blames neither the image nor the rights."""
        other.see(f"{sentence} (HTTP 500)", NO_WAY, timeout=60)
        wrong = re.search("Cette image n'a pas|Le cluster a refusé|Ce compte ne peut pas", other.said())
        assert not wrong, f"the page says {wrong[0]!r}"

    with other.step("the Events of a Pod that the API server fails: the tab says so, and Réessayer reads them"):
        other.open_object("Pods", never(), "Événements")
        other.see("Impossible de lire les Events (read.failed)", timeout=60)
        other.shot("the Events of a Pod that could not be read")
        broken.pop(EVENTS)
        other.click("Réessayer", role="push button")
        other.see("Scheduled", timeout=60)
        other.gone("Impossible de lire les Events")
        assert other.find("Réessayer", role="push button") is None, "it still offers to read them again"

    with other.step("a shell while the API server does not reach the Node: neither the image nor a refusal (T5)"):
        name = without_a_way()
        other.open_object("Pods", name)
        other.click("Shell", role="push button", whole=False)
        other.click("never", role="list item", within=other.popup(f"Shell {NS}/{name}"))
        protected = "Action protégée sur older"
        other.press("Ouvrir le shell", within=other.popup(protected, "Ouvrir un shell sh dans le conteneur never"))
        other.closed(protected)
        not_the_image("Le cluster n'a pas pu faire tourner le shell")
        other.shot("a shell without a way to the Node")
        other.click(re.compile(f"^Fermer {name}"), role="push button")
        other.gone(NO_WAY)

    with other.step("the files of that Pod: neither the image nor a refusal either (F5)"):
        other.open_object("Pods", without_a_way(), "Fichiers")
        not_the_image("Le cluster n'a pas pu lancer la commande")


def nothing_but_unread(other):
    """The last problem is gone, and the Nodes are still not read."""
    with other.step("nothing is wrong in what was read, and a reading fails: not all is well (O1, I2)"):
        partly = ("Rien ne requiert votre attention dans ce qui a pu être lu", "Impossible de lire les Nodes")
        other.go("Vue d'ensemble")
        # The Deployments are read every two minutes.
        other.see(*partly, timeout=200)
        not_well(other)
        other.shot("the overview, when only the Nodes are not read")
        other.go("Problèmes")
        other.see(*partly)
        not_well(other)


def play(window, cluster):
    try:
        before_an_upgrade(window, cluster)
    finally:
        # It is of the whole cluster: it goes even when a step failed.
        cluster.kubectl("delete", "validatingwebhookconfiguration", "kd-win-down", "--ignore-not-found")
    diagnostic_report(window, cluster)
    assistant(window)

    with contextlib.ExitStack() as held:
        config = None
        with window.step("a way to the cluster that says it is in 1.34"):
            config, relay, server = held.enter_context(older_cluster(cluster))
        if config is None:
            return
        server.lists.clear()
        server.warnings.clear()
        with without_github(window, "older", "open the app on the older cluster", config) as (other, asked, settings):
            first_page(other, server)
            older(other, asked, settings)
            offline(other, relay, server.counter)
        relay.open()
        # Before this window is there: a reading that fails later keeps the figures it had.
        server.broken.update(NOT_READ)
        two_days = datetime.datetime.now(datetime.UTC) - datetime.timedelta(days=2)
        old = two_days.strftime("%Y-%m-%dT%H:%M:%SZ")
        saved = f'[new_version]\non = true\nchecked = "{old}"\nlatest = "9.9.9"\n'
        with without_github(window, "newer", "open the app that already knows a newer version", config,
                            saved) as (other, asked, settings):
            told_before(other, asked, settings, old)
            not_read(other)
            # Its problem goes away during the next steps.
            cluster.kubectl("-n", NS, "delete", "deployment", "late", "--wait=false", check=False)
            key_of_the_assistant(other, asked, settings)
            pod_not_reached(other, server.broken)
            nothing_but_unread(other)
