"""More than one cluster: Compare (S1 to S10), the list of the contexts (P1 to P6) and the page
"Tous mes clusters" (Z1 to Z12).

The first window compares two namespaces of its cluster. A second one opens on a kubeconfig of the
scenario, with both clusters and four contexts that go wrong each in its way. What is compared is in
`kd-win-clusters-a` and `kd-win-clusters-b`; the second cluster has the first of the two only.
"""

import contextlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import time
import urllib.parse

from cluster import BUSYBOX, Cluster
from rights import starts, token
from second import Relay, second_app
from window import clipboard, flat, put_clipboard, says

LEFT, RIGHT = "kd-win-clusters-a", "kd-win-clusters-b"
ONE, TWO = "kind-kd-it", "kind-kd-it-two"
# The other contexts of the kubeconfig of the scenario.
NOWHERE, OLD_LOGIN, WRONG_AUTHORITY, READER = "nowhere", "old-login", "wrong-authority", "reader"
CONTEXTS = [ONE, TWO, NOWHERE, OLD_LOGIN, WRONG_AUTHORITY, READER]
COMPARE, ALL = "Comparer", "Tous mes clusters"
BROKEN = "broken ne peut pas télécharger son image"
APPROVAL = "Lancer le plugin d'authentification ?"
PICKER = "Ouvrir un cluster"
CHOICE = "Quels clusters mettre sur cette page ?"


# --- what is compared ---------------------------------------------------------------------------


def workload(name, replicas=0, cpu="10m", colour="blue", image=BUSYBOX):
    return f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: {name}}}
spec:
  replicas: {replicas}
  selector: {{matchLabels: {{app: {name}}}}}
  template:
    metadata: {{labels: {{app: {name}}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
      - name: main
        image: "{image}"
        command: [sleep, "86400"]
        env: [{{name: COLOUR, value: witness-{colour}}}]
        resources: {{requests: {{cpu: {cpu}}}}}
---"""


def settings(colour):
    return f"""
apiVersion: v1
kind: ConfigMap
metadata: {{name: settings}}
data: {{main: witness-{colour}}}
---"""


def door(word):
    return f"""
apiVersion: v1
kind: Secret
metadata: {{name: door}}
stringData: {{word: witness-{word}}}
---"""


ONLY_LEFT = """
apiVersion: v1
kind: ConfigMap
metadata: {name: only-left}
data: {main: here}
---"""


# --- the helpers ----------------------------------------------------------------------------------


def context(name):
    """The line of a context: its name, then its server. `kind-kd-it` is not `kind-kd-it-two`."""
    return re.compile(rf"^{re.escape(name)}(?!-)")


def an_object(name, kind):
    """The line of an object of Compare. The page has no space between the two words."""
    return re.compile(rf"^{re.escape(name)} ?{kind}")


def from_palette(window, page):
    window.key("ctrl+k")
    window.type(page)
    window.click(re.compile(rf"^{page}( |$)"), role="list item")
    window.wait_for(f"{page!r} does not open", lambda: window.heading() == page)


def choose_side(window, key, typed, option):
    """`1` is the left side of Compare, `2` the right one: its field has the keys as it opens."""
    window.key(key)
    window.type(typed)
    window.click(context(option), role="list item")


def sides(window, left, right):
    """Compare, with these two namespaces of the open cluster."""
    if window.heading() != COMPARE:
        from_palette(window, COMPARE)
    for key, name, side in [("1", left, "Côté gauche"), ("2", right, "Côté droit")]:
        if window.find(starts(f"{side}, {name}"), role="combo box") is None:
            choose_side(window, key, name, name)
    token(window, f"Côté gauche, {left}")
    token(window, f"Côté droit, {right}")
    window.see("Une différence n'est pas une erreur")


def unfold(window, line, sign):
    """The lines of an object. What was unfolded stays so: a second click would fold it."""
    if sign not in window.said():
        window.click(line, role="list item")
    window.see(sign)


def group(window, name, shown):
    """Shows or hides a group of differences: "Réplicas 1" is pressed while it shows."""
    def is_shown():
        button = window.wait_for(f"no group {name!r}", lambda: window.find(name, role="toggle button", whole=False))
        return "pressed" in button.states
    if is_shown() != shown:
        window.click(name, role="toggle button", whole=False)
    window.wait_for(f"the group {name!r} does not change", lambda: is_shown() == shown)


# --- compare two namespaces ------------------------------------------------------------------------


def compare_here(window, cluster):
    with window.step("compare two namespaces, from the list of the Namespaces"):
        window.go("Namespaces")
        window.row(RIGHT)
        window.click(COMPARE, role="push button")
        window.wait_for("the page does not open", lambda: window.heading() == COMPARE)
        choose_side(window, "1", LEFT, LEFT)
        token(window, f"Côté gauche, {LEFT}, {ONE}")
        window.see(f"Avec quoi comparer {LEFT} ?", "La page ne fait que lire.")
        window.click("Choisir", role="push button", whole=False)
        window.type(RIGHT)
        window.click(context(RIGHT), role="list item")
        token(window, f"Côté droit, {RIGHT}, {ONE}")
        # `api` and `settings` differ, `only-left` is alone, `same` and `door` are the same.
        window.see("2 objets diffèrent et 1 n'existe que d'un côté. 2 sont pareils.",
                   "Une différence n'est pas une erreur")
        for line in [an_object("api", "Deployment"), an_object("settings", "ConfigMap"),
                     an_object("only-left", "ConfigMap")]:
            window.wait_for(f"no line {line.pattern}", lambda line=line: window.find(line, role="list item"))
        alone = window.find(an_object("only-left", "ConfigMap"), role="list item")
        assert "présent" in alone.name and "absent" in alone.name, alone
        assert window.find(an_object("same", "Deployment"), role="list item") is None, "same is said to differ"

    with window.step("unfold an object: numbers are shown, what somebody typed is not"):
        sides(window, LEFT, RIGHT)
        unfold(window, an_object("api", "Deployment"), f"Ouvrir dans {RIGHT}")
        window.see("COLOUR", "valeur non affichée", "différente, non affichée", "10m", "20m", "3 lignes diffèrent")
        window.shot("compare, one object unfolded")
        # The words of the variables, of the ConfigMap and of the Secret stay out of the page (S6).
        assert "witness" not in window.said(), "the page shows a value"

    with window.step("the Secrets are compared by their name: their content is not read"):
        sides(window, LEFT, RIGHT)
        window.click(re.compile("^2 objets pareils"), role="list item")
        # One line for each kind: "Secrets door".
        window.wait_for("door is not among those that are the same", lambda: window.find(
            re.compile(r"^Secrets .*\bdoor\b"), role="list item"))
        window.see("leur contenu n'a pas été lu")
        window.click(re.compile("^2 objets pareils"), role="list item")

    with window.step("hide a group: what differs by it only is counted apart, and stays out of the copy"):
        sides(window, LEFT, RIGHT)
        try:
            group(window, "Configuration", shown=False)
            window.see("1 objet ne diffère que par ce qui est masqué")
            assert window.find(an_object("settings", "ConfigMap"), role="list item") is None, "settings stays"
            # The sentence at the top still counts everything (S4).
            window.see("2 objets diffèrent")
            put_clipboard("")
            window.key("y")
            window.see("Copié dans le presse-papiers")
            assert "Laissé hors de cette copie : Configuration." in flat(clipboard()), clipboard()
            window.shot("a group that is hidden")
        finally:
            # The choice is kept in the settings.
            group(window, "Configuration", shown=True)
        window.wait_for("settings does not come back", lambda: window.find(
            an_object("settings", "ConfigMap"), role="list item"))

    with window.step("copy the page in Markdown, without the values it does not show"):
        sides(window, LEFT, RIGHT)
        put_clipboard("")
        window.click("Copier en Markdown", role="push button")
        window.wait_for("the copy does not have every object", lambda: all(
            text in flat(clipboard()) for text in ("# Comparer", f"{LEFT} ({ONE}) à côté de {RIGHT} ({ONE})",
                                                   "api", "settings", "only-left", "20m")))
        copied = clipboard()
        assert "witness" not in copied and "Laissé hors de cette copie" not in copied, copied

    with window.step("open an object of the right side, and come back"):
        sides(window, LEFT, RIGHT)
        unfold(window, an_object("api", "Deployment"), f"Ouvrir dans {RIGHT}")
        window.click(f"Ouvrir dans {RIGHT}", role="push button")
        window.wait_for("the page of api does not open", lambda: window.object() == "api")
        window.see(RIGHT)
        window.gone("Une différence n'est pas une erreur")
        window.key("ctrl+bracketleft")
        window.wait_for("Compare does not come back", lambda: window.heading() == COMPARE)
        token(window, f"Côté gauche, {LEFT}")
        token(window, f"Côté droit, {RIGHT}")

    with window.step("choose the namespace of the other side: the two sides change places"):
        sides(window, LEFT, RIGHT)
        choose_side(window, "1", RIGHT, RIGHT)
        token(window, f"Côté gauche, {RIGHT}")
        token(window, f"Côté droit, {LEFT}")
        window.see("2 objets diffèrent et 1 n'existe que d'un côté. 2 sont pareils.")
        alone = window.find(an_object("only-left", "ConfigMap"), role="list item").name
        assert re.search(r"absent.*présent", alone), alone

    with window.step("read both sides again after a change of the cluster"):
        sides(window, LEFT, RIGHT)
        cluster.apply(settings("blue"), RIGHT)
        window.click("Relire les deux côtés", role="push button")
        window.see("1 objet diffère et 1 n'existe que d'un côté. 3 sont pareils.")
        assert window.find(an_object("settings", "ConfigMap"), role="list item") is None, "settings still differs"


# --- the kubeconfig of the scenario -------------------------------------------------------------------


def cluster_and_user(path, name):
    """The cluster and the user of a kubeconfig. They hold keys: they are never printed."""
    text = Cluster(str(path), name).kubectl("config", "view", "--raw", "--minify", "-o", "json")
    found = json.loads(text)
    return found["clusters"][0]["cluster"], found["users"][0]["user"]


def write_config(path, contexts):
    """`contexts`: for each name its cluster, its user and its namespace."""
    path.touch(mode=0o600)
    path.write_text(json.dumps({
        "apiVersion": "v1", "kind": "Config", "current-context": next(iter(contexts)),
        "clusters": [{"name": name, "cluster": of[0]} for name, of in contexts.items()],
        "users": [{"name": name, "user": of[1]} for name, of in contexts.items()],
        "contexts": [{"name": name, "context": {"cluster": name, "user": name, "namespace": of[2]}}
                     for name, of in contexts.items()],
    }))


def write_all(folder, private, marker):
    """Two clusters that answer; no server; a login that is too old; the authority of another
    cluster; a plugin, which writes a line in `marker` each time it runs. Gives the network of the first
    cluster, for its own context."""
    first, admin = cluster_and_user(private / "kd-it.kubeconfig", ONE)
    second, other_admin = cluster_and_user(private / "kd-it-two.kubeconfig", TWO)
    behind_plugin, plugin = cluster_and_user(private / "kd-it-exec.kubeconfig", ONE)
    plugin["exec"]["env"].append({"name": "KD_IT_EXEC_MARKER", "value": str(marker)})
    authority = second["certificate-authority-data"]
    server = urllib.parse.urlsplit(first["server"])
    relay = Relay(server.hostname, server.port)
    write_config(folder / "all.kubeconfig", {
        ONE: ({**first, "server": f"https://127.0.0.1:{relay.port}"}, admin, "default"),
        TWO: (second, other_admin, "default"),
        NOWHERE: ({**first, "server": "https://127.0.0.1:1"}, admin, "default"),
        OLD_LOGIN: (first, {"token": "kd-it-witness-old-token"}, "default"),
        WRONG_AUTHORITY: ({**first, "certificate-authority-data": authority}, admin, "default"),
        READER: (behind_plugin, plugin, "kd-it-app"),
    })
    write_config(folder / "more.kubeconfig", {
        "elsewhere": ({"server": "https://127.0.0.1:1"}, {"token": "kd-it-witness-elsewhere"}, "default"),
    })
    (folder / "broken.kubeconfig").write_text("contexts: [this is, not\n")
    (folder / "empty.kubeconfig").write_text("apiVersion: v1\nkind: Config\n")
    return relay


def fake_dialog(folder):
    """The runner has no file dialog: the app then asks `zenity`. This one gives the path that the
    scenario wrote, and nothing (somebody who cancels) when there is none."""
    programs = folder / "bin"
    programs.mkdir()
    program = programs / "zenity"
    program.write_text(f'#!/bin/sh\n[ -s "{folder}/picked" ] || exit 1\ncat "{folder}/picked"\n')
    program.chmod(0o755)
    return programs


# --- the list of the contexts ---------------------------------------------------------------------------


def listed(window):
    """The lines of the contexts in the list, in order."""
    return [node for node in window.nodes() if node.id.startswith("picker-row-") and node.role == "list item"]


def filter_contexts(window, text):
    window.click(re.compile("^Filtrer les contextes"), role="combo box")
    window.key("ctrl+a", "BackSpace")
    if text:
        window.type(text)


def forget(window, name):
    """Clicks "Oublier" on the line of the file `name`. The line is one choice of the list: what is in
    it has no element of its own, so the mouse goes to its right end, where the button is."""
    file = window.wait_for(f"no line for the file {name}", lambda: next(
        (node for node in window.nodes() if node.id.startswith("picker-file-") and name in node.name), None))
    assert "Oublier" in file.name, file
    window.click(file, side="right")


def open_now(window):
    """The context that is open, or "": the button at the top of the sidebar has its name."""
    button = window.find(re.compile(" cluster$"), role="combo box")
    return button.name.removesuffix(" cluster") if button else ""


def switch_to(window, name):
    if open_now(window) == name:
        return
    if window.find(PICKER, role="heading") is None:
        window.key("ctrl+o")
    window.wait_for("the list of the contexts does not open", lambda: window.find(PICKER, role="heading"))
    window.click(context(name), role="list item")
    window.wait_for(f"{name} does not open", lambda: open_now(window) == name, timeout=60)
    window.wait_for("the overview does not show", lambda: window.heading() == "Vue d'ensemble", timeout=60)


def contexts_list(many, folder, marker):
    with many.step("the first start: every context of the kubeconfig, and nothing is contacted"):
        many.see(PICKER, f"{len(CONTEXTS)} contextes dans", "Rien n'est contacté avant votre choix.")
        assert len(listed(many)) == len(CONTEXTS), listed(many)
        many.key("Escape")
        assert many.find(PICKER, role="heading"), "Escape leaves the list, and no cluster is open"
        assert not marker.exists(), "a plugin ran before any click"

    with many.step("filter the contexts"):
        filter_contexts(many, "two")
        many.wait_for("the filter does not keep one context", lambda: [
            bool(context(TWO).search(node.name)) for node in listed(many)] == [True])
        filter_contexts(many, "zzz")
        many.see("Aucun contexte trouvé pour « zzz »")
        filter_contexts(many, "")
        many.wait_for("the contexts do not come back", lambda: len(listed(many)) == len(CONTEXTS))

    def pick_file(name):
        (folder / "picked").write_text(f"{folder / name}\n" if name else "")
        many.click("Ouvrir un fichier kubeconfig…", role="push button", whole=False)

    with many.step("open another kubeconfig: one that cannot be read, one without a context, one already there"):
        for name, why in [("broken.kubeconfig", "est illisible"),
                          ("empty.kubeconfig", "ne contient aucun contexte"),
                          ("all.kubeconfig", "sont déjà listés")]:
            pick_file(name)
            many.see(f"{folder / name}", why)
        assert "Fichiers kubeconfig ouverts dans l'app" not in many.said(), "a refused file is kept"
        assert len(listed(many)) == len(CONTEXTS), listed(many)

    with many.step("open another kubeconfig: its context is in the list, then forget the file"):
        pick_file("")
        time.sleep(1)
        assert len(listed(many)) == len(CONTEXTS), "a dialog that was cancelled adds something"
        pick_file("more.kubeconfig")
        many.see("Fichiers kubeconfig ouverts dans l'app", "1 contexte", "7 contextes dans 2 fichiers kubeconfig")
        many.wait_for("its context is not in the list", lambda: any(
            context("elsewhere").search(node.name) for node in listed(many)))
        forget(many, "more.kubeconfig")
        many.gone("Fichiers kubeconfig ouverts dans l'app")
        many.wait_for("its context stays", lambda: len(listed(many)) == len(CONTEXTS))
        assert (folder / "more.kubeconfig").exists(), "the file is gone from the disk"

    with many.step("open a context from the list"):
        filter_contexts(many, "")
        many.click(context(ONE), role="list item")
        many.wait_for("the overview does not show", lambda: many.heading() == "Vue d'ensemble", timeout=60)
        many.wait_for("the sidebar does not name it", lambda: open_now(many) == ONE)
        many.see("Pods en échec", timeout=60)

    with many.step("open the list again, close it, then go to the other cluster at the keyboard"):
        switch_to(many, ONE)
        many.key("ctrl+o")
        many.see(PICKER, f"{ONE} est ouvert.")
        many.key("Escape")
        many.gone(PICKER)
        assert open_now(many) == ONE
        many.key("ctrl+o")
        many.see(PICKER)
        many.type("two")
        many.wait_for("the filter does not keep one context", lambda: len(listed(many)) == 1)
        many.key("Return")
        many.wait_for("the other cluster does not open", lambda: open_now(many) == TWO, timeout=60)
        many.go("Pods")
        # The Pods of this cluster, and none of the first one.
        many.wait_for("no Pod of the second cluster", lambda: any(
            row[0].startswith("broken-") for row in many.rows()), timeout=60)
        assert not any("kd-it-app" in row for row in many.rows()), many.rows()

    with many.step("go back to the first cluster from the button at the top of the sidebar"):
        switch_to(many, TWO)
        many.click(f"{TWO} cluster", role="combo box")
        many.see(PICKER)
        many.click(context(ONE), role="list item")
        many.wait_for("the first cluster does not open", lambda: open_now(many) == ONE, timeout=60)
        many.go("Pods")
        many.wait_for("no Pod of the first cluster", lambda: any(
            "kd-it-app" in row for row in many.rows()), timeout=60)


# --- all my clusters --------------------------------------------------------------------------------------


def line(window, name):
    """The line of a cluster of the page."""
    return window.wait_for(f"no line for {name}", lambda: window.find(context(name), role="list item"))


def line_says(window, name, *texts, timeout=60):
    for text in texts:
        window.wait_for(f"the line of {name} does not say {text!r}",
                        lambda text=text: says(line(window, name).said(), text), timeout)


def press_on_line(window, name, *labels):
    """The button of the line of a cluster: the first of `labels` that is there."""
    def look():
        buttons = [node for node in line(window, name).all() if node.role == "push button"]
        return next((node for label in labels for node in buttons if node.name == label), None)
    window.click(window.wait_for(f"the line of {name} has no button {labels}", look))


def all_clusters(window):
    """The page, with every context of the scenario on it, whatever the steps before did."""
    if window.heading() != ALL:
        window.key("g", "a")
    window.wait_for("the page does not open", lambda: window.heading() == ALL)
    if window.find(CHOICE, role="heading"):
        for name in CONTEXTS:
            if "selected" not in line(window, name).states:
                window.click(context(name), role="list item")
        window.click(re.compile(r"^Mettre \d+ clusters sur la page"), role="push button")
        window.wait_for("the page still asks which clusters", lambda: window.find(CHOICE, role="heading") is None)


def approval(window):
    """The question that comes before a plugin runs."""
    return window.popup(APPROVAL, "exec-plugin.sh va s'exécuter pour se connecter à reader", timeout=60)


def runs(marker):
    return len(marker.read_text().splitlines()) if marker.exists() else 0


@contextlib.contextmanager
def silent(cluster):
    """The second cluster is there and says nothing: its machine is stopped for a moment."""
    subprocess.run(["docker", "pause", "kd-it-two-control-plane"], check=True, capture_output=True)
    try:
        yield
    finally:
        subprocess.run(["docker", "unpause", "kd-it-two-control-plane"], check=True, capture_output=True)
        cluster.wait("it does not answer again",
                     lambda: cluster.kubectl("get", "--raw", "/readyz", check=False).strip() == "ok")


def every_cluster(many, two, marker):
    with many.step("put every context on the page: choosing reads nothing"):
        switch_to(many, ONE)
        many.key("ctrl+o")
        many.see(PICKER)
        many.click(re.compile(f"^{ALL}"), role="list item")
        many.wait_for("the page does not open", lambda: many.heading() == ALL)
        many.see(CHOICE, "Choisir ne contacte rien.",
                 f"{len(CONTEXTS)} contextes dans le kubeconfig")
        filter_contexts(many, "two")
        many.wait_for("the filter keeps the others", lambda: many.find(context(NOWHERE), role="list item") is None)
        assert many.find(context(TWO), role="list item"), "the filter loses the one it looks for"
        filter_contexts(many, "")
        many.wait_for("the others do not come back", lambda: many.find(context(NOWHERE), role="list item"))
        # The name of the button begins with the one of the field that is around it.
        many.click(re.compile("Tout cocher$"), role="push button")
        many.click(f"Mettre {len(CONTEXTS)} clusters sur la page", role="push button", whole=False)
        many.see("Rien n'est lu avant votre clic", "n'ont pas encore été lus")
        line_says(many, ONE, "ouvert", "En direct")
        for name in CONTEXTS[1:]:
            line_says(many, name, "Pas encore lu", timeout=5)
        assert runs(marker) == 0, "the plugin ran before any click"

    with many.step("read one cluster: its problems show, and the others are not read"):
        all_clusters(many)
        press_on_line(many, TWO, "Lire")
        line_says(many, TWO, "Lu à ", "1 critique", BROKEN, LEFT, "1 Node")
        line_says(many, NOWHERE, "Pas encore lu", timeout=5)
        assert open_now(many) == ONE, "reading a cluster opens it"

    with many.step("read them all, and refuse the plugin: it does not run, and the others are read"):
        all_clusters(many)
        many.click("Tout lire", role="push button", whole=False)
        shown = approval(many)
        many.shot("a plugin asks before it runs")
        many.press("Passer ce cluster", within=shown)
        many.closed(APPROVAL)
        line_says(many, TWO, "Lu à ", BROKEN)
        assert runs(marker) == 0, "the plugin ran, and nobody approved it"

    with many.step("each cluster that cannot be read says why"):
        all_clusters(many)
        line_says(many, NOWHERE, "Serveur https://127.0.0.1:1 injoignable", "Essayé à ", "Réessayer")
        line_says(many, OLD_LOGIN, "Le serveur refuse les identifiants", "(401)", "Réessayer")
        line_says(many, WRONG_AUTHORITY, "Connexion TLS impossible", "Réessayer")
        # They stop nothing else, and the sentence says what it leaves out (Z7, Z9).
        many.see("critiques sur 2 clusters", "n'ont pas pu être lus")
        names = [node.name for node in many.nodes() if node.role == "list item"]
        first = next(at for at, name in enumerate(names) if context(ONE).search(name))
        failed = next(at for at, name in enumerate(names) if context(NOWHERE).search(name))
        assert first < failed, "a cluster that failed comes before the one with the most problems"

    with many.step("approve the plugin: an account that may not list everything is read in part"):
        all_clusters(many)
        press_on_line(many, READER, "Réessayer", "Lire")
        shown = approval(many)
        # A plugin never runs on a key: Return does nothing here (L4).
        many.key("Return")
        assert many.dialog(APPROVAL) and runs(marker) == 0, "Return answers the question"
        many.press("Approuver et se connecter", within=shown)
        line_says(many, READER, "Lu à moitié.", "n'a pas le droit de lister", "Nodes non lus", "kd-it-app seulement")
        assert runs(marker) > 0, "the cluster is read, and its plugin did not run"
        many.see("a été lu à moitié")

    with many.step("a cluster that does not answer any more: its last reading stays, then try again"):
        all_clusters(many)
        with silent(two):
            press_on_line(many, TWO, "Relire", "Réessayer", "Lire")
            line_says(many, TWO, "Essayé à ", "Dernière lecture à ", "1 critique", timeout=150)
            # The rest of the page still answers.
            line_says(many, ONE, "En direct", timeout=5)
            many.shot("a cluster that does not answer any more")
        press_on_line(many, TWO, "Réessayer")
        line_says(many, TWO, "Lu à ", BROKEN, timeout=90)

    with many.step("open a problem of the other cluster: it opens on this problem"):
        all_clusters(many)
        hint = f"Ouvrir {TWO} sur ce problème"
        problem = many.wait_for("the problem has no line", lambda: next(
            (node for node in many.nodes() if node.role == "list item" and node.name.startswith(BROKEN)
             and hint in f"{node.name} {node.tip}"), None))
        many.click(problem)
        many.wait_for("its cluster does not open", lambda: open_now(many) == TWO, timeout=60)
        many.wait_for("its problems do not show", lambda: many.heading() == "Problèmes", timeout=60)
        many.see(BROKEN, f"{LEFT}/broken", timeout=60)
        assert "kd-it-app" not in many.said(), "a problem of the first cluster is there"

    with many.step("come back to the page: what was read is still there"):
        switch_to(many, TWO)
        all_clusters(many)
        line_says(many, TWO, "ouvert", "En direct", timeout=30)
        line_says(many, READER, "Lu à moitié.", timeout=5)
        assert not says(line(many, ONE).said(), "ouvert"), line(many, ONE)

    with many.step("take a cluster off the page"):
        all_clusters(many)
        many.click("Choisir les clusters", role="push button", whole=False)
        many.click(context(NOWHERE), role="list item")
        many.click(f"Mettre {len(CONTEXTS) - 1} clusters sur la page", role="push button", whole=False)
        line(many, OLD_LOGIN)
        many.wait_for("its line stays", lambda: many.find(context(NOWHERE), role="list item") is None)


# --- compare two clusters -----------------------------------------------------------------------------------


def compare_clusters(many, two, relay):
    answer = "1 objet diffère et 1 n'existe que d'un côté. 4 sont pareils."
    question = f"Lire {TWO} une fois ?"

    def ask_two():
        """Compare, `kd-win-clusters-a` at the left, and the question about the other cluster."""
        switch_to(many, ONE)
        if many.heading() != COMPARE:
            from_palette(many, COMPARE)
        if many.find(question, role="heading"):
            # The field of its namespace has the keys: the ones that choose a side would be typed in it.
            many.key("Escape")
            many.gone(question)
        if many.find(re.compile(rf"^Côté gauche, .*{LEFT}"), role="combo box") is None:
            choose_side(many, "1", LEFT, LEFT)
        if many.find(starts(f"Côté droit, {TWO}"), role="combo box"):
            # From another side: a step of its own chooses the one that was read already.
            choose_side(many, "2", RIGHT, RIGHT)
            token(many, f"Côté droit, {RIGHT}")
        choose_side(many, "2", TWO, TWO)
        many.see(question)

    def read_two():
        """What the other cluster answered is on the page, and it is not being read again."""
        read = re.compile(rf"^Côté droit, {TWO}, {LEFT} · lu à ")
        if many.find(read, role="combo box") is None or answer not in many.said():
            ask_two()
            many.click("Lire et comparer", role="push button", whole=False)
            many.see(answer, timeout=60)

    with many.step("compare with another cluster: the page asks before it reads it"):
        ask_two()
        many.see("Aucun programme ne sera lancé.", f"{ONE} reste ouvert à côté", "127.0.0.1")
        token(many, f"Côté droit, {TWO}, pas encore lu")
        namespace = many.find("Namespace", role="entry")
        assert namespace and namespace.value == LEFT, f"the page does not propose {LEFT}: {namespace}"
        many.key("Escape")
        many.gone(question)
        many.see(f"Avec quoi comparer {LEFT} ?")

    with many.step("read the other cluster once, and compare"):
        ask_two()
        many.click("Lire et comparer", role="push button", whole=False)
        many.see(answer, timeout=60)
        many.wait_for("the page does not say that the connection is closed", lambda: many.find(
            re.compile(rf"^Côté droit, {TWO}, {LEFT} · lu à .*, connexion fermée"), role="combo box"))
        token(many, f"Côté gauche, {ONE}, {LEFT} · le cluster ouvert")
        assert open_now(many) == ONE, "the other cluster is open"
        unfold(many, an_object("api", "Deployment"), f"{TWO} n'est pas ouvert")
        many.see("10m", "30m")
        alone = many.find(an_object("broken", "Deployment"), role="list item")
        assert alone and re.search(r"absent.*présent", alone.name), alone

    with many.step("stop the reading of the other cluster: the last answer stays, and the page has the keys"):
        read_two()
        with silent(two):
            many.key("r")
            many.wait_for("it does not read", lambda: many.find("Annuler", role="push button"), timeout=30)
            many.shot("the other cluster is being read")
            many.press("Annuler")
            many.wait_for("it still reads", lambda: many.find("Annuler", role="push button") is None)
            many.see(answer)
            # Down to the last line, which has what is the same on both sides, then unfold it.
            door_line = re.compile(r"^Secrets .*\bdoor\b")
            assert many.find(door_line, role="list item") is None, "the last line is unfolded already"
            many.key(*["j"] * 8, "Return")
            many.wait_for("the keys do nothing", lambda: many.find(door_line, role="list item"))
            many.shot("a reading that was stopped")
            many.key("Return")
            many.wait_for("the line does not fold", lambda: many.find(door_line, role="list item") is None)

    with many.step("choose the cluster that was read once more: the page asks for its namespace again"):
        read_two()
        choose_side(many, "2", TWO, TWO)
        # Another of its namespaces is one more "Lire et comparer" (S7).
        many.see(question)
        assert many.find("Namespace", role="entry"), "the page does not let its namespace be changed"
        many.key("Escape")
        many.gone(question)

    with many.step("a namespace that the other cluster does not have"):
        ask_two()
        many.fill("Namespace", "kd-win-not-there", role="entry")
        many.key("Return")
        many.see(f"{TWO} n'a pas de namespace kd-win-not-there.", timeout=60)
        many.wait_for("the name to correct does not have the keyboard",
                      lambda: (at := many.focused()) and at.name == "Namespace")
        assert many.find(an_object("api", "Deployment"), role="list item") is None, "something is compared"

    away = f"{ONE} n'est pas connecté : rien n'a été lu. Réessayez quand il le sera."

    def foot_says(text, timeout):
        many.wait_for(f"the foot does not say {text!r}", lambda: text in many.said(sidebar=True), timeout=timeout)

    def refused():
        """The other cluster was asked for while the open one has no network."""
        if many.heading() == COMPARE and away in many.said():
            return
        relay.open()
        foot_says("Connecté", 90)
        read_two()
        relay.cut()
        foot_says("Hors ligne", 90)
        many.see(answer)
        choose_side(many, "2", TWO, TWO)
        many.see(question)
        many.click("Lire et comparer", role="push button", whole=False)
        many.see(away)

    with many.step("without the network of the open cluster the other one is not read, and the page says why (S7)"):
        refused()
        # The sentence stays until the network is back, over what was compared.
        time.sleep(3)
        many.see(away, answer)

    with many.step("the network is back: the sentence goes, and only a click reads the other cluster (S7)"):
        refused()
        relay.open()
        foot_says("Connecté", 90)
        many.gone(away, timeout=60)
        many.see(answer)


def play(window, cluster):
    private = pathlib.Path(cluster.kubeconfig).parent
    two = Cluster(str(private / "kd-it-two.kubeconfig"), TWO)

    with window.step("prepare the two clusters"):
        same = workload("same") + ONLY_LEFT
        cluster.apply(workload("api") + settings("blue") + door("left") + same, LEFT)
        cluster.apply(workload("api", 1, "20m", "green") + settings("green") + door("right") + workload("same"), RIGHT)
        cluster.ready("deployment", "api", RIGHT)
        two.apply(workload("api", 0, "30m") + settings("blue") + door("two") + same, LEFT)
        two.apply(workload("broken", 1, image="kd-it.invalid/none:1"), LEFT)
        two.wait("the image of broken is not refused", lambda: re.search(
            "ErrImagePull|ImagePullBackOff", two.kubectl("-n", LEFT, "get", "pods")))
    compare_here(window, cluster)

    folder = pathlib.Path(tempfile.mkdtemp(prefix="kd-win-clusters-"))
    marker = folder / "plugin-runs"
    relay = None
    try:
        relay = write_all(folder, private, marker)
        path = f"{fake_dialog(folder)}:{os.environ['PATH']}"
        with second_app(window, "clusters", "open the app on a kubeconfig with six contexts",
                        folder / "all.kubeconfig", says="Non connecté", more={"PATH": path}) as many:
            contexts_list(many, folder, marker)
            every_cluster(many, two, marker)
            compare_clusters(many, two, relay)
    finally:
        if relay:
            relay.cut()
        # It holds the keys of the two clusters.
        shutil.rmtree(folder, ignore_errors=True)
