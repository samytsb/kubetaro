"""What explains a failure: "Problèmes" (rules I1 to I8 of docs/behaviour.md), "Pourquoi" (R1 to R9, A5),
"Ce qui a changé" (J1 to J7), the incident report (Y1 to Y9), the events, and the overview (O1 to O6).

It reads the Pods that the fixtures of tests/kind/it.sh broke, and breaks a few of its own.
"""

import json
import pathlib
import re
import stat
import tempfile
import time

from cluster import BUSYBOX
from second import second_app
from window import Failed, clipboard, flat, put_clipboard, says

HERE, APP, GOLDEN, OTHER = "kd-win-understand", "kd-it-app", "kd-it-golden", "kd-it-other"
WITNESS = "kd-win-witness-understand"
STORE = "Kubernetes refuse le SecretStore source"
CHANGES, PROBLEMS, EVENTS, OVERVIEW = "Ce qui a changé", "Problèmes", "Événements", "Vue d'ensemble"
REPORT = "Rapport d'incident"
# What a period of the overview says to a screen reader, where the app counted.
COUNTED = r"^\d\d:\d\d : [\d ]+ hors Running$"

# `shop` runs, and the scenario changes it. `api` writes its password in its log, then fails, as in
# crates/shell/tests/kind/kind_incident.rs. No Node has the room that `too-big` asks for.
OBJECTS = f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: shop}}
spec:
  selector: {{matchLabels: {{app: shop}}}}
  template:
    metadata: {{labels: {{app: shop}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, "86400"]}}]
---
apiVersion: v1
kind: Secret
metadata: {{name: api}}
stringData: {{password: {WITNESS}}}
---
apiVersion: apps/v1
kind: Deployment
metadata: {{name: api}}
spec:
  selector: {{matchLabels: {{app: api}}}}
  template:
    metadata: {{labels: {{app: api}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: main
          image: "{BUSYBOX}"
          terminationMessagePolicy: FallbackToLogsOnError
          env: [{{name: PASSWORD, valueFrom: {{secretKeyRef: {{name: api, key: password}}}}}}]
          command:
            - sh
            - -c
            - |
              echo starting the shop
              echo "password=$PASSWORD"
              echo "cannot reach postgres://shop:$PASSWORD@db:5432/shop"
              exit 3
---
apiVersion: v1
kind: Pod
metadata: {{name: too-big}}
spec:
  terminationGracePeriodSeconds: 0
  containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, "86400"], resources: {{requests: {{cpu: "64"}}}}}}]
"""

UNTRACKED = "Cause non suivie dans le conteneur {} : voir le message du kubelet"
# The Pods of the fixtures, one for each family of failure: the words that filter the list to it, its
# name, the button that opens the cause (None: the Pod is its own cause), and what "Pourquoi" says.
FAILURES = [
    ("a store that is refused", APP, "api-s1", "Ouvrir le SecretStore", [
        "Le store est en erreur : ESO ne peut plus lire le provider", "SecretStore kd-it-app/source",
        "La synchro est en échec", "Clé absente", "lit la clé password via secretKeyRef", "Départ"]),
    ("a key that no ExternalSecret writes", APP, "api-s2", "Ouvrir l'ExternalSecret", [
        "est absente : l'ExternalSecret ne la mappe pas", "ExternalSecret kd-it-app/api-keys"]),
    ("an image that does not come", APP, "image-pull", None, [
        UNTRACKED.format("app"), "Pod kd-it-app/image-pull",
        # The kubelet goes from one to the other at each of its tries.
        re.compile("Conteneur app en (ErrImagePull|ImagePullBackOff)")]),
    ("an image that may not be pulled", APP, "never-pull", None, [
        UNTRACKED.format("app"), "Pod kd-it-app/never-pull"]),
    ("a crash loop", "back-off", "crash-loop-back-off", None, [
        UNTRACKED.format("web"), "Pod kd-it-golden/crash-loop-back-off", "restarting failed container=web"]),
    ("an init container that crashes", "back-off", "init-crash-loop-back-off", None, [
        UNTRACKED.format("migrate"), "Pod kd-it-golden/init-crash-loop-back-off"]),
    ("a container out of memory", "oom", "oom-killed", None, [
        "s'est arrêté (OOMKilled, code 137)", "Pod kd-it-golden/oom-killed"]),
    ("a Pod that was evicted", "evict", "evicted", None, ["Cause non suivie", "Pod kd-it-golden/evicted"]),
]


def crashes(name, times, more=""):
    """A Pod that fails `times` times, then runs: as any Pod between two crashes, and it stays there."""
    return f"""
apiVersion: v1
kind: Pod
metadata: {{name: {name}}}
spec:
  terminationGracePeriodSeconds: 0
  volumes: [{{name: kept, emptyDir: {{}}}}]
  containers:
    - name: main
      image: "{BUSYBOX}"
      command: [sh, -c, "echo x >> /kept/runs; [ $(wc -l < /kept/runs) -gt {times} ] && exec sleep 86400; exit 3"]
      volumeMounts: [{{name: kept, mountPath: /kept}}]
      {more}
---"""


def warnings(pod, messages):
    """Warnings about `pod`, all of the same second and written in this order."""
    about, now = pod["metadata"], time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    return json.dumps({"apiVersion": "v1", "kind": "List", "items": [{
        "apiVersion": "v1",
        "kind": "Event",
        "metadata": {"name": f"{about['name']}.{number}"},
        "involvedObject": {"apiVersion": "v1", "kind": "Pod", "name": about["name"],
                           "namespace": about["namespace"], "uid": about["uid"]},
        "type": "Warning",
        "reason": "Counted",
        "message": message,
        "count": 1,
        "firstTimestamp": now,
        "lastTimestamp": now,
    } for number, message in enumerate(messages)]})


# --- what the hand does, and what the page says ------------------------------------------------


def plain(text):
    """`text` without the spaces beside its punctuation: the bus may add some around a word in mono."""
    return re.sub(r" ?([(),.:/]) ?", r"\1", text)


def says_not(window, *texts):
    """None of `texts` is on the page as it is now."""
    said = window.said()
    found = [text for text in texts if says(said, text)]
    assert not found, f"the page says {found}: {said}"


def titled(window, title):
    """The page `title` is shown."""
    window.wait_for(f"the title is not {title!r}", lambda: window.heading() == title)


def opened(window, name):
    """`name` is a title of the page: a detail, under the title of its list, or a problem in the pane."""
    return window.wait_for(f"{name!r} is not open", lambda: window.find(name, role="heading"))


def becomes(window, state, name, role, whole=True):
    """Waits until the element is "selected", "pressed", "checked"…"""
    def look():
        node = window.find(name, role, whole)
        return node is not None and state in node.states
    window.wait_for(f"{name!r} is not {state}", look)


def on_tab(window, name):
    """The tab `name` is the one shown. Its name goes on with a count, or with "En échec"."""
    becomes(window, "selected", name, "page tab", whole=False)


def back(window):
    """Ctrl+[: the place before."""
    window.key("ctrl+bracketleft")


def has_copied(window, *texts):
    """Waits until the clipboard holds all of `texts`."""
    window.wait_for(f"the clipboard does not hold {texts}",
                    lambda: all(text in flat(clipboard()) for text in texts), timeout=8)


def filter_by(window, words):
    """Puts `words` in the filter of a list, in the place of the others."""
    window.click(re.compile("^Filtrer"), role="entry")
    window.key("ctrl+a", "BackSpace")
    if words:
        window.type(words)


def every_pod(window):
    """The list of the Pods, on its tab "Tous"."""
    window.go("Pods")
    window.tab("Tous")


def open_pod(window, words, name):
    """Opens a Pod from the list, which `words` filter. The list keeps them for the next one."""
    every_pod(window)
    field = window.find(re.compile("^Filtrer"), role="entry")
    if field is None or field.value != words:
        filter_by(window, words)
    window.click(window.row(name))
    opened(window, name)


def items(window, pattern):
    """The entries of a list that match: a problem, a change, an event."""
    return [node for node in window.nodes()
            if node.role == "list item" and node.shown() and re.search(pattern, plain(node.name))]


def problems(window):
    """The names of the problems listed. The latest events under them have a "·" after their object."""
    return [node.name for node in items(window, r"\d concernés?\b") if " · " not in node.name]


def problem(window, title, timeout=20):
    """Clicks the problem whose title begins so: the pane explains it."""
    begins = re.compile("^" + re.escape(title))
    window.click(begins, role="list item", timeout=timeout)
    opened(window, begins)


def change(window, pattern, timeout=45):
    """The change that matches."""
    found = window.wait_for(f"no change {pattern!r}", lambda: items(window, pattern), timeout)
    return found[0]


# --- the scenario --------------------------------------------------------------------------------


def play(window, cluster):
    home = tempfile.mkdtemp(prefix="kd-win-understand-")
    with window.step("what the scenario changes and breaks is there"):
        cluster.apply(OBJECTS, HERE)
        cluster.ready("deployment", "shop", HERE)
    listed(window)
    counted(window, cluster, home)
    # J2: a version is a change once the app saw the one before, which it did meanwhile.
    changed(window, cluster)
    report(window, cluster)
    whys(window)
    between_crashes(window, cluster)
    events(window)
    with window.step("the image is repaired"):
        cluster.kubectl("-n", HERE, "set", "image", "deployment/shop", f"main={BUSYBOX}")
        cluster.ready("deployment", "shop", HERE)
    overview(window, cluster)
    solved(window)
    away(window, cluster, home)
    cluster.kubectl("delete", "namespace", HERE, "--wait=false", check=False)


def listed(window):
    """The page "Problèmes"."""
    with window.step("the problems, the worst first, each group with its count (I1)"):
        window.go(PROBLEMS)

        def look():
            names = [node.name for node in window.nodes() if node.role in ("page tab", "list item")]
            counts = [int(found[1]) for title in ("Ouverts", "Critique", "À surveiller") for name in names
                      if (found := re.fullmatch(rf"{title} (\d+)", name))]
            return len(counts) == 3 and counts[0] == counts[1] + counts[2] == len(problems(window))

        window.wait_for("the counts of the tab, of the groups and of the rows differ", look, timeout=60)
        assert problems(window)[0].startswith(STORE), problems(window)[0]
        window.see("Tout le reste va bien", "Pods en exécution", "Secrets synchronisés")

    with window.step("what is watched: a Pod that no Node takes for now (I3)"):
        # Here less than 5 minutes after it was made: it goes to "À surveiller" then.
        window.go(PROBLEMS)
        window.tab("En observation")
        waiting = rf"^too-big ne peut pas être planifié.*{HERE}/"
        window.wait_for("too-big is not watched", lambda: items(window, waiting))
        window.key("1")
        on_tab(window, "Ouverts")
        assert not items(window, "^too-big "), "a Pod that waits is a problem already"

    with window.step("fold a group with the mouse, then with the keyboard (I1)"):
        window.go(PROBLEMS)

        def folded(yes):
            window.wait_for(f"the group is {'not ' if yes else ''}folded",
                            lambda: bool(items(window, "^" + STORE)) != yes)
            # The other group stays.
            assert items(window, "^pending-unscheduled "), "the other group is folded too"

        window.click(re.compile(r"^Critique \d+$"), role="list item")
        folded(True)
        window.key("Right")
        folded(False)
        # The focus goes back to the list, whose first stop is the header of this group.
        window.go(PROBLEMS)
        window.key("Home", "Return")
        folded(True)
        window.key("Return")
        folded(False)

    with window.step("filter the problems, and clear the filter with Escape (I1, V8)"):
        window.go(PROBLEMS)
        window.key("slash")
        window.type(OTHER)
        window.wait_for("the filter leaves another problem", lambda: [
            name.startswith("image-pull ne peut pas télécharger son image") and OTHER in name
            for name in problems(window)] == [True])
        window.wait_for("the tab does not count what stays", lambda: window.find("Ouverts 1", role="page tab"))
        window.key("ctrl+a")
        window.type("nowhere")
        window.see("Aucun résultat pour")
        window.key("Escape")
        window.wait_for("Escape does not clear the filter", lambda: len(problems(window)) > 5)

    with window.step("one cause for three objects, its chain copied, then the cause itself (I4, I5, R9)"):
        window.go(PROBLEMS)
        problem(window, STORE)
        window.see("Cause racine", "SecretStore kd-it-app/source", "Concernés", "3 objets")
        window.shot("the pane of a problem")
        window.click("Copier la chaîne", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        has_copied(window, "SecretStore", "kd-it-app/source")
        window.click("Ouvrir le SecretStore", role="push button", whole=False)
        opened(window, "source")
        back(window)
        titled(window, PROBLEMS)
        opened(window, STORE)

    with window.step("a problem of one Pod names the cause that its chain tags (I5)"):
        window.go(PROBLEMS)
        problem(window, "api-s2 ne peut pas démarrer : CreateContainerConfigError")
        window.see("Cause racine", "ExternalSecret kd-it-app/api-keys")
        window.click("Ouvrir l'ExternalSecret", role="push button", whole=False)
        opened(window, "api-keys")
        back(window)
        titled(window, PROBLEMS)

    with window.step("a problem whose cause does not exist opens its own object (I5)"):
        window.go(PROBLEMS)
        problem(window, "api-s3 ne peut pas démarrer")
        window.see("Cause racine", "Secret kd-it-app/missing-db")
        window.click("Ouvrir le Pod", role="push button", whole=False)
        opened(window, "api-s3")
        back(window)
        titled(window, PROBLEMS)

    with window.step("a problem with the keyboard: w, Escape, Return, and back (I5, I7)"):
        title = "crash-loop-back-off redémarre en boucle"

        def focused(yes):
            def look():
                pane = window.find("Problème")
                return pane is not None and ("focused" in pane.states) == yes
            window.wait_for(f"the pane has {'not ' if yes else ''}the focus", look)

        window.go(PROBLEMS)
        problem(window, title)
        window.see("Pod kd-it-golden/crash-loop-back-off", "restarting failed container=web")
        window.key("w")
        focused(True)
        window.key("Escape")
        focused(False)
        window.key("Return")
        opened(window, "crash-loop-back-off")
        back(window)
        titled(window, PROBLEMS)
        opened(window, title)

    with window.step("the problem of an evicted Pod says why: the words of the kubelet (I5)"):
        window.go(PROBLEMS)
        problem(window, "evicted a été évincé")
        window.see("Cause racine", "Pod kd-it-golden/evicted", "The node was low on resource: memory.")
        window.shot("the problem of an evicted Pod")

    with window.step("the numbers under the problems open their list (I1)"):
        for name, page in [("Pods en exécution", "Pods"), ("Secrets synchronisés", "External Secrets")]:
            window.go(PROBLEMS)
            window.click(name, role="push button", whole=False)
            titled(window, page)
            on_tab(window, "En échec")

    with window.step("a recent event opens its object on its events (I1)"):
        window.go(PROBLEMS)
        # "BackOff kd-win-understand/api-… · Back-off restarting failed container … ×3 2m"
        event = re.compile(r"^\w+ kd-[a-z-]+/([a-z0-9.-]+) · ")
        names = [event.search(node.name)[1] for node in window.nodes()
                 if node.role == "list item" and event.search(node.name)]
        assert 1 <= len(names) <= 6, names
        window.click(event, role="list item")
        # The list may have moved since it was read.
        window.wait_for(f"none of {names} is open", lambda: window.object() in names)
        on_tab(window, EVENTS)
        window.go(PROBLEMS)
        window.click("Tous les événements", role="push button")
        titled(window, EVENTS)


def counted(window, cluster, home):
    """The first of the two runs of an app that somebody closes: `away` is the second one."""
    with second_app(window, "first-run", "open an app that counts what happens (O5)",
                    cluster.kubeconfig, cluster.context, home=home) as other:
        with other.step("it counts two minutes, then somebody closes it (O5)"):
            other.go(OVERVIEW)
            # The minute under way may be one of the two: the other one is written.
            other.wait_for("no minute is counted", lambda: re.search(
                r"L'historique se remplit : [2-9] min enregistrées", other.said()), timeout=200)


def changed(window, cluster):
    """The page "Ce qui a changé", after two changes made here."""
    version = r"\bshop (passe à la version 2|a une nouvelle version) mêmes images Deployment"

    with window.step("a setting of a Deployment changes: its new version is listed (J1, J2)"):
        cluster.kubectl("-n", HERE, "set", "env", "deployment/shop", "MODE=second")
        cluster.ready("deployment", "shop", HERE)
        window.go(CHANGES)
        assert HERE in change(window, version).name
        window.see("Aujourd'hui", "Suivi depuis")
        window.shot("what changed")
        window.click(re.compile(version), role="list item")
        opened(window, "shop")
        titled(window, "Deployments")

    with window.step("the tabs and the periods of what changed (J1)"):
        window.go(CHANGES)
        window.key("2")
        on_tab(window, "Versions")
        change(window, version)
        # The Pods of the fixtures that failed are in the tab of the Pods only.
        assert not items(window, "est en échec"), "a failure is in the tab of the versions"
        window.tab("Pods")
        # Not one of a crash loop: the last crash of the fixtures is older than what the app followed.
        change(window, r"\bimage-pull-back-off est en échec")
        assert not items(window, version), "a version is in the tab of the Pods"
        window.key("3")
        on_tab(window, "Argo CD")
        # No Argo CD here. The app watches for a few minutes only: it does not say "rien n'a changé" (J4).
        window.see("Aucun changement vu pour le moment")
        window.key("1")
        becomes(window, "pressed", "24 h", "toggle button")
        window.key("p")
        becomes(window, "pressed", "7 jours", "toggle button")
        window.click("1 h", role="toggle button")
        becomes(window, "pressed", "1 h", "toggle button")
        change(window, version)
        window.click("24 h", role="toggle button")

    with window.step("an image that does not exist: the problem, and what changed just before (J5)"):
        cluster.kubectl("-n", HERE, "set", "image", "deployment/shop", "main=kd-win.invalid/shop:2.0")
        title = "shop ne peut pas télécharger son image"
        window.go(PROBLEMS)
        problem(window, title, timeout=60)
        window.see("Cause racine", f"Deployment {HERE}/shop")
        window.click("Ce qui a changé juste avant", role="push button")
        titled(window, CHANGES)
        window.see("Autour de shop en échec à", f"dans {HERE}.")
        # The cause stands with what it broke, and nothing of the other namespaces.
        change(window, r"\bshop .*image shop:2\.0,avant busybox:")
        change(window, r"\bshop:1 Pod en échec")
        says_not(window, GOLDEN)
        assert not window.find("Versions", role="page tab", whole=False), "the page around a failure has tabs"
        window.shot("what changed just before")
        back(window)
        titled(window, PROBLEMS)
        opened(window, title)
        window.click("Ce qui a changé juste avant", role="push button")
        window.click("Voir tout ce qui a changé", role="push button")
        on_tab(window, "Tout")
        window.gone("Autour de")


def report(window, cluster):
    """The incident report of `shop`, whose image does not come, then the one of `api`, which writes its password
    in its log."""
    downloads = pathlib.Path.home() / "Downloads"

    def part(name):
        """The box of a part of the report. The line beside it says what the part holds."""
        return window.find(f"{name} ", role="check box", whole=False)

    def size():
        """How long the text is, as the dialog says it."""
        found = re.search(r"([\d ]+) caractères · [\d ]+ lignes?", window.said())
        return int(found[1].replace(" ", "")) if found else 0

    def open_report(title):
        """Opens the report of a problem from the pane, with the keyboard."""
        window.go(PROBLEMS)
        problem(window, title)
        window.key("shift+y")
        window.popup(REPORT)

    def ask():
        """The report of `api`, once it has the log."""
        open_report("api redémarre en boucle")
        window.wait_for("the log is not read", lambda: part("Logs") and re.search(r"\d+ ligne", part("Logs").name))

    def copy():
        # What an earlier copy left must not pass for this one.
        put_clipboard("")
        window.click("Copier le rapport", role="push button")
        window.see("Copié dans le presse-papiers")
        has_copied(window, "Rapport de Kubetaro")
        return clipboard()

    # In the order of the alphabet: a report that puts them in it has the first one written on top.
    written = ["a first warning", "a second warning"]

    def warned(pod):
        """What the warnings of the Pod say in its tab, from the top."""
        open_pod(window, pod, pod)
        window.tab(EVENTS)
        window.see("Error: ErrImagePull", *written)
        nodes = window.nodes()
        # A mark, the reason, then the message.
        return [nodes[at + 2].name for at, node in enumerate(nodes)
                if node.role == "panel" and node.name == "Avertissement"]

    with window.step("a report has its warnings in the order of the Events of the Pod, the last one first (Y4)"):
        def waits():
            """The Pod of `shop` that has no image: the one of the version before runs."""
            pods = json.loads(cluster.kubectl("-n", HERE, "get", "pods", "-l", "app=shop", "-o", "json"))["items"]
            return next((pod for pod in pods if any(
                "waiting" in one["state"] for one in pod["status"].get("containerStatuses", []))), None)

        found = cluster.wait("no Pod of shop waits for its image", waits)
        cluster.kubectl("-n", HERE, "create", "-f", "-", text=warnings(found, written))
        pod = found["metadata"]["name"]
        # The kubelet goes on trying: the tab says the same before the report and after it, or this is another turn.
        for _ in range(5):
            before = warned(pod)
            open_report("shop ne peut pas télécharger son image")
            # "Court" cuts the sentence of a pull that fails, and has five warnings at the most.
            window.click("Complet", role="toggle button")
            becomes(window, "pressed", "Complet", "toggle button")
            window.wait_for("the warnings are not read",
                            lambda: part(EVENTS) and re.search(r"\d+ avertissement", part(EVENTS).name))
            text = copy()
            # The wheel, down to the end of the text: its warnings are under the first page of it.
            window.click("Texte du rapport", role="landmark", button=5, times=20)
            picture = window.shot("a report with several warnings")
            window.key("Escape")
            window.closed(REPORT)
            if warned(pod) == before:
                break
            # This turn proves nothing: nor does its picture.
            for end in ("png", "txt"):
                (window.out / f"{picture}.{end}").unlink()
        else:
            raise Failed(f"the warnings do not stay the same for the time of a report: {before}")
        lines = re.findall(r"(?m)^- .+$", text.split("### Événements")[1].split("\n### ")[0])
        told = [next((said for said in before if says(line, said)), line) for line in lines]
        assert told == list(dict.fromkeys(before)), f"the tab says {before}, the report {lines}"
        assert [said for said in told if said in written] == written[::-1], f"the first one written is first: {lines}"

    with window.step("the report of a crash, without the password that the log holds (Y4, Y7)"):
        ask()
        window.see("api redémarre en boucle",
                   "Le masquage n'est pas une garantie : relisez le texte avant de le coller.")
        window.wait_for("nothing is hidden", lambda: re.search(
            r"\d+ valeurs ressemblaient à des secrets : elles sont masquées", window.said()))
        parts = [node.name for node in window.nodes() if node.role == "check box" and "checked" in node.states]
        missing = [name for name in ("Résumé", "Pourquoi", "Ce qui a changé juste avant", "Événements", "Logs",
                                     "CPU et mémoire", "Ce que l'app n'a pas vu")
                   if not any(part.startswith(name) for part in parts)]
        assert not missing, f"{missing} not in {parts}"
        text = copy()
        assert WITNESS not in text, "the password is in the report"
        for wanted in ("## ", "En cours", "starting the shop", "password=[REDACTED", "db:5432/shop", HERE,
                       # The chain says how the container ended, as the pane does (Y4).
                       "s'est arrêté (`Error`, code `3`)"):
            assert wanted in text, f"{wanted!r} is not in the report: {text}"

    with window.step("save a report: a file for its owner only, with the text that is copied (Y9)"):
        # The dialog is still open, unless the step before failed.
        if not window.dialog(REPORT):
            ask()
        text = copy()
        window.click("Enregistrer en .md", role="push button")
        files = window.wait_for("no file", lambda: list(downloads.glob("incident-api-*.md")))
        window.see("Enregistré dans")
        saved = files[0].read_text()
        assert flat(saved) == flat(text), f"the file is not what was copied:\n{saved}"
        assert stat.S_IMODE(files[0].stat().st_mode) == 0o600, oct(files[0].stat().st_mode)
        window.press("Fermer", within=window.dialog(REPORT))
        window.closed(REPORT)

    with window.step("the parts, the length and the notes of a report (Y2, Y5, Y8)"):
        ask()
        whole = size()
        window.click(part("Événements"))
        window.wait_for("the text keeps the part", lambda: 0 < size() < whole)
        assert "checked" not in part("Événements").states, "the box of the part is still checked"
        window.click("Complet", role="toggle button")
        becomes(window, "pressed", "Complet", "toggle button")
        window.click("Vos notes")
        window.type("rolled back, team told")
        # Escape leaves the notes first.
        window.key("Escape")
        assert window.dialog(REPORT), "Escape closed the report from its notes"
        window.shot("a report in full with its notes, without its events")
        text = copy()
        assert "rolled back, team told" in text.split("starting the shop")[0], text
        assert "### Événements" not in text and "### Logs" in text, text
        window.key("Escape")
        window.closed(REPORT)


def whys(window):
    """The tab "Pourquoi" of an object that fails."""
    for family, words, name, button, said in FAILURES:
        with window.step(f"why: {family}"):
            open_pod(window, words, name)
            window.tab("Pourquoi")
            window.see("Cause racine", *said)
            found = window.find(re.compile("^Ouvrir (le |la |l')"), role="push button")
            if button:
                assert found and found.name.startswith(button), f"no button {button!r}: {found}"
            else:
                assert not found, f"the Pod is its own cause, and the page has {found}"

    with window.step("why: a Pod that no Node has the room for (A5)"):
        open_pod(window, "too-big", "too-big")
        window.tab("Pourquoi")
        window.see("too-big attend : aucun Node n'a la place", f"Pod {HERE}/too-big", "Place sur les Nodes",
                   "Pas assez de CPU libre", "L'app ne voit rien qui ajoute des Nodes")

    with window.step("why: a Secret that is not there, from the list with the keyboard (V4, V6)"):
        every_pod(window)
        filter_by(window, "api-s3")
        window.wait_for("the filter leaves another Pod",
                        lambda: [row[0] for row in window.rows()] == ["api-s3"])
        # Return gives the focus to the list.
        window.key("Return")
        window.key("j", "w")
        opened(window, "api-s3")
        on_tab(window, "Pourquoi")
        window.see("Le Secret est absent", "Secret kd-it-app/missing-db", "L'objet n'existe pas",
                   "lit la clé password via secretKeyRef", "Conteneur api en CreateContainerConfigError")
        assert not window.find(re.compile("^Ouvrir le Secret"), role="push button"), "a button opens what is not there"
        window.tab(OVERVIEW)
        # The chain is there now: the overview starts with the cause.
        window.click("Voir la chaîne", role="push button", whole=False)
        on_tab(window, "Pourquoi")
        window.click("Copier la chaîne", role="push button", whole=False)
        has_copied(window, "Le Secret est absent", "missing-db")

    with window.step("why: an ExternalSecret whose store is refused, then the store"):
        window.go("External Secrets")
        window.tab("Tous")
        window.click(window.row("db"))
        opened(window, "db")
        window.tab("Pourquoi")
        window.see("Le store est en erreur : ESO ne peut plus lire le provider", "Cause racine",
                   "SecretStore kd-it-app/source", "lit depuis le store")
        window.click("Ouvrir le SecretStore", role="push button", whole=False)
        opened(window, "source")


def between_crashes(window, cluster):
    """A container that runs again is not a Pod that is well."""
    def runs(name, crashed):
        return cluster.kubectl(
            "-n", HERE, "get", "pod", name, "-o", "jsonpath={.status.containerStatuses[0].restartCount} "
            "{.status.containerStatuses[0].state.running.startedAt}").startswith(f"{crashed} 2")

    def fails(name):
        """It runs, and its page says why it fails."""
        open_pod(window, name, name)
        window.tab("Pourquoi")
        window.see(f"Pod {HERE}/{name}", "Cause racine", "CrashLoopBackOff", "s'est arrêté (Error, code 3)")
        # The status and the count of its restarts are one text.
        window.wait_for("its status is not the one of the cluster", lambda: any(
            text.startswith("Running") for text in window.header()))

    # Around the steps: their pictures are those of Pods that are still there.
    try:
        with window.step("why: a Pod that runs between two crashes still fails"):
            cluster.apply(crashes("between", 1, 'readinessProbe: {exec: {command: ["false"]}, periodSeconds: 5}')
                          + crashes("ready-again", 2), HERE)
            cluster.wait("it does not run again", lambda: runs("between", 1))
            fails("between")

        with window.step("without a readiness probe it is ready between two crashes, and stays in Problèmes (I3)"):
            cluster.wait("it does not run again", lambda: runs("ready-again", 2))
            fails("ready-again")
            window.shot("a Pod that is ready between two crashes")
            window.go(PROBLEMS)
            problem(window, "ready-again redémarre en boucle")
    finally:
        cluster.kubectl("-n", HERE, "delete", "pod", "between", "ready-again", "--wait=false", check=False)

    nothing = re.compile(r"^0 / \d+$")

    def from_its_node():
        """The Pod `api-s1`, opened from the page of its Node while a text hides every Pod of their list."""
        every_pod(window)
        filter_by(window, "no-pod-has-this-name")
        # An empty list has a row too, which says that nothing matches: its count tells.
        window.wait_for("the list still has rows", lambda: window.find(nothing))
        window.open_object("Nodes", "kd-it-control-plane", OVERVIEW)
        window.see("Pods à regarder d'abord")
        window.shot("the Pods that fail on a Node")
        window.click(f"{APP}/api-s1", role="link")
        opened(window, "api-s1")

    with window.step("the page of a Node names the Pods that fail there, and opens one (D5)"):
        from_its_node()
        window.wait_for("its list hides it", lambda: not window.find(nothing))
        window.shot("a Pod opened from its Node")

    with window.step("Escape shows the list of that Pod, and its row is the current one (V4)"):
        if window.object() != "api-s1":
            from_its_node()
        window.key("Escape")
        window.wait_for("its page stays", lambda: not window.object())
        titled(window, "Pods")
        window.wait_for("it is not the current row", lambda: "selected" in window.row("api-s1").states)


def events(window):
    """The page of the events, and the tab of an object."""
    with window.step("the events of one Pod in the list of all, then the Pod (V8)"):
        window.go(EVENTS)
        filter_by(window, f"{APP} image-pull")
        window.wait_for("the list holds something else", lambda: window.rows() and all(
            APP in row and "pod/image-pull" in row for row in window.rows()))
        assert any("Warning" in row and "Failed" in row for row in window.rows()), window.rows()
        first = next(node for node in window.nodes() if node.role == "table cell" and node.shown())
        window.click(first.parent)
        opened(window, re.compile(r"^image-pull\."))
        window.click("Ouvrir l'objet concerné", role="push button", whole=False)
        opened(window, "image-pull")
        titled(window, "Pods")

    with window.step("the events of a Pod: the last three, then all of them (D4)"):
        open_pod(window, APP, "image-pull")
        window.tab(OVERVIEW)
        window.see("Derniers événements")
        everything = window.wait_for("no link to all the events",
                                     lambda: window.find(re.compile(r"^Tous \(\d+\)$"), role="push button"))
        # The first event of a Pod is older than the three that the overview shows.
        says_not(window, "Successfully assigned")
        window.click(everything)
        on_tab(window, EVENTS)
        window.see('Failed to pull image "kd-it.invalid', "Error: ErrImagePull", "Error: ImagePullBackOff")
        window.key("d")
        on_tab(window, OVERVIEW)
        window.key("e")
        on_tab(window, EVENTS)

    with window.step("the events of a Pod that are no warning are in its tab too (D4)"):
        # The page of the events has them: Scheduled, Pulling, BackOff.
        open_pod(window, APP, "image-pull")
        window.tab(EVENTS)
        window.see("Successfully assigned kd-it-app/image-pull", "Back-off pulling image")

    with window.step("the list of the Pods is whole again"):
        every_pod(window)
        filter_by(window, "")
        window.wait_for("the filter stays", lambda: len(window.rows()) > 10)


def overview(window, cluster):
    """The overview: its headline, its graphs, their table and each link."""
    failing = re.compile(r"^[\d ]+ Pods? en échec$")

    def leads_to(name, page, view=None, role="push button"):
        window.go(OVERVIEW)
        window.click(name, role=role)
        titled(window, page)
        if view:
            on_tab(window, view)

    with window.step("the overview names the first problem, and why (O1)"):
        window.go(OVERVIEW)
        window.see(STORE, "Le store est en erreur : ESO ne peut plus lire le provider")
        window.shot("the overview")
        window.click("Pourquoi ?", role="push button", whole=False)
        titled(window, PROBLEMS)
        opened(window, STORE)
        window.see("SecretStore kd-it-app/source", "Cause racine")

    with window.step("the overview opens the Pods that fail"):
        leads_to(failing, "Pods", "En échec")
        window.wait_for("the list has no Pod, or one that runs", lambda: window.rows() and not any(
            "Running" in row for row in window.rows()))

    with window.step("the periods of the overview, with the mouse and the keyboard (O1, O6)"):
        window.go(OVERVIEW)
        window.click("1 h", role="radio button")
        becomes(window, "checked", "1 h", "radio button")
        window.key("3")
        becomes(window, "checked", "7 j", "radio button")
        window.key("2")
        becomes(window, "checked", "24 h", "radio button")

    with window.step("an app that was never closed does not say that it was (O5)"):
        # It started a few minutes ago, for the first time: what is before is before its history.
        window.go(OVERVIEW)
        window.click("1 h", role="radio button")
        becomes(window, "checked", "1 h", "radio button")
        window.shot("the overview over an hour")
        try:
            says_not(window, "rien de compté")
        finally:
            window.key("2")

    with window.step("the graph as a table, opened and closed with t and Escape (O4, O6)"):
        window.go(OVERVIEW)
        assert not window.rows(), window.rows()
        window.key("t")
        # At least one period has a number that is not 0.
        window.wait_for("the table is empty", lambda: any(
            re.search("[1-9]", cell) for row in window.rows() for cell in row))
        window.see("Heure", "Redémarrages", "Warning Events", "Nodes non prêts ou isolés")
        window.shot("the graph as a table")
        window.key("Escape")
        window.wait_for("Escape does not close the table", lambda: not window.rows())

    with window.step("the table with the mouse, then the keys again (O6)"):
        window.go(OVERVIEW)
        window.click("En tableau", role="push button", whole=False)
        window.wait_for("no table", lambda: window.rows())
        window.click("Fermer le tableau", role="push button", whole=False)
        window.wait_for("the table stays", lambda: not window.rows())
        # The button that was clicked is gone from the page: the window must still get the keys.
        window.key("t")
        window.wait_for("the keys are lost once the table is closed with the mouse", lambda: window.rows(), timeout=6)
        window.key("t")
        window.wait_for("t does not close the table", lambda: not window.rows())

    with window.step("the legend marks a status, then opens its Pods (O4)"):
        crash = re.compile(r"^[\d ]+ CrashLoopBackOff$")
        window.go(OVERVIEW)
        window.click(crash, role="toggle button")
        becomes(window, "pressed", crash, "toggle button")
        window.shot("a status marked")
        window.click(crash, role="toggle button")
        titled(window, "Pods")
        on_tab(window, "En échec")

    for name, pattern, page, view in [
        ("the restarts", r"^[\d ]+ redémarrages?$", "Pods", "Redémarrés"),
        ("the warnings", r"^[\d ]+ Warning Events?$", EVENTS, None),
        ("the syncs", r"^[\d ]+ synchros? (réussies?|en échec)$", "External Secrets", "En échec"),
        ("the Nodes that are not available", r"^[\d ]+ Nodes? indisponibles?$", "Nodes", None),
        ("the Nodes that are ready", r"[\d ]+ Nodes? prêts? sur \d+$", "Nodes", None),
        # Without the time of their reading: on a live cluster none is late.
        ("the Services", r"^[\d ]+ Services?$", "Services", None),
        ("the volumes", r"^[\d ]+ volumes? liés?$", "PersistentVolumeClaims", None),
        ("all the problems", r"^Voir les [\d ]+ problèmes$", PROBLEMS, "Ouverts"),
    ]:
        with window.step(f"the overview opens {name}"):
            leads_to(re.compile(pattern), page, view)

    def open_second():
        """Opens the second problem of the overview: its title."""
        window.go(OVERVIEW)
        second = window.wait_for("no second problem", lambda: window.find(re.compile(r"^2\. "), role="push button"))
        window.click(second)
        titled(window, PROBLEMS)
        return second.name.removeprefix("2. ").split(", kd-")[0]

    with window.step("a problem of the overview opens in the pane (O1)"):
        opened(window, open_second())

    with window.step("a problem opened from the overview is in sight in the list (O1, I1)"):
        window.go(PROBLEMS)
        # The list is left on its last problem: it is longer than the window.
        window.key("End")
        title = plain(open_second())

        def under_the_filter():
            # The filter row stays over the top of the list, whatever its scroll.
            _, top, _, height = window.find(re.compile("^Filtrer"), role="entry").box
            return any(node.in_sight() and node.box[1] >= top + height
                       for node in items(window, "^" + re.escape(title)))
        window.wait_for(f"{title!r} is out of sight in the list", under_the_filter, timeout=6)

    with window.step("a namespace of the overview, marked, then its Pods alone (V3)"):
        bar, remove = re.compile(rf"^{OTHER}, "), f"Retirer le filtre Namespace {OTHER}"
        window.go(OVERVIEW)
        window.click(bar, role="push button")
        assert window.heading() == OVERVIEW, "the first click only marks"
        window.click(bar, role="push button")
        titled(window, "Pods")
        there = set(cluster.kubectl("-n", OTHER, "get", "pods", "-o", "jsonpath={.items[*].metadata.name}").split())
        try:
            window.tab("Tous")
            window.wait_for(f"the list is not {there}", lambda: {row[0] for row in window.rows()} == there)
        finally:
            # It holds for every list.
            window.click(remove, role="push button")
        window.wait_for("the namespace stays", lambda: len(window.rows()) > len(there))

    with window.step("the overview with the keyboard: the headline, and w (O6)"):
        for keys in (["Home", "Return"], ["w"]):
            window.go(OVERVIEW)
            window.key(*keys)
            titled(window, PROBLEMS)
            opened(window, STORE)

    with window.step("a moment of the graph, pinned with the keyboard, then released (O4, O5)"):
        def bar(pattern, but=None):
            """What the overview tells a screen reader about the mark of the keyboard, once it is not `but`."""
            return window.wait_for(f"nothing says {pattern!r}", lambda: next(
                (node.name for node in window.nodes() if node.role == "status bar" and node.name != but
                 and re.search(pattern, node.name)), None))

        window.go(OVERVIEW)
        # Over an hour a period is a minute: the app has seen a few of them.
        window.key("1")
        window.key("Home", "j")
        bar("^Pods hors Running$")
        # The mark comes on the period under way, which is now; the ones before are moments. The last of them may
        # be one that nobody counted (O5): the mark goes on to one that has a number.
        window.key("l", "h")
        said = None
        for _ in range(10):
            said = bar(rf"{COUNTED}|^Rien n'a été compté à \d\d:\d\d", but=said)
            if re.search(COUNTED, said):
                break
            window.key("h")
        bar(COUNTED)
        window.key("space")
        window.see("État à ", "Épinglé. Échap le relâche.")
        window.shot("a moment pinned")
        window.key("Escape")
        window.gone("Épinglé. Échap le relâche.")
        window.key("2")


def solved(window):
    with window.step("the problem that was repaired is solved today (I3, I5)"):
        window.go(PROBLEMS)
        window.tab("Résolus aujourd'hui")
        title = "shop ne peut pas télécharger son image"
        # It is solved a minute after its last Pod that failed is gone.
        found = window.wait_for("the problem is not solved", lambda: items(window, f"^{title}"), timeout=120)
        assert "résolu à" in found[0].name and "a duré" in found[0].name, found[0].name
        window.click(found[0])
        opened(window, title)
        window.see("Résolu · résolu à", f"Deployment {HERE}/shop")
        window.tab("Ouverts")
        window.wait_for("no open problem", lambda: problems(window))
        assert not items(window, f"^{title}"), "the problem is still open"


def away(window, cluster, home):
    """The app that `counted` closed, some ten minutes later."""
    with second_app(window, "second-run", "open the app that was closed (O5)",
                    cluster.kubeconfig, cluster.context, home=home) as other:
        with other.step("it says that nothing was counted, over the hole of its graph (O5)"):
            other.go(OVERVIEW)
            other.key("1")
            becomes(other, "checked", "1 h", "radio button")
            other.see("rien de compté", "1 Node indisponible")
            # The minute under way has no count yet: the Nodes are the ones of now, never 0 (O1).
            says_not(other, "0 Node indisponible")
            other.shot("the hole of an app that was closed")
            # The mark comes on the minute under way: three before it, the app was closed.
            other.key("Home", "j")
            other.key("l", "h", "h", "h")
            other.see("Rien n'a été compté à ", "app fermée, ou liste en cours de relecture")
            other.shot("a minute that nobody counted")
