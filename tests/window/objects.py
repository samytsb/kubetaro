"""What changes an object: its popup, what the popup says, and what the cluster became.

Everything happens in `kd-win-objects`, but for the only Node, cordoned then uncordoned (never
drained), and for one ClusterRole of the scenario. `groups.py` takes its helpers here.
"""

import contextlib
import json
import os
import pathlib
import re
import socket
import subprocess
import tempfile
import threading
import time
from datetime import UTC, datetime

from cluster import BUSYBOX
from window import FIELDS, Atspi, Failed, GLib, clipboard, flat, open_app, run

NAMESPACE = "kd-win-objects"
NODE = "kd-it-control-plane"
HOLD = "kd-win.test/hold"
SPOKEN = "witness-opens-the-door"
# The button of an action ignores the mouse for 500 ms after its popup, or its page, opened (L8, D1).
GUARD = 0.7
# The title of the popup of every action on one object (L8).
PROTECTED = re.compile("^Action protégée sur kind-kd-it$")


# --- the helpers ----------------------------------------------------------------------------


def words(node):
    """Everything an element says, its tooltips too."""
    return flat(" ".join(text for part in node.all()
                         for text in (part.name, part.value, part.tip, own_words(part)) if text))


def own_words(node):
    """The words of a paragraph, asked for again: with a tooltip, the bus names it by its tooltip only."""
    if node.role == "paragraph":
        with contextlib.suppress(GLib.Error):
            held = node.item.get_text_iface()
            return Atspi.Text.get_text(held, 0, -1) or "" if held is not None else ""
    return ""


def dialog(window, title):
    """The dialog named `title`, or None: its title is a heading right inside it."""
    heading = window.find(title, role="heading")
    return heading.parent if heading else None


def popup(window, *facts, title=PROTECTED):
    """The dialog `title`, once it says each of `facts` and its button answers."""
    def look():
        shown = dialog(window, title)
        return shown if shown and all(fact in words(shown) for fact in facts) else None
    shown = window.wait_for(f"no popup that says {facts}", look)
    time.sleep(GUARD)
    return shown


def press(window, shown, label):
    """A button of a dialog: the page under it may have one of the same name."""
    window.click(label, role="push button", within=shown)


def closed(window, title=PROTECTED):
    window.wait_for("the popup stays open", lambda: dialog(window, title) is None)


def cancel(window, shown, title=PROTECTED):
    press(window, shown, "Annuler")
    closed(window, title)


def free(window):
    """A step that failed may have left a dialog or an editor over the page: they go first."""
    if not (window.steps and window.steps[-1][1]):
        return
    for _ in range(3):
        found = [window.find(label, role="push button") for label in ("Abandonner", "Annuler", "Fermer")]
        found = [button for button in found if button]
        if not found:
            return
        window.click(found[0])


def open_object(window, page, name):
    """The page of an object, from its row in the list (V4)."""
    free(window)
    window.go(page)
    window.click(window.row(name))
    window.wait_for(f"the page of {name} does not open", lambda: window.find(name, role="heading"))
    time.sleep(GUARD)


def back_to_list(window, name):
    """Escape closes the page of `name`; its row stays the current one, with the keys (V4)."""
    window.key("Escape")
    window.wait_for(f"the page of {name} stays", lambda: window.find(name, role="heading") is None)
    assert "selected" in window.row(name).states, f"{name} is not the current row"


def act(window, label):
    """An action of the line of a page. Its name goes on with its key: "Éditer ⌘E"."""
    window.click(label, role="push button", whole=False)


def menu_items(window):
    """The items of the open menu of a row (V9), in order."""
    window.wait_for("no menu of a row", lambda: any(node.id == "row-menu" for node in window.nodes()))
    return [node.name for node in window.nodes() if node.id.startswith("row-menu-item-")]


def no_menu(window):
    window.wait_for("the menu stays open", lambda: all(node.id != "row-menu" for node in window.nodes()))


def listed(window, name):
    """The list has a live row `name`: the row of an object that is gone stays a while, without a box (V10)."""
    return window.find(f"Sélectionner {name}", role="check box") is not None


def only_namespace(window, namespace):
    """Every list shows this namespace only: the choice stays from one page to the next."""
    window.go("Namespaces")
    window.row(namespace)
    window.go("ConfigMaps")
    # The first line is "Tous les namespaces": what another scenario picked goes. Then the search.
    window.key("ctrl+shift+n", "space")
    window.type(namespace)
    window.key("space", "Escape")
    window.wait_for(f"the lists do not keep to {namespace}",
                    lambda: window.find(re.compile(f"^Namespace {namespace}"), role="combo box"))
    # With one namespace the list has no column for it, but each namespace has this ConfigMap.
    window.wait_for("the rows of other namespaces stay", lambda: [
        row[0] for row in window.rows() if row].count("kube-root-ca.crt") == 1)


def field(window, name):
    """The text field `name`. The tab "YAML" has the name of its field: the role tells them apart."""
    return window.wait_for(f"no field {name!r}", lambda: next(
        (node for node in window.nodes() if node.name == name and node.role in FIELDS), None))


def no_editor(window):
    window.wait_for("the editor stays open", lambda: not any(
        node.name == "YAML" and node.role in FIELDS for node in window.nodes()))


def paste(window, name, text):
    """Puts `text` in a field, as somebody who copied it elsewhere."""
    # xclip stays to serve the text: with a pipe on its output, `run` would wait for it for ever.
    subprocess.run(["xclip", "-selection", "clipboard", "-i"], input=text, text=True, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    window.click(field(window, name))
    window.key("ctrl+a", "ctrl+v")
    last = text.strip().splitlines()[-1].strip()
    window.wait_for("the text is not in the field", lambda: last in field(window, name).value)


def edit_line(window, old, new):
    """Writes `new` for `old` in the YAML, at the keyboard: down to its line, then the line again."""
    node = field(window, "YAML")
    window.click(node)
    # `value` is on one line: the lines are asked for again.
    lines = Atspi.Text.get_text(node.item.get_text_iface(), 0, -1).split("\n")
    at = next((at for at, line in enumerate(lines) if old in line), None)
    if at is None:
        raise Failed(f"no line {old!r} in the YAML: {lines}")
    window.key("ctrl+Home")
    if at:
        run("xdotool", "key", "--clearmodifiers", "--delay", "40", *["Down"] * at)
    window.key("Home", "shift+End")
    window.type(lines[at].replace(old, new))
    window.wait_for(f"the YAML does not say {new!r}", lambda: new in field(window, "YAML").value)


def dimmed(window, label):
    """Why the action `label` of a page is dimmed: its tooltip, or "" while it is not dimmed.

    Any role: a line too short for all its actions puts some in the menu of its "⋯" (D1).
    """
    button = next((node for node in window.nodes()
                   if node.name.startswith(label) and "disabled" in node.states and node.shown()), None)
    if button is None:
        return ""
    return flat(f"{button.tip} {button.parent.tip}") or "dimmed, without a reason"


# --- what the scenario needs ------------------------------------------------------------------


def config_map(name, more="", colour="blue"):
    return f"""
apiVersion: v1
kind: ConfigMap
metadata: {{name: {name}, namespace: {NAMESPACE}}}
{more}
data:
  main: {colour}
  other: ours
---"""


def deployment(name, version="one", replicas=1):
    """One Pod that sleeps and stops at once; `version` changes its template, and nothing else."""
    return f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: {name}, namespace: {NAMESPACE}}}
spec:
  replicas: {replicas}
  selector: {{matchLabels: {{app: {name}}}}}
  template:
    metadata: {{labels: {{app: {name}}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
      - name: main
        image: {BUSYBOX}
        command: [sleep, "86400"]
        env: [{{name: VERSION, value: {version}}}]
---"""


OTHERS = f"""
apiVersion: v1
kind: Secret
metadata: {{name: door}}
stringData: {{who: porter, word: {SPOKEN}}}
---
apiVersion: v1
kind: Pod
metadata: {{name: stuck, finalizers: [{HOLD}]}}
spec:
  terminationGracePeriodSeconds: 1
  containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, "86400"]}}]
---
apiVersion: batch/v1
kind: CronJob
metadata: {{name: nightly}}
spec:
  schedule: "0 3 1 1 *"
  jobTemplate:
    spec:
      template:
        spec:
          restartPolicy: Never
          containers: [{{name: main, image: "{BUSYBOX}", command: ["true"]}}]
---
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRole
metadata: {{name: "kd-win:odd"}}
rules: []
"""


def prepare(window, cluster):
    maps = [config_map(name) for name in ("old-one", "old-two", "colours", "shared", "draft")]
    maps.append(config_map("frozen", "immutable: true"))
    first = [deployment("web"), deployment("api"), deployment("held", replicas=0)]
    cluster.apply("".join(maps + first) + OTHERS, NAMESPACE)
    for name in ("web", "api", "held"):
        cluster.ready("deployment", name, NAMESPACE)
    # A second version of two of them; the one of `held` is then paused.
    cluster.apply(deployment("api", "two") + deployment("held", "two", 0), NAMESPACE)
    for name in ("api", "held"):
        cluster.ready("deployment", name, NAMESPACE)
    cluster.kubectl("-n", NAMESPACE, "rollout", "pause", "deployment/held")
    cluster.kubectl("-n", NAMESPACE, "wait", "--for=condition=Ready", "pod/stuck", "--timeout=60s")
    only_namespace(window, NAMESPACE)


# --- delete ----------------------------------------------------------------------------------


def deletes(window, cluster):
    def there(name):
        return cluster.get("configmap", name, NAMESPACE)

    with window.step("delete a Pod that a finalizer keeps, from a right click on its row"):
        window.go("Pods")
        window.click(window.row("stuck"), button=3)
        assert menu_items(window)[-1] == "Supprimer…", menu_items(window)
        window.click("Supprimer…")
        shown = popup(window, "Supprimer Pod stuck", NAMESPACE)
        press(window, shown, "Supprimer")
        window.see("Suppression demandée : Pod stuck")
        # Accepted is not gone: Kubernetes waits for the finalizer, also once the container has ended.
        def ended():
            pod = cluster.get("pod", "stuck", NAMESPACE)
            going = pod["metadata"].get("deletionTimestamp")
            return going and pod["status"].get("phase") in ("Failed", "Succeeded")
        cluster.wait("the containers of the Pod did not end", ended)
        window.wait_for("the list does not say Terminating",
                        lambda: any("stuck" in row and "Terminating" in " ".join(row) for row in window.rows()))
        assert listed(window, "stuck"), "its row went away before it did"

    with window.step("why this Pod does not end: nothing is late yet, and nothing red is offered"):
        open_object(window, "Pods", "stuck")
        window.see("Suppression demandée à ")
        window.click("Pourquoi", role="page tab", whole=False)
        window.see("stuck est en cours de suppression", "Rien n'est en retard", HOLD)
        assert window.find("Retirer ce finalizer…") is None, "the finalizer can go before anything is late"

    with window.step("delete a ConfigMap from its page: Escape first, then for good"):
        uid = there("old-one")["metadata"]["uid"]
        open_object(window, "ConfigMaps", "old-one")
        act(window, "Supprimer…")
        facts = ("Supprimer ConfigMap old-one", NAMESPACE, uid, "kubernetes-admin", "Une suppression ne s'annule pas")
        popup(window, *facts)
        window.shot("the popup of a delete")
        window.key("Escape")
        closed(window)
        assert there("old-one"), "Escape deleted it"
        act(window, "Supprimer…")
        press(window, popup(window, *facts), "Supprimer")
        window.see("Suppression demandée : ConfigMap old-one")
        cluster.wait("old-one is still there", lambda: there("old-one") is None)
        window.wait_for("the page of old-one stays open", lambda: window.find("old-one", role="heading") is None)
        window.wait_for("old-one is still in the list", lambda: not listed(window, "old-one"))

    with window.step("delete the current row with Ctrl+BackSpace: Return right after it cancels"):
        open_object(window, "ConfigMaps", "old-two")
        back_to_list(window, "old-two")
        window.key("BackSpace")
        assert dialog(window, PROTECTED) is None, "BackSpace alone opens the popup"
        window.key("ctrl+BackSpace")
        popup(window, "Supprimer ConfigMap old-two")
        window.key("Return")
        closed(window)
        assert there("old-two"), "Return deleted it"
        window.key("ctrl+BackSpace")
        press(window, popup(window, "Supprimer ConfigMap old-two"), "Supprimer")
        cluster.wait("old-two is still there", lambda: there("old-two") is None)
        window.wait_for("old-two is still in the list", lambda: not listed(window, "old-two"))


# --- edit ------------------------------------------------------------------------------------


def edits(window, cluster):
    def data(name):
        return cluster.get("configmap", name, NAMESPACE)["data"]

    def check():
        window.click("Vérifier…", role="push button")

    with window.step("edit a YAML: nothing to send, then a change read in the popup and saved"):
        open_object(window, "ConfigMaps", "colours")
        act(window, "Éditer")
        field(window, "YAML")
        window.see("Édition")
        check()
        window.see("Rien n'a changé : rien n'a été envoyé")
        edit_line(window, "main: blue", "main: green")
        check()
        shown = popup(window, "Modifier ConfigMap colours", "Changements", "main", "blue", "green")
        window.shot("the popup of an edit")
        cancel(window, shown)
        assert data("colours")["main"] == "blue", "a check, then Annuler, changed it"
        assert "main: green" in field(window, "YAML").value, "Annuler dropped the draft"
        check()
        press(window, popup(window, "Modifier ConfigMap colours"), "Appliquer")
        window.see("Modification appliquée : ConfigMap colours")
        cluster.wait("it is not green", lambda: data("colours") == {"main": "green", "other": "ours"})
        no_editor(window)
        window.see("main: green")

    with window.step("a change that the API server refuses: said over the text, the draft kept"):
        open_object(window, "ConfigMaps", "frozen")
        window.key("ctrl+e")
        edit_line(window, "main: blue", "main: green")
        check()
        window.see(f"Le cluster a refusé la modification de ConfigMap {NAMESPACE}/frozen : rien n'a été modifié",
                   "field is immutable")
        assert dialog(window, PROTECTED) is None, "a refused draft opens the popup"
        assert "main: green" in field(window, "YAML").value, "the draft is lost"
        # "Annuler" of the editor drops the draft without a question.
        window.click("Annuler", role="push button")
        no_editor(window)
        assert data("frozen")["main"] == "blue"

    with window.step("somebody else changes the object meanwhile: nothing is written over it"):
        open_object(window, "ConfigMaps", "shared")
        window.key("ctrl+e")
        edit_line(window, "main: blue", "main: green")
        cluster.kubectl("-n", NAMESPACE, "patch", "configmap", "shared", "--type=merge",
                        "-p", '{"data": {"other": "theirs"}}')
        check()
        window.see(f"ConfigMap {NAMESPACE}/shared a changé depuis sa lecture : rien n'a été modifié",
                   "Le brouillon est gardé")
        assert "main: green" in field(window, "YAML").value, "the draft is lost"
        window.click("Recharger", role="push button")
        window.wait_for("the YAML is not read again", lambda: "other: theirs" in field(window, "YAML").value)
        assert "main: blue" in field(window, "YAML").value, "the old draft came back"
        assert data("shared") == {"main": "blue", "other": "theirs"}
        window.click("Annuler", role="push button")
        no_editor(window)

    with window.step("leave a changed draft: the app asks first, then drops it"):
        leaving = "Abandonner les modifications ?"

        def leave():
            # The first Escape leaves the text field, when it has the keys; the next one the page.
            window.key("Escape")
            if dialog(window, leaving) is None:
                window.key("Escape")
            return popup(window, "ConfigMap draft", "il sera perdu", title=leaving)

        open_object(window, "ConfigMaps", "draft")
        window.key("ctrl+e")
        edit_line(window, "main: blue", "main: green")
        press(window, leave(), "Continuer l'édition")
        closed(window, leaving)
        assert "main: green" in field(window, "YAML").value, "the draft is lost"
        press(window, leave(), "Abandonner")
        window.wait_for("the page stays open", lambda: window.find("draft", role="heading") is None)
        assert data("draft")["main"] == "blue"


# --- create ----------------------------------------------------------------------------------


def creates(window, cluster):
    title, text = "Créer depuis un YAML", "Manifestes à créer"
    leaving = "Abandonner ce texte ?"

    def there(kind, name, namespace=NAMESPACE):
        return cluster.get(kind, name, namespace)

    def check():
        press(window, popup(window, title=title), "Vérifier…")

    with window.step("create one object from a YAML, with the menu of the sidebar"):
        free(window)
        window.click("Plus", role="combo box")
        window.click("Créer depuis un YAML…")
        shown = popup(window, title=title)
        button = window.find("Vérifier…", role="push button", within=shown)
        assert "disabled" in button.states, "an empty text can be checked"
        # Without a namespace it would go in the one of the context: the popup says so.
        paste(window, text, "apiVersion: v1\nkind: ConfigMap\nmetadata: {name: made-here}\ndata: {main: new}\n")
        check()
        asked = "Créer ConfigMap made-here"
        shown = popup(window, "1 objet n'indique pas de namespace : il va dans default", title=asked)
        cancel(window, shown, asked)
        paste(window, text, config_map("made-here").removesuffix("---"))
        check()
        press(window, popup(window, NAMESPACE, title=asked), "Créer")
        window.see("Créé : ConfigMap made-here")
        assert there("configmap", "made-here"), "it is not in the cluster"
        assert there("configmap", "made-here", "default") is None, "Annuler created it in default"

    with window.step("create several objects at once, from the palette"):
        free(window)
        window.palette("depuis un yaml")
        popup(window, title=title)
        service = (f"\napiVersion: v1\nkind: Service\nmetadata: {{name: made, namespace: {NAMESPACE}}}\n"
                   "spec: {selector: {app: made}, ports: [{port: 80}]}\n")
        paste(window, text, config_map("made-too") + deployment("made") + service)
        check()
        shown = popup(window, "made-too", "Deployment", "Service", "Ils sont créés un par un",
                      title="Créer 3 objets")
        window.shot("the popup of a creation")
        assert there("deployment", "made") is None, "a check creates"
        press(window, shown, "Créer")
        window.see("3 objets créés")
        assert there("configmap", "made-too") and there("service", "made"), "one of them is missing"
        cluster.ready("deployment", "made", NAMESPACE)

    with window.step("a YAML with a wrong field, then with an object that exists: nothing is created"):
        free(window)
        window.palette("depuis un yaml")
        popup(window, title=title)
        paste(window, text, deployment("typo").replace("command:", "comand:")
              + config_map("beside").removesuffix("---"))
        check()
        window.see("1 problème, rien n'a été créé", "Ligne ", f"Le cluster refuse Deployment {NAMESPACE}/typo",
                   'unknown field "spec.template.spec.containers[0].comand"')
        window.shot("a creation that the API server refuses")
        paste(window, text, config_map("frozen", colour="red").removesuffix("---"))
        check()
        window.see(f"ConfigMap {NAMESPACE}/frozen existe déjà : il n'a pas été modifié")
        assert there("deployment", "typo") is None and there("configmap", "beside") is None
        assert there("configmap", "frozen")["data"]["main"] == "blue"
        press(window, dialog(window, title), "Annuler")
        press(window, popup(window, title=leaving), "Abandonner")
        closed(window, leaving)
        closed(window, title)

    with window.step("Escape right after a check that is refused: it asks before the text is lost"):
        free(window)
        window.palette("depuis un yaml")
        popup(window, title=title)
        paste(window, text, config_map("frozen", colour="red").removesuffix("---"))
        check()
        window.see(f"ConfigMap {NAMESPACE}/frozen existe déjà")
        # No click in between: "Vérifier…" was pressed, then dimmed, and the keys are still read (V10, Focus).
        window.key("Escape")
        press(window, popup(window, title=leaving), "Abandonner")
        closed(window, leaving)
        closed(window, title)


# --- the workloads -----------------------------------------------------------------------------


def workloads(window, cluster):
    def spec(name):
        return cluster.get("deployment", name, NAMESPACE)["spec"]

    def version(name):
        return spec(name)["template"]["spec"]["containers"][0]["env"][0]["value"]

    def restarted(name):
        return spec(name)["template"]["metadata"].get("annotations", {}).get("kubectl.kubernetes.io/restartedAt")

    with window.step("the menu of a row, with a right click: what it offers, and a name to copy"):
        free(window)
        window.go("Deployments")
        window.click(window.row("web"), button=3)
        items = menu_items(window)
        assert items == ["Logs", "Redirection de port…", "Mettre à l'échelle…", "Redémarrer…",
                         "Revenir en arrière…", "Éditer", "Copier le nom", "Supprimer…"], items
        window.shot("the menu of a row")
        window.click("Copier le nom")
        no_menu(window)
        assert window.find("web", role="heading") is None, "the menu opened the page of its row"
        assert clipboard() == "web", f"the clipboard has {clipboard()!r}"

    with window.step("scale a Deployment from the button at the end of its row"):
        asked = "Mettre à l'échelle Deployment web"

        def ask(replicas):
            window.click("Actions sur web", role="combo box")
            window.click("Mettre à l'échelle…")
            shown = popup(window, "Actuellement : 1", title=asked)
            window.key("ctrl+a")
            window.type(replicas)
            return shown

        free(window)
        window.go("Deployments")
        window.row("web")
        shown = ask("many")
        button = window.find("Continuer…", role="push button", within=shown)
        assert "disabled" in button.states, "it goes on without a number"
        window.key("ctrl+a")
        window.type("2")
        press(window, shown, "Continuer…")
        cancel(window, popup(window, asked, "1 → 2"))
        assert spec("web")["replicas"] == 1, "Annuler scaled it"
        ask("2")
        # In the field, Return goes on; it is the popup that sends.
        window.key("Return")
        press(window, popup(window, asked, "1 → 2"), "Mettre à l'échelle")
        window.see("Mise à l'échelle demandée : Deployment web à 2")
        cluster.wait("web does not have 2 replicas", lambda: spec("web")["replicas"] == 2)
        window.wait_for("the list does not say 2/2", lambda: "2/2" in words(window.row("web")), timeout=60)

    with window.step("restart a Deployment with the keyboard only: Shift+F10 on the current row"):
        def ask():
            window.key("shift+F10")
            assert menu_items(window)[3] == "Redémarrer…", menu_items(window)
            window.key("Down", "Down", "Down", "Return")
            return popup(window, "Redémarrer Deployment web",
                         "Ses Pods sont remplacés selon sa stratégie de mise à jour.")

        open_object(window, "Deployments", "web")
        back_to_list(window, "web")
        ask()
        window.key("Escape")
        closed(window)
        assert restarted("web") is None, "Escape restarted it"
        press(window, ask(), "Redémarrer")
        window.see("Redémarrage demandé : Deployment web")
        cluster.wait("web is not restarted", lambda: restarted("web"))

    with window.step("roll back a Deployment: what a version changes, Annuler, then for good"):
        asked = "Revenir en arrière : Deployment api"
        open_object(window, "Deployments", "api")
        window.click("1 changement", role="push button")
        window.see("Ce que change un retour à la version 1", "one", "two")
        window.click("Revenir à la version 1…", role="push button")
        cancel(window, popup(window, asked, "2 → 1", "Changements", "one", "two"))
        assert version("api") == "two", "Annuler rolled it back"
        act(window, "Revenir en arrière…")
        shown = popup(window, asked, "2 → 1", "Changements", "one", "two")
        window.shot("the popup of a rollback")
        press(window, shown, "Revenir en arrière")
        window.see("Retour en arrière demandé : Deployment api")
        cluster.wait("api still runs the version two", lambda: version("api") == "one")
        # Its old version comes back under a new number.
        window.see("Version 3")

    with window.step("suspend a CronJob, then resume it"):
        def suspended():
            return cluster.get("cronjob", "nightly", NAMESPACE)["spec"].get("suspend", False)

        open_object(window, "CronJobs", "nightly")
        act(window, "Suspendre…")
        facts = ("Suspendre CronJob nightly", "Aucune exécution planifiée ne démarre.")
        cancel(window, popup(window, *facts))
        assert not suspended(), "Annuler suspended it"
        act(window, "Suspendre…")
        press(window, popup(window, *facts), "Suspendre")
        window.see("Suspendu : CronJob nightly")
        cluster.wait("nightly is not suspended", suspended)
        act(window, "Reprendre…")
        press(window, popup(window, "Reprendre CronJob nightly"), "Reprendre")
        window.see("Repris : CronJob nightly")
        cluster.wait("nightly is still suspended", lambda: not suspended())
        window.wait_for("it cannot be suspended again",
                        lambda: window.find("Suspendre…", role="push button", whole=False))

    with window.step("run a CronJob now: its new Job opens"):
        def jobs():
            text = cluster.kubectl("-n", NAMESPACE, "get", "jobs", "-o", "json")
            return [job["metadata"] for job in json.loads(text)["items"]
                    if job["metadata"]["name"].startswith("nightly-manual-")]

        open_object(window, "CronJobs", "nightly")
        act(window, "Déclencher…")
        facts = ("Déclencher CronJob nightly", "Nouveau Job", "nightly-manual-")
        cancel(window, popup(window, *facts))
        assert not jobs(), "Annuler created a Job"
        act(window, "Déclencher…")
        press(window, popup(window, *facts), "Créer le Job")
        window.see("créé depuis CronJob nightly")
        made = cluster.wait("no Job", jobs)
        assert len(made) == 1, made
        assert made[0]["ownerReferences"][0]["name"] == "nightly", made
        window.wait_for("the new Job does not open", lambda: window.find(made[0]["name"], role="heading"))


# --- the Node, the Secret -----------------------------------------------------------------------


def node_and_secret(window, cluster):
    with window.step("cordon the Node, then uncordon it"):
        def cordoned():
            return cluster.get("node", NODE)["spec"].get("unschedulable", False)

        try:
            open_object(window, "Nodes", NODE)
            act(window, "Cordonner…")
            facts = (f"Cordonner Node {NODE}", "Aucun nouveau Pod n'est placé sur ce Node.")
            cancel(window, popup(window, *facts))
            assert not cordoned(), "Annuler cordoned it"
            act(window, "Cordonner…")
            press(window, popup(window, *facts), "Cordonner")
            window.see(f"Cordonné : Node {NODE}")
            cluster.wait("the Node is not cordoned", cordoned)
            act(window, "Décordonner…")
            press(window, popup(window, f"Décordonner Node {NODE}"), "Décordonner")
            window.see(f"Décordonné : Node {NODE}")
            cluster.wait("the Node is still cordoned", lambda: not cordoned())
        finally:
            # The next steps start Pods, whatever happened here.
            cluster.kubectl("uncordon", NODE)

    with window.step("show the values of a Secret, copy one, hide them"):
        def reveal():
            window.click("Afficher les valeurs", role="push button")
            window.see(SPOKEN)

        open_object(window, "Secrets", "door")
        window.see("word")
        assert SPOKEN not in window.said(), "a value shows before anybody asks"
        reveal()
        window.shot("the values of a Secret")
        # Each key has its own "Copier": the one of the line that holds this value.
        line = next(node for node in window.nodes() if node.role == "list item" and SPOKEN in words(node))
        window.click(next(part for part in line.all() if part.name == "Copier"))
        window.see("Copié · pensez à vider le presse-papiers")
        assert clipboard() == SPOKEN, "the clipboard has something else"
        window.click("Masquer", role="push button")
        window.gone(SPOKEN)

    with window.step("the values of a Secret hide by themselves: when it is left, when it changes"):
        open_object(window, "Secrets", "door")
        reveal()
        window.click("Retour", role="push button")
        window.click(window.row("door"))
        window.see("Afficher les valeurs")
        assert SPOKEN not in window.said(), "the values still show"
        time.sleep(GUARD)
        reveal()
        cluster.kubectl("-n", NAMESPACE, "patch", "secret", "door", "--type=merge",
                        "-p", '{"stringData": {"who": "a new porter"}}')
        window.see("Le Secret a changé : valeurs masquées")
        assert SPOKEN not in window.said(), "the values still show"

    with window.step("Escape right after the values of a Secret are shown: back to the list"):
        open_object(window, "Secrets", "door")
        reveal()
        # The button that was pressed gave its place to "Masquer": the keys are still read (V10, Focus).
        back_to_list(window, "door")


# --- why an action is dimmed ---------------------------------------------------------------------


class Relay:
    """A way to the API server that the scenario cuts, as a network that goes down."""

    def __init__(self, host, port):
        self.server, self.ends = (host, port), []
        self.door = socket.create_server(("127.0.0.1", 0))
        self.port = self.door.getsockname()[1]
        threading.Thread(target=self._serve, daemon=True).start()

    def _serve(self):
        with contextlib.suppress(OSError):
            while True:
                here, _ = self.door.accept()
                there = socket.create_connection(self.server)
                self.ends += [here, there]
                for way in ((here, there), (there, here)):
                    threading.Thread(target=self._pass, args=way, daemon=True).start()

    @staticmethod
    def _pass(source, target):
        with contextlib.suppress(OSError):
            while data := source.recv(65536):
                target.sendall(data)
        with contextlib.suppress(OSError):
            target.shutdown(socket.SHUT_RDWR)

    def cut(self):
        for end in [self.door, *self.ends]:
            # `shutdown` wakes the thread that waits on it, `close` does not.
            with contextlib.suppress(OSError):
                end.shutdown(socket.SHUT_RDWR)
            end.close()


@contextlib.contextmanager
def second_window(window, cluster):
    """The app a second time, behind a relay. One data folder has one app: this one has its own."""
    folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
    home = pathlib.Path(folder.name)
    config = json.loads(cluster.kubectl("config", "view", "--raw", "--minify", "-o", "json"))
    server = config["clusters"][0]["cluster"]
    host, port = re.fullmatch(r"https://([^:/]+):(\d+)/?", server["server"]).groups()
    relay = Relay(host, int(port))
    server["server"] = f"https://127.0.0.1:{relay.port}"
    (home / "config.json").write_text(json.dumps(config))
    folders = {f"XDG_{name}_HOME": str(home / name.lower()) for name in ("CONFIG", "DATA", "STATE", "CACHE")}
    before = {name: os.environ.get(name) for name in folders}
    second = None
    try:
        os.environ.update(folders)
        second = open_app(window.app.args[0], window.out / "offline", "--kubeconfig", str(home / "config.json"),
                          "--context", cluster.context, "--lang", "fr", "--window-bounds", "0,0,1440,900")
        yield second, relay
    finally:
        relay.cut()
        for name, value in before.items():
            if value is None:
                del os.environ[name]
            else:
                os.environ[name] = value
        if second:
            second.app.terminate()
            second.app.wait(timeout=20)
        # It holds the keys of the cluster.
        folder.cleanup()
        window.front()


def dimmed_actions(window, cluster):
    with window.step("an object whose name no request can carry: refused before the popup, then dimmed"):
        open_object(window, "ClusterRoles", "kd-win:odd")
        assert dimmed(window, "Supprimer…") == "", "dimmed before anybody asks"
        act(window, "Supprimer…")
        reason = "Action impossible sur ClusterRole kd-win:odd"
        window.see(reason)
        assert dialog(window, PROTECTED) is None, "the popup opens"
        window.wait_for("the action does not say why it is dimmed", lambda: reason in dimmed(window, "Supprimer…"))
        assert cluster.get("clusterrole", "kd-win:odd"), "it is deleted"

    paused = "relancez-le avant de revenir en arrière (kubectl rollout resume deployment/held)"

    with window.step("a paused Deployment does not roll back: its versions say why, and the bar too"):
        open_object(window, "Deployments", "held")
        window.see(f"Son déploiement est en pause : {paused}")
        window.wait_for("the version is not dimmed", lambda: dimmed(window, "Revenir à la version 1…"))
        act(window, "Revenir en arrière…")
        window.see(f"Le déploiement de Deployment {NAMESPACE}/held est en pause : rien n'a été envoyé",
                   "Relancez-le d'abord : kubectl rollout resume deployment/held")
        closed(window)
        window.click("Fermer", role="push button")

    with window.step("the version of a paused Deployment is dimmed with its reason, for a screen reader too"):
        open_object(window, "Deployments", "held")
        window.wait_for("the version is dimmed without its reason",
                        lambda: paused in dimmed(window, "Revenir à la version 1…"))

    with window.step("the connection goes down: every action of a page is dimmed with the reason"):
        with second_window(window, cluster) as (second, relay):
            actions = ("Redirection de port…", "Mettre à l'échelle…", "Redémarrer…", "Revenir en arrière…",
                       "Éditer", "Supprimer…")
            open_object(second, "Deployments", "web")
            second.wait_for("an action is dimmed while connected",
                            lambda: not any(dimmed(second, label) for label in actions))
            relay.cut()
            reason = "Hors ligne : cette action demande une connexion à kind-kd-it"
            try:
                second.wait_for("nothing is dimmed", lambda: dimmed(second, "Supprimer…"), timeout=60)
            finally:
                # The step takes its picture of the other window.
                second.shot("a minute without a connection")
            # The badge "offline" takes some of the line: the menu has what left it.
            second.click("Plus d'actions", role="push button")
            why = {label: dimmed(second, label) for label in actions}
            second.shot("offline")
            assert all(reason in said for said in why.values()), why
            second.key("Escape")
            # Its key says the same, once more than the buttons, and opens nothing.
            before = second.said().count(reason)
            second.key("ctrl+BackSpace")
            second.wait_for("Ctrl+BackSpace says nothing", lambda: second.said().count(reason) > before)
            assert dialog(second, PROTECTED) is None, "the popup opens offline"


# --- the Pod that does not end ---------------------------------------------------------------------


def finalizer(window, cluster):
    def pod():
        return cluster.get("pod", "stuck", NAMESPACE)

    with window.step("two minutes later the finalizer is what keeps the Pod: take it away"):
        # The app says that it is stuck 2 minutes after the moment it had to be gone (B1).
        due = datetime.fromisoformat(pod()["metadata"]["deletionTimestamp"])
        while (datetime.now(UTC) - due).total_seconds() < 125:
            time.sleep(2)
        open_object(window, "Pods", "stuck")
        window.click("Pourquoi", role="page tab", whole=False)
        window.see(f"Le finalizer {HOLD} retient stuck", timeout=60)
        window.shot("why a Pod does not end")
        facts = ("Retirer un finalizer : Pod stuck", HOLD, "Aucun autre finalizer : l'objet disparaît aussitôt",
                 "Un finalizer retiré ne se remet pas sur un objet en cours de suppression")
        window.click("Retirer ce finalizer…", role="push button")
        shown = popup(window, *facts)
        window.shot("the popup of a finalizer")
        cancel(window, shown)
        assert pod()["metadata"]["finalizers"] == [HOLD], "Annuler took it away"
        window.click("Retirer ce finalizer…", role="push button")
        press(window, popup(window, *facts), "Retirer")
        window.see("Finalizer retiré : Pod stuck")
        cluster.wait("the Pod is still there", lambda: pod() is None)
        # The page of the Pod stays open: it says that the Pod is gone, its "Pourquoi" too (B1).
        window.see("stuck supprimé à ", "Cet objet n'existe plus")


def play(window, cluster):
    with window.step("prepare what the scenario changes"):
        prepare(window, cluster)
    deletes(window, cluster)
    edits(window, cluster)
    creates(window, cluster)
    workloads(window, cluster)
    node_and_secret(window, cluster)
    dimmed_actions(window, cluster)
    finalizer(window, cluster)
    cluster.kubectl("delete", "clusterrole", "kd-win:odd", "--ignore-not-found", check=False)
