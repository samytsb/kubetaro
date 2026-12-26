"""Pictures of the whole window, for somebody who checks the look (DESIGN.md).

Every page and every tab of a detail in the two modes, the popups of the dangerous actions, what opens
over a page, four more languages, a small window and a wide one.

The other scenarios check what the app does. Here a step checks that its picture shows what its title
says, that nothing on it is still being read, and at the end that no popup did anything to the
cluster (L8): each one is opened, then left with Escape.
"""

import contextlib
import json
import os
import pathlib
import re
import subprocess
import tempfile
import time
from unittest import mock

from cluster import BUSYBOX
from window import FIELDS, Failed, flat, open_app, run

NS = "kd-win-looks"
NODE = "kd-it-control-plane"
# Two Pods that cannot go away: the Node of the first has no kubelet (a fixture), and nobody removes
# the finalizer of the second.
LOST, HELD = "lost-with-its-node", "held-by-a-finalizer"

# The words of the app, in each language: a text of the page may break its lines anywhere. The lists
# hold the texts of the errors, which no page shows here.
LOCALES = pathlib.Path(__file__).resolve().parents[2] / "crates/catalog/locales"
WORDS = {
    language: {key: flat(text) for key, text in
               json.loads((LOCALES / f"{language}.json").read_text(encoding="utf-8")).items()
               if isinstance(text, str)}
    for language in ("fr", "en", "de", "es", "pt")
}
# What a page says while it waits for the cluster: a picture of that shows nothing.
READING = (
    "kinds.loading", "table.loading", "issues.loading", "overview.reading_pending", "rights.reading",
    "sizing.reading", "talk.reading", "upgrade.reading", "upgrade.reading_calls",
    "upgrade.reading_manifests", "compare.reading", "scans.reading", "clusters.reading", "yaml.loading",
    "rollout.reading", "why.read_loading", "kinds.summary.loading", "debug_shell.reading",
    "deletion.reading", "deletion.remove.reading",
)
LANGUAGES = {"fr": "Français", "en": "English", "de": "Deutsch", "es": "Español", "pt": "Português"}
# The ten pages somebody opens most, by the key of their title.
MOST_USED = (
    "overview.title", "issues.title", "changes.title", "kinds.label..nodes", "sizing.title", "nav.pods",
    "kinds.label.apps.deployments", "kinds.label..services", "kinds.label..secrets", "rights.title",
)
# The button of the mode says what its click does (O7): its name, then the mode the window has.
MODES = {"Passer en mode sombre": "light", "Passer en mode clair": "dark"}
# On the title bar of the window: nothing of the page is pointed at, and no tooltip shows.
AWAY = ("720", "10")

# The pages that have no entry in the sidebar, and what to type in the palette: a part of the name
# without an accent, since it does not find "Résultats" from "resultats".
FROM_PALETTE = {
    "Avant une mise à jour": "avant une mise",
    "Comparer": "comparer",
    "Tous mes clusters": "tous mes clusters",
    "Résultats des scans": "sultats des scans",
}

WEB = f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: web, labels: {{app: web}}}}
spec:
  replicas: 2
  selector: {{matchLabels: {{app: web}}}}
  template:
    metadata: {{labels: {{app: web, version: VERSION}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: main
          image: {BUSYBOX}
          command:
            - sh
            - -c
            - mkdir -p /www; hostname > /www/index.html; httpd -p 8080 -h /www;
              while :; do echo "level=info msg=served path=/health status=200"; sleep 2; done
          env: [{{name: RELEASE, value: VERSION}}]
          ports: [{{name: http, containerPort: 8080}}]
          resources: {{requests: {{cpu: 10m, memory: 16Mi}}, limits: {{memory: 32Mi}}}}
        - name: sidecar
          image: {BUSYBOX}
          command: [sh, -c, 'while :; do echo "nothing to do"; sleep 10; done']
"""

# One object of the usual kinds, so that their pages show a row and not an empty list.
OTHERS = f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: worker}}
spec:
  selector: {{matchLabels: {{app: worker}}}}
  template:
    metadata: {{labels: {{app: worker}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: main
          image: {BUSYBOX}
          command: [sleep, '86400']
          resources: {{requests: {{cpu: 10m, memory: 16Mi}}}}
---
apiVersion: apps/v1
kind: StatefulSet
metadata: {{name: stock}}
spec:
  serviceName: front
  selector: {{matchLabels: {{app: stock}}}}
  template:
    metadata: {{labels: {{app: stock}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: main
          image: {BUSYBOX}
          command: [sleep, '86400']
          volumeMounts: [{{name: data, mountPath: /data}}]
  volumeClaimTemplates:
    - metadata: {{name: data}}
      spec:
        accessModes: [ReadWriteOnce]
        resources: {{requests: {{storage: 64Mi}}}}
---
apiVersion: batch/v1
kind: Job
metadata: {{name: import}}
spec:
  template:
    spec:
      restartPolicy: Never
      containers: [{{name: main, image: "{BUSYBOX}", command: [echo, done]}}]
---
apiVersion: batch/v1
kind: CronJob
metadata: {{name: report}}
spec:
  schedule: "0 3 1 1 *"
  jobTemplate:
    spec:
      template:
        spec:
          restartPolicy: Never
          containers: [{{name: main, image: "{BUSYBOX}", command: [echo, done]}}]
---
apiVersion: batch/v1
kind: CronJob
metadata: {{name: paused}}
spec:
  schedule: "0 4 1 1 *"
  suspend: true
  jobTemplate:
    spec:
      template:
        spec:
          restartPolicy: Never
          containers: [{{name: main, image: "{BUSYBOX}", command: [echo, done]}}]
---
apiVersion: v1
kind: Service
metadata: {{name: front}}
spec:
  selector: {{app: web}}
  ports: [{{name: http, port: 80, targetPort: http}}]
---
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata: {{name: shop}}
spec:
  rules:
    - host: shop.example
      http: {{paths: [{{path: /, pathType: Prefix, backend: {{service: {{name: front, port: {{name: http}}}}}}}}]}}
---
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: {{name: web-from-worker}}
spec:
  podSelector: {{matchLabels: {{app: web}}}}
  ingress: [{{from: [{{podSelector: {{matchLabels: {{app: worker}}}}}}]}}]
---
apiVersion: autoscaling/v2
kind: HorizontalPodAutoscaler
metadata: {{name: worker}}
spec:
  scaleTargetRef: {{apiVersion: apps/v1, kind: Deployment, name: worker}}
  minReplicas: 1
  maxReplicas: 2
  metrics: [{{type: Resource, resource: {{name: cpu, target: {{type: Utilization, averageUtilization: 80}}}}}}]
---
apiVersion: policy/v1
kind: PodDisruptionBudget
metadata: {{name: web}}
spec:
  minAvailable: 1
  selector: {{matchLabels: {{app: web}}}}
---
apiVersion: v1
kind: ConfigMap
metadata: {{name: colours}}
data: {{sky: blue, grass: green}}
---
apiVersion: v1
kind: Secret
metadata: {{name: login}}
stringData: {{user: somebody, password: witness-of-the-looks}}
---
apiVersion: v1
kind: Pod
metadata: {{name: {LOST}}}
spec:
  nodeName: kd-it-ghost
  tolerations: [{{operator: Exists}}]
  containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, '86400']}}]
---
apiVersion: v1
kind: Pod
metadata: {{name: {HELD}, finalizers: [kd-win/hold]}}
spec:
  terminationGracePeriodSeconds: 0
  containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, '86400']}}]
"""

# What somebody pastes in "Créer depuis un YAML…". It is never created.
PASTED = f"""apiVersion: v1
kind: ConfigMap
metadata:
  name: pasted
  namespace: {NS}
data:
  from: the clipboard
---
apiVersion: v1
kind: Service
metadata:
  name: pasted
  namespace: {NS}
spec:
  selector:
    app: web
  ports:
    - port: 80
"""

# The popups that the menu of a row opens: what it is, the page, the row, the item of its menu, and
# what the popup says. "Identité" is in the recap of each one (L8).
FROM_A_ROW = (
    ("a restart", "Deployments", "web", "Redémarrer…", ("Redémarrer Deployment web", "Identité")),
    ("a drain", "Nodes", NODE, "Drainer…", (f"Drainer Node {NODE}", "Identité")),
    ("a cordon", "Nodes", NODE, "Cordonner…", (f"Cordonner Node {NODE}", "Identité")),
    ("a Job started now", "CronJobs", "report", "Déclencher…", ("Déclencher CronJob report", "Identité")),
    ("a CronJob suspended", "CronJobs", "report", "Suspendre…", ("Suspendre CronJob report", "Identité")),
    ("a CronJob resumed", "CronJobs", "paused", "Reprendre…", ("Reprendre CronJob paused", "Identité")),
    ("a resync", "External Secrets", "db", "Resynchroniser…", ("Resynchroniser ExternalSecret db", "Identité")),
    ("the delete of a Namespace", "Namespaces", NS, "Supprimer…", (f"Supprimer Namespace {NS}", "Identité")),
    ("a port-forward", "Services", "front", "Redirection de port…",
     ("Redirection de port sur kind-kd-it", "Port local")),
)
# The ones with a list of changes and with a red button: in the two modes.
IN_BOTH_MODES = (
    ("a rollback", "Deployments", "web", "Revenir en arrière…",
     ("Revenir en arrière : Deployment web", "Identité")),
    ("a delete", "Deployments", "web", "Supprimer…", ("Supprimer Deployment web", "Identité")),
)


# --- what a page has to be before its picture ------------------------------------------------


def title(page):
    """The page is `page`."""
    return lambda nodes: [node.name for node in nodes if node.role == "heading" and node.shown()][:1] == [page]


def named(name):
    """The detail of `name` is open. A name cut to its place is whole in the tooltip."""
    return lambda nodes: any(node.role == "heading" and name in (node.name, node.tip) for node in nodes)


def says(*texts):
    return lambda nodes: all(any(text in node.name or text in node.value for node in nodes) for text in texts)


def tab(name, *texts):
    """The tab `name` is the one shown, and it says `texts`."""
    return lambda nodes: says(*texts)(nodes) and any(
        node.role == "page tab" and node.name.startswith(name) and "selected" in node.states for node in nodes)


def settled(window, what, there, language="fr"):
    """The elements of the page, once `there` is true of them and nothing says that it is being read."""
    reading = [WORDS[language][key].split("{")[0].strip() for key in READING]

    def look():
        nodes = window.nodes()
        waits = any(word in node.name for node in nodes for word in reading)
        return nodes if there(nodes) and not waits else None

    return window.wait_for(f"{what!r} is not there, or the page still waits for the cluster", look)


# --- the pictures ----------------------------------------------------------------------------


def rest():
    """The mouse leaves the page: no row is lit, no tooltip stays."""
    run("xdotool", "mousemove", *AWAY)
    time.sleep(0.2)


def picture(window, name):
    """A picture alone. `shot` also reads the whole page, for half a second: here there are 100 of them."""
    window.pictures += 1
    stem = f"{window.pictures:03d}-{re.sub(r'[^a-z0-9]+', '-', name.lower()).strip('-')[:80]}"
    run("import", "-window", "root", str(window.out / f"{stem}.png"))


class Look:
    """The mode of the window (O7), and the pictures in both."""

    def __init__(self, window):
        self.window, self.mode = window, "light"

    @contextlib.contextmanager
    def both(self, what, there):
        """A step that ends with two pictures of `what`: in the mode the window has, then in the other.

        That one stays for the next step: one click for two pictures.
        """
        other = "dark" if self.mode == "light" else "light"
        with self.window.step(f"{what}, {other}"):
            yield
            nodes = settled(self.window, what, there)
            rest()
            picture(self.window, f"{what}, {self.mode}")
            self.turn(nodes)

    def turn(self, nodes):
        """The other mode, by the button of the top bar, one of `nodes`."""
        button = next((node for node in nodes if node.role == "push button" and node.name in MODES), None)
        if button is None:
            raise Failed("no button of the mode")
        wanted = next(name for name in MODES if name != button.name)
        x, y = button.centre()
        run("xdotool", "mousemove", "--sync", str(x), str(y), "click", "1", "sleep", "0.1", "mousemove", *AWAY)
        self.window.wait_for(f"the button does not say {wanted!r}",
                             lambda: self.window.find(wanted, role="push button"))
        self.mode = MODES[wanted]
        time.sleep(0.3)

    def be(self, mode):
        """The mode of the pictures that are only taken in one."""
        if self.mode != mode:
            self.turn(self.window.nodes())


# --- the ways to a page ----------------------------------------------------------------------


def entry(page):
    """An entry of the sidebar, whatever it counts."""
    return re.compile(rf"^{re.escape(page)}( \d+)*$")


def open_page(window, page, language="fr"):
    window.click(entry(page), role="link")
    return settled(window, page, title(page), language)


def detail(window, page, name):
    """The detail of `name`, from its row in `page` (from the palette without a page), if it is not open."""
    assert name, "the scenario has no Pod to open"
    if named(name)(window.nodes()):
        return
    if page:
        open_page(window, page)
        window.click(next(cell for cell in window.row(name).children if name in (cell.name, cell.tip)))
    else:
        window.palette(name)
    window.wait_for(f"the detail of {name!r} does not open", lambda: named(name)(window.nodes()))


def typing(window):
    """A field has the focus: the keys that follow are text, not shortcuts."""
    window.wait_for("no text field has the focus", lambda: any(
        node.role in FIELDS and "focused" in node.states for node in window.nodes()))


def paste(window, text):
    """A manifest is pasted, not typed. xclip stays behind to give the text: nothing waits for it."""
    subprocess.run(["xclip", "-selection", "clipboard"], input=text, text=True, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    window.key("ctrl+v")


def popup(window, *texts):
    """What opened says `texts`, and is ready for its picture."""
    settled(window, texts[0], says(*texts))
    rest()


# --- the popups ------------------------------------------------------------------------------


def from_a_row(window, popups, mode):
    for what, page, name, action, texts in popups:
        with window.step(f"the popup of {what}, {mode}"):
            open_page(window, page)
            window.click(f"Actions sur {name}", role="combo box")
            window.click(action)
            popup(window, *texts)
        window.key("Escape")


def popups_of_writes(window):
    """The popups that something comes before: a number, checked rows, a text."""
    with window.step("the popup of a scale"):
        open_page(window, "Deployments")
        window.click("Actions sur web", role="combo box")
        window.click("Mettre à l'échelle…")
        window.fill("Réplicas", "5", role="entry")
        rest()
        picture(window, "the dialog of the replicas")
        window.click("Continuer…", role="push button")
        popup(window, "Mettre à l'échelle Deployment web", "Identité")
    window.key("Escape")
    with window.step("the popup of a delete of two Deployments"):
        open_page(window, "Deployments")
        for name in ("web", "worker"):
            window.click(f"Sélectionner {name}", role="check box")
        popup(window, "Tout désélectionner")
        picture(window, "two rows are checked")
        window.click("Supprimer…", role="push button")
        popup(window, "Supprimer 2 Deployments")
    # The popup, then the checked rows.
    window.key("Escape", "Escape")
    with window.step("the editor opened from a row has the keys"):
        open_page(window, "ConfigMaps")
        window.click("Actions sur colours", role="combo box")
        window.click("Éditer")
        typing(window)
    with window.step("the popup of an edit"):
        # A click in the field: the step before says when the keys go elsewhere. The tab has the same name.
        window.click(window.wait_for("no editor", lambda: next(
            (node for node in window.nodes() if node.name == "YAML" and node.role in FIELDS), None)))
        # YAML takes its fields in any order: a new first line needs no place to be found in the text.
        window.key("ctrl+Home")
        window.type("immutable: true")
        window.key("Return")
        window.click("Vérifier…", role="push button")
        popup(window, "Modifier ConfigMap colours", "Identité")
    window.key("Escape")
    with window.step("a draft is only lost after a question"):
        window.click(entry("Vue d'ensemble"), role="link")
        popup(window, "Abandonner les modifications ?")
        picture(window, "the question before a draft is lost")
        window.click("Abandonner", role="push button")
        settled(window, "Vue d'ensemble", title("Vue d'ensemble"))
    with window.step("the popup of a creation from YAML"):
        window.click("Plus", role="combo box")
        window.click("Créer depuis un YAML…")
        typing(window)
        paste(window, PASTED)
        rest()
        picture(window, "the manifests to create")
        window.click("Vérifier…", role="push button")
        popup(window, "Créer 2 objets")
    with window.step("the manifests are only lost after a question"):
        # Back to the text, then out of it.
        window.key("Escape")
        window.gone("Créer 2 objets")
        window.key("Escape")
        popup(window, "Abandonner ce texte ?")
        picture(window, "the question before the manifests are lost")
        window.click("Abandonner", role="push button")
        window.gone("Manifestes à créer", "Abandonner ce texte ?")


def popups_of_pods(window, pod):
    with window.step("the popup of a shell"):
        detail(window, None, pod)
        window.click("Shell", role="push button", whole=False)
        popup(window, "Conteneur de debug…")
        picture(window, "the containers a shell can open in")
        # The first one is chosen already.
        window.key("Return")
        popup(window, "dans le conteneur main", "Identité")
    window.key("Escape")
    with window.step("the popup of a debug container"):
        detail(window, None, pod)
        window.click("Shell", role="push button", whole=False)
        window.click("Conteneur de debug…", role="push button", whole=False)
        popup(window, "Ajouter un conteneur de debug à côté de main", "Identité")
    window.key("Escape")
    with window.step("the popup of a delete, over the detail of a Pod"):
        detail(window, None, pod)
        window.click("Supprimer…", role="push button", whole=False)
        popup(window, f"Supprimer Pod {pod}", "Identité")
    window.key("Escape")
    # They have been leaving for more than two minutes by now (B2): the app offers a way out.
    for what, name, action, text in (
        ("a delete that is forced", LOST, "Forcer la suppression…", f"Forcer la suppression de Pod {LOST}"),
        ("a finalizer taken away", HELD, "Retirer ce finalizer…", f"Retirer un finalizer : Pod {HELD}"),
    ):
        with window.step(f"the popup of {what}"):
            detail(window, None, name)
            window.click("Pourquoi", role="page tab", whole=False)
            popup(window, action)
            picture(window, f"why {name} does not go away")
            window.click(action, role="push button")
            popup(window, text, "Identité")
        window.key("Escape")


def held(cluster, pod):
    """What the popups are about, as the cluster has it: all but the status and the number of each write."""
    objects = [
        ("deployment", "web", NS), ("deployment", "worker", NS), ("service", "front", NS),
        ("configmap", "colours", NS), ("cronjob", "report", NS), ("cronjob", "paused", NS),
        ("pod", pod, NS), ("pod", LOST, NS), ("pod", HELD, NS), ("namespace", NS, None), ("node", NODE, None),
        ("externalsecrets.external-secrets.io", "db", "kd-it-app"),
    ]
    found = {}
    for kind, name, namespace in objects:
        there = cluster.get(kind, name, namespace)
        if there is None:
            raise Failed(f"the cluster has no {kind} {name}")
        about = there["metadata"]
        found[f"{kind} {name}"] = (
            [about.get(field) for field in ("uid", "deletionTimestamp", "annotations", "finalizers")],
            {field: value for field, value in there.items() if field not in ("metadata", "status")},
        )
    # A Job started, a manifest created.
    found["the names"] = cluster.kubectl("-n", NS, "get", "jobs,configmaps,services", "-o", "name")
    return found


# --- what opens over a page ------------------------------------------------------------------


def overlays(window, label):
    """The palette, the sheet of the shortcuts, the picker and the assistant, over the overview."""
    with window.step(f"the palette finds an object, {label}"):
        window.key("g", "o")
        settled(window, "Vue d'ensemble", title("Vue d'ensemble"))
        window.key("ctrl+k")
        # The titles of its groups have no element of their own: these are an answer and the foot.
        popup(window, "Changer de contexte…", "Tous les raccourcis")
        picture(window, f"the palette, {label}")
        window.type("web")
        # The foot says so only when an object is one of the answers.
        popup(window, "voir dans la liste")
    window.key("Escape")
    with window.step(f"the shortcuts, {label}"):
        window.key("question")
        popup(window, "Raccourcis clavier")
    window.key("Escape")
    with window.step(f"the picker of the clusters, {label}"):
        window.key("ctrl+o")
        popup(window, "Ouvrir un cluster", "kind-kd-it")
    window.key("Escape")
    with window.step(f"the settings of the assistant, {label}"):
        window.key("ctrl+j")
        popup(window, "L'assistant est désactivé")
        picture(window, f"the panel of the assistant, {label}")
        # Its settings are only looked at: a key is never typed here.
        window.click("Configurer…", role="push button")
        popup(window, "Réglages de l'assistant", "Clé d'API")
    # The dialog, then the panel.
    window.key("Escape", "Escape")


# --- the languages ---------------------------------------------------------------------------


def speak(window, language):
    """The language, from its menu in the foot of the sidebar."""
    window.click(re.compile("^(Langue|Language|Sprache|Idioma)$"), role="combo box")
    window.click(LANGUAGES[language])
    issues = WORDS[language]["issues.title"]
    window.wait_for(f"the sidebar does not say {issues!r}", lambda: window.find(entry(issues), role="link"))


def pages_in(window, language):
    """The pages somebody opens most: the words are longer, or shorter, than the French ones."""
    spoken = False
    with window.step(f"the app speaks {LANGUAGES[language]}"):
        speak(window, language)
        rest()
        spoken = True
    # Without the language, ten pages would fail for this one reason.
    for key in MOST_USED if spoken else ():
        page = WORDS[language][key]
        with window.step(f"{page}, in {LANGUAGES[language]}"):
            open_page(window, page, language)
            rest()


# --- the sizes -------------------------------------------------------------------------------


def fits(window, nodes):
    """The last thing of the top bar never gives up its place: its button is whole in the window."""
    _, _, right, _ = window.frame()
    button = next((node for node in nodes if node.name in MODES), None)
    if button is None or button.box[0] + button.box[2] > right:
        raise Failed(f"the button of the mode is cut: {button}, the window ends at {right}")


def at_this_size(window, label, pod):
    # By the keys: a small window folds the sidebar, and its entries then have other names (O9).
    for page, letter in (("Vue d'ensemble", "o"), ("Problèmes", "i"), ("Ce qui a changé", "c"), ("Pods", "p")):
        with window.step(f"{page}, {label}"):
            window.key("g", letter)
            fits(window, settled(window, page, title(page)))
            rest()
    with window.step(f"a Pod, {label}"):
        detail(window, None, pod)
        fits(window, settled(window, pod, tab("Vue d'ensemble")))
        rest()
    with window.step(f"a Pod says what it asks for, {label}"):
        # M1: that is in the Pod, and needs no second reading of metrics-server. So it is there with the
        # first number, in an app that just started as well.
        nodes = settled(window, "the chart of the CPU", tab("Vue d'ensemble", "CPU : Utilisé"))
        assert says("Demandé : 10m")(nodes), "the chart of the CPU does not say the 10m the Pod asks for"
    with window.step(f"the popup of a delete, {label}"):
        detail(window, None, pod)
        window.key("ctrl+BackSpace")
        popup(window, f"Supprimer Pod {pod}", "Identité")
    window.key("Escape")
    overlays(window, label)


@contextlib.contextmanager
def wide(window):
    """The app once more, on a screen of its own: the one of run.sh is 1440 wide, and cannot grow.

    It has its own home too, since the app opens once in each. Its steps go in the report of `window`.
    """
    home = pathlib.Path(tempfile.mkdtemp())
    own = {f"XDG_{what}_HOME": str(home / what.lower()) for what in ("CONFIG", "DATA", "STATE", "CACHE")}
    program, *arguments = window.app.args
    arguments[arguments.index("--window-bounds") + 1] = "0,0,1920,930"
    quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    # The variables of this process, for as long as this lasts: xdotool and import read them as well.
    with mock.patch.dict(os.environ, {"DISPLAY": ":10", "HOME": str(home), **own}):
        started = [subprocess.Popen(["Xvfb", ":10", "-screen", "0", "1920x960x24", "-nolisten", "tcp"], **quiet)]
        try:
            window.wait_for("no second screen",
                            lambda: subprocess.run(["xdpyinfo"], check=False, **quiet).returncode == 0)
            started.append(subprocess.Popen(["openbox"], **quiet))
            second = open_app(program, window.out / "wide", *arguments)
            started.append(second.app)
            second.out, second.steps, second.pictures = window.out, window.steps, window.pictures
            try:
                second.see("Pods en échec", timeout=60)
                yield second
            finally:
                # The next picture of `window` must not take the name of one of these.
                window.pictures = second.pictures
        finally:
            for one in reversed(started):
                one.terminate()


# --- the scenario ----------------------------------------------------------------------------


def prepare(cluster):
    cluster.apply(f"{WEB.replace('VERSION', 'one')}---{OTHERS}", NS)
    # A rollback needs a version to go back to: the second one waits for the first to exist.
    cluster.wait("the first version of web", lambda: cluster.kubectl(
        "-n", NS, "get", "replicasets", "-l", "app=web", "-o", "name"))
    cluster.apply(WEB.replace("VERSION", "two"), NS)
    cluster.kubectl("-n", NS, "delete", "pod", LOST, HELD, "--wait=false", "--grace-period=1")


def sidebar(window):
    """The names of the pages of the sidebar, without what they count."""
    nodes = window.nodes()
    links = [node for node in nodes if node.role == "link"]
    # Around the first entry are its list, then the whole sidebar: a page may have links of its own.
    bar = links[0].parent.parent
    return [re.sub(r"( \d+)+$", "", link.name) for link in links if link.inside(bar)]


def play(window, cluster):
    look = Look(window)
    with window.step("the app opens on the overview"):
        window.see("Pods en échec", timeout=60)
    with window.step("the cluster gets the objects to look at"):
        prepare(cluster)

    # Before the lists: the palette puts the objects it knows over the pages.
    for page, words in FROM_PALETTE.items():
        with look.both(page, title(page)):
            window.palette(words)
    pages = []
    with window.step("the sidebar shows every page"):
        # The kinds of an operator are folded at the start.
        window.click("external-secrets.io", role="push button", whole=False)
        # The app has no word of its own for this kind: its entry has the name Kubernetes gives it.
        window.wait_for("no entry 'SecretStore'", lambda: window.find(entry("SecretStore"), role="link"))
        pages = sidebar(window)
        assert len(pages) > 45, pages
    for page in pages:
        with look.both(page, title(page)):
            window.click(entry(page), role="link")

    pod, before = "", {}
    with window.step("the Pods of the second version run"):
        cluster.ready("deployment", "web", NS)
        pod = cluster.kubectl("-n", NS, "get", "pods", "-l", "app=web,version=two", "-o", "name").split()[0]
        pod = pod.removeprefix("pod/")
        before = held(cluster, pod)
    # Before anything reads them: the arrows that pass over the tab only offer to do it, a click reads (F2).
    with look.both("a Pod, its files before they are read", tab("Fichiers", "Lire les fichiers")):
        detail(window, None, pod)
        window.click("Logs", role="page tab")
        window.key("Right")
    overview, events, yaml = ("Vue d'ensemble",), ("Événements",), ("YAML", "apiVersion")
    logs, files = ("Logs", "/health"), ("Fichiers", "Propriétaire", "etc")
    for kind, page, name, tabs in (
        ("a Pod", None, pod, (overview, events, logs, files, yaml)),
        ("a Pod that fails", None, "api-s2", (("Pourquoi",),)),
        ("a Deployment", "Deployments", "web", (overview, events, logs, yaml)),
        ("a Service", "Services", "front", (overview, ("Pourquoi",), events, yaml)),
        ("a Node", "Nodes", NODE, (overview, events, yaml)),
        ("a Secret", "Secrets", "login", (overview, events, yaml)),
    ):
        for shown, *texts in tabs:
            with look.both(f"{kind}, {shown}", tab(shown, *texts)):
                detail(window, page, name)
                window.click(shown, role="page tab", whole=False)

    with window.step("the light mode, for the popups"):
        look.be("light")
    from_a_row(window, FROM_A_ROW + IN_BOTH_MODES, "light")
    popups_of_writes(window)
    popups_of_pods(window, pod)
    overlays(window, "light")
    with window.step("the dark mode, for the popups"):
        look.be("dark")
    from_a_row(window, IN_BOTH_MODES, "dark")
    overlays(window, "dark")
    with window.step("the light mode again"):
        look.be("light")

    for language in ("en", "de", "es", "pt"):
        pages_in(window, language)
    with window.step("the app speaks French again"):
        speak(window, "fr")

    with window.step("the foot forgets a watch that is read again"):
        # L3: the foot says the state of the connection. A 410 is over as soon as the list was read again.
        window.wait_for("the foot still says 410 Gone", lambda: not says("410 Gone")(window.nodes()))

    left, top, right, bottom = window.frame()
    with window.step("the smallest window"):
        # The app asks for 1100 x 700 at least (WINDOW_MIN_WIDTH): the window manager may stop there.
        window.resize(1024, 700)
        now = window.frame()
        assert now[2] - now[0] < right - left, now
        rest()
    at_this_size(window, "small", pod)
    with window.step("the window at its first size"):
        window.resize(right - left, bottom - top)
        assert window.frame()[2] == right, window.frame()
        rest()
    with window.step("the app on a screen 1920 wide"):
        with wide(window) as second:
            at_this_size(second, "1920 x 930", pod)
    with window.step("no popup did anything to the cluster"):
        assert before, "what the cluster had before was not read"
        after = held(cluster, pod)
        changed = [what for what, was in before.items() if after[what] != was]
        assert not changed, changed
