"""What changes an object: its popup, what the popup says, and what the cluster became.

Everything happens in `kd-win-objects`, but for the only Node, cordoned then uncordoned (never
drained), and for one ClusterRole of the scenario. `groups.py` takes its helpers here.
"""

import json
import re
import time
from datetime import UTC, datetime

from cluster import BUSYBOX
from second import app_behind_relay, connected_again
from window import FIELDS, GUARD, SETTLE, Atspi, Failed, clipboard, flat, put_clipboard, run

NAMESPACE = "kd-win-objects"
NODE = "kd-it-control-plane"
HOLD = "kd-win.test/hold"
# A Node that has no machine: nothing on it ever says that a Pod has stopped.
SILENT = "kd-win-silent"
# Too long for the title of a page and for a row.
LONG = "the-settings-of-a-service-whose-name-is-far-too-long-for-any-line-" * 2 + "end"
# With its digest it is longer than what a popup shows of a value. Nobody pulls it: no Pod runs it.
IMAGE = "registry.kd-win.test/a-team-with-a-long-name/the-worker-of-the-storefront:1.36.1@" + BUSYBOX.split("@")[1]
SPOKEN = "witness-opens-the-door"
# The title of the popup of every action on one object (L8).
PROTECTED = "Action protégée sur kind-kd-it"
# Why an action on an object that left the cluster is dimmed.
GONE = "Cet objet n'existe plus"


# --- the helpers ----------------------------------------------------------------------------


def cancel(window, shown):
    """"Annuler" of the popup `shown`: it closes, and the caller checks that nothing was sent."""
    window.press("Annuler", within=shown)
    window.closed(shown.name)


def back_to_list(window, name):
    """Escape closes the page of `name`; its row stays the current one, with the keys (V4)."""
    window.key("Escape")
    window.wait_for(f"the page of {name} stays", lambda: not window.object())
    assert "selected" in window.row(name).states, f"{name} is not the current row"


def act(window, label):
    """An action of the line of a page. Its name goes on with its key: "Éditer Ctrl+E"."""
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
    window.wait_for("the rows of other namespaces stay",
                    lambda: [row[0] for row in window.rows()].count("kube-root-ca.crt") == 1)


def field(window, name):
    """The text field `name`. The tab "YAML" has the name of its field: the role tells them apart."""
    return window.wait_for(f"no field {name!r}", lambda: window.find(name, role=FIELDS))


def no_editor(window):
    window.wait_for("the editor stays open", lambda: window.find("YAML", role=FIELDS) is None)


def paste(window, name, text):
    """Puts `text` in a field, as somebody who copied it elsewhere."""
    put_clipboard(text)
    window.click(name, role=FIELDS)
    window.key("ctrl+a", "ctrl+v")
    last = text.strip().splitlines()[-1].strip()
    window.wait_for("the text is not in the field", lambda: last in field(window, name).value)


def lines_of(node):
    """The lines of a text field: its `value` is on one line, so they are asked for again."""
    return Atspi.Text.get_text(node.item.get_text_iface(), 0, -1).split("\n")


def edit_line(window, old, new):
    """Writes `new` for `old` in the YAML, at the keyboard: down to its line, then the line again."""
    node = field(window, "YAML")
    window.click(node)
    lines = lines_of(node)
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


def offered(window, *labels):
    """All these actions are on the line of the page, and none is dimmed."""
    ready = [node.name for node in window.nodes()
             if node.role == "push button" and "disabled" not in node.states and node.shown()]
    return all(any(name.startswith(label) for name in ready) for label in labels)


def restarted(cluster, name):
    """When the Deployment `name` was restarted last, or None."""
    template = cluster.get("deployment", name, NAMESPACE)["spec"]["template"]
    return template["metadata"].get("annotations", {}).get("kubectl.kubernetes.io/restartedAt")


def green(colours):
    """The one colour that was read is green: twice as much of it as of red."""
    (colour,) = colours
    return int(colour[3:5], 16) > 2 * int(colour[1:3], 16)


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


# No Pod: its page is there for its YAML, which has what the popup of an edit says in its own way.
WORKER = f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: worker, namespace: {NAMESPACE}}}
spec:
  replicas: 0
  selector: {{matchLabels: {{app: worker}}}}
  template:
    metadata: {{labels: {{app: worker}}}}
    spec:
      containers:
      - name: main
        image: {IMAGE}
        env: [{{name: FIRST, value: ants}}, {{name: SECOND, value: bees}}, {{name: THIRD, value: cows}}]
        resources: {{limits: {{cpu: "1"}}}}
---"""

# The Node has no label: the DaemonSets of the system leave it alone.
LEFT = f"""
apiVersion: v1
kind: Node
metadata: {{name: {SILENT}}}
---
apiVersion: v1
kind: Pod
metadata: {{name: left, namespace: {NAMESPACE}}}
spec:
  nodeName: {SILENT}
  terminationGracePeriodSeconds: 1
  containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, "86400"]}}]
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
    maps += [config_map("frozen", "immutable: true"), config_map(LONG)]
    first = [deployment("web"), deployment("api"), deployment("held", replicas=0), WORKER]
    cluster.apply("".join(maps + first) + OTHERS, NAMESPACE)
    # The Pod is late two minutes after the moment it had to be gone (B1): the last step finds it so.
    cluster.apply(LEFT)
    cluster.kubectl("-n", NAMESPACE, "delete", "pod", "left", "--wait=false")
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
        shown = window.popup(PROTECTED, "Supprimer Pod stuck", NAMESPACE)
        window.press("Supprimer", within=shown)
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
        window.open_object("Pods", "stuck")
        window.see("Suppression demandée à ")
        window.tab("Pourquoi")
        window.see("stuck est en cours de suppression", "Rien n'est en retard", HOLD)
        assert window.find("Retirer ce finalizer…") is None, "the finalizer can go before anything is late"

    with window.step("delete a ConfigMap from its page: Escape first, then for good"):
        uid = there("old-one")["metadata"]["uid"]
        window.open_object("ConfigMaps", "old-one")
        act(window, "Supprimer…")
        facts = ("Supprimer ConfigMap old-one", NAMESPACE, uid, "kubernetes-admin", "Une suppression ne s'annule pas")
        window.popup(PROTECTED, *facts)
        window.shot("the popup of a delete")
        window.key("Escape")
        window.closed(PROTECTED)
        assert there("old-one"), "Escape deleted it"
        act(window, "Supprimer…")
        window.press("Supprimer", within=window.popup(PROTECTED, *facts))
        window.see("Suppression demandée : ConfigMap old-one")
        cluster.wait("old-one is still there", lambda: there("old-one") is None)
        window.wait_for("the page of old-one stays open", lambda: not window.object())
        window.wait_for("old-one is still in the list", lambda: not listed(window, "old-one"))

    with window.step("delete the current row with Ctrl+BackSpace, where Return cancels, then with Ctrl+Suppr"):
        window.open_object("ConfigMaps", "old-two")
        back_to_list(window, "old-two")
        window.key("BackSpace")
        assert window.dialog(PROTECTED) is None, "BackSpace alone opens the popup"
        window.key("ctrl+BackSpace")
        window.popup(PROTECTED, "Supprimer ConfigMap old-two")
        window.key("Return")
        window.closed(PROTECTED)
        assert there("old-two"), "Return deleted it"
        # The other name of the key: the buttons of Linux and Windows show this one.
        window.key("ctrl+Delete")
        window.press("Supprimer", within=window.popup(PROTECTED, "Supprimer ConfigMap old-two"))
        cluster.wait("old-two is still there", lambda: there("old-two") is None)
        window.wait_for("old-two is still in the list", lambda: not listed(window, "old-two"))


# --- edit ------------------------------------------------------------------------------------


def edits(window, cluster):
    def data(name):
        return cluster.get("configmap", name, NAMESPACE)["data"]

    def check():
        window.click("Vérifier…", role="push button")

    with window.step("edit a YAML: nothing to send, then a change read in the popup and saved"):
        window.open_object("ConfigMaps", "colours")
        act(window, "Éditer")
        field(window, "YAML")
        window.see("Édition")
        check()
        window.see("Rien n'a changé : rien n'a été envoyé")
        edit_line(window, "main: blue", "main: green")
        check()
        shown = window.popup(PROTECTED, "Modifier ConfigMap colours", "Changements", "main", "blue", "green")
        window.shot("the popup of an edit")
        cancel(window, shown)
        assert data("colours")["main"] == "blue", "a check, then Annuler, changed it"
        assert "main: green" in field(window, "YAML").value, "Annuler dropped the draft"
        check()
        window.press("Appliquer", within=window.popup(PROTECTED, "Modifier ConfigMap colours"))
        window.see("Modification appliquée : ConfigMap colours")
        cluster.wait("it is not green", lambda: data("colours") == {"main": "green", "other": "ours"})
        no_editor(window)
        window.see("main: green")

    with window.step("edit an image, the order of a list and a type alone: the popup says these three"):
        def swap(text, one, other):
            return text.replace(one, "\0").replace(other, one).replace("\0", other)

        window.open_object("Deployments", "worker")
        window.key("ctrl+e")
        text = "\n".join(lines_of(field(window, "YAML")))
        image = f"{IMAGE[:-4]}0000"
        # The first two entries of `env` change places, and what each of them says stays.
        draft = swap(swap(text, "FIRST", "SECOND"), "ants", "bees").replace(IMAGE, image)
        paste(window, "YAML", draft.replace('cpu: "1"', "cpu: 1"))
        window.wait_for("the YAML does not have the new image", lambda: image in field(window, "YAML").value)
        check()
        first, second, third = (f'{{"name":"{name}","value":"{value}"}}' for name, value in
                                (("FIRST", "ants"), ("SECOND", "bees"), ("THIRD", "cows")))
        path = "spec.template.spec.containers[main]"
        shown = window.popup(
            PROTECTED, "Modifier Deployment worker",
            # Two long values are shown around what differs, and a type with its quotes.
            f"{path}.image …{IMAGE[-44:]} → …{image[-44:]}",
            f"{path}.env [{first},{second},{third}] → [{second},{first},{third}]",
            f'{path}.resources.limits.cpu "1" → 1')
        changes = [node.said() for node in shown.all() if node.role == "list item"]
        assert len(changes) == 3, changes
        window.shot("the popup of an edit inside a list")
        cancel(window, shown)
        window.click("Annuler", role="push button")
        no_editor(window)
        container = cluster.get("deployment", "worker", NAMESPACE)["spec"]["template"]["spec"]["containers"][0]
        assert container["image"] == IMAGE, "a check, then Annuler, changed it"

    with window.step("Éditer in the menu of a row: the editor has the keys at once"):
        def writing():
            node = window.focused()
            return node is not None and node.role in FIELDS and node.name == "YAML"

        window.go("ConfigMaps")
        window.click(window.row("draft"), button=3)
        menu_items(window)
        window.click("Éditer")
        window.wait_for("the editor does not have the keys", writing)
        window.type("typed at once ")
        window.wait_for("the keys went elsewhere", lambda: "typed at once" in field(window, "YAML").value)
        window.shot("the editor, from the menu of a row")
        window.click("Annuler", role="push button")
        no_editor(window)

    with window.step("a change that the API server refuses: said over the text, the draft kept"):
        window.open_object("ConfigMaps", "frozen")
        window.key("ctrl+e")
        edit_line(window, "main: blue", "main: green")
        check()
        window.see(f"Le cluster a refusé la modification de ConfigMap {NAMESPACE}/frozen : rien n'a été modifié",
                   "field is immutable")
        assert window.dialog(PROTECTED) is None, "a refused draft opens the popup"
        assert "main: green" in field(window, "YAML").value, "the draft is lost"
        # "Annuler" of the editor drops the draft without a question.
        window.click("Annuler", role="push button")
        no_editor(window)
        assert data("frozen")["main"] == "blue"

    with window.step("somebody else changes the object meanwhile: nothing is written over it"):
        window.open_object("ConfigMaps", "shared")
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
            if window.dialog(leaving) is None:
                window.key("Escape")
            return window.popup(leaving, "ConfigMap draft", "il sera perdu")

        window.open_object("ConfigMaps", "draft")
        window.key("ctrl+e")
        edit_line(window, "main: blue", "main: green")
        window.press("Continuer l'édition", within=leave())
        window.closed(leaving)
        assert "main: green" in field(window, "YAML").value, "the draft is lost"
        window.press("Abandonner", within=leave())
        window.wait_for("the page stays open", lambda: not window.object())
        assert data("draft")["main"] == "blue"


# --- create ----------------------------------------------------------------------------------


LAMPS = """apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata: {name: lamps.kd-win.test}
spec:
  group: kd-win.test
  scope: Namespaced
  names: {plural: lamps, singular: lamp, kind: Lamp}
  versions:
  - name: v1
    served: true
    storage: true
    schema: {openAPIV3Schema: {type: object, x-kubernetes-preserve-unknown-fields: true}}
    additionalPrinterColumns:
    - {name: Status, type: string, jsonPath: .spec.says}
    - {name: Age, type: date, jsonPath: .metadata.creationTimestamp}
"""
# The "Status" of a custom kind may be a whole sentence.
SENTENCE = ("waits for the electrician of the building, who comes once a month and asks for the key of the cellar, "
            "which nobody has seen since the last time somebody changed the bulbs of the whole street")
LAMP = "a-lamp-whose-name-has-to-stay-whole"


def creates(window, cluster):
    title, text = "Créer depuis un YAML", "Manifestes à créer"
    leaving = "Abandonner ce texte ?"

    def there(kind, name, namespace=NAMESPACE):
        return cluster.get(kind, name, namespace)

    def check():
        window.press("Vérifier…", within=window.popup(title))

    with window.step("create one object from a YAML, with the menu of the sidebar"):
        window.click("Plus", role="combo box")
        window.click("Créer depuis un YAML…")
        shown = window.popup(title)
        button = window.find("Vérifier…", role="push button", within=shown)
        assert "disabled" in button.states, "an empty text can be checked"
        # Without a namespace it would go in the one of the context: the popup says so.
        paste(window, text, "apiVersion: v1\nkind: ConfigMap\nmetadata: {name: made-here}\ndata: {main: new}\n")
        check()
        asked = "Créer ConfigMap made-here"
        shown = window.popup(asked, "1 objet n'indique pas de namespace : il va dans default")
        cancel(window, shown)
        paste(window, text, config_map("made-here").removesuffix("---"))
        check()
        window.press("Créer", within=window.popup(asked, NAMESPACE))
        window.see("Créé : ConfigMap made-here")
        assert there("configmap", "made-here"), "it is not in the cluster"
        assert there("configmap", "made-here", "default") is None, "Annuler created it in default"

    with window.step("create several objects at once, from the palette"):
        window.palette("depuis un yaml")
        window.popup(title)
        service = (f"\napiVersion: v1\nkind: Service\nmetadata: {{name: made, namespace: {NAMESPACE}}}\n"
                   "spec: {selector: {app: made}, ports: [{port: 80}]}\n")
        paste(window, text, config_map("made-too") + deployment("made") + service)
        check()
        shown = window.popup("Créer 3 objets", "made-too", "Deployment", "Service", "Ils sont créés un par un")
        window.shot("the popup of a creation")
        assert there("deployment", "made") is None, "a check creates"
        window.press("Créer", within=shown)
        window.see("3 objets créés")
        assert there("configmap", "made-too") and there("service", "made"), "one of them is missing"
        cluster.ready("deployment", "made", NAMESPACE)

    with window.step("a YAML with a wrong field, then with an object that exists: nothing is created"):
        window.palette("depuis un yaml")
        window.popup(title)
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
        window.press("Annuler", within=window.popup(title))
        window.press("Abandonner", within=window.popup(leaving))
        window.closed(leaving)
        window.closed(title)

    with window.step("create a kind: it comes in the sidebar by itself, and goes with its definition"):
        definition = "lamps.kd-win.test"

        def group():
            return window.find("kd-win.test", role="push button")

        assert group() is None, "the sidebar has it before it exists"
        window.palette("depuis un yaml")
        window.popup(title)
        paste(window, text, LAMPS)
        check()
        window.press("Créer", within=window.popup(f"Créer CustomResourceDefinition {definition}"))
        window.see(f"Créé : CustomResourceDefinition {definition}")
        # The app asks for the kinds again 1, 5, 15 and 30 s after it made one. Nobody presses `r`.
        window.wait_for("the new kind does not come", group, timeout=60)
        cluster.apply(f'{{apiVersion: kd-win.test/v1, kind: Lamp, metadata: {{name: {LAMP}}}, '
                      f'spec: {{says: "{SENTENCE}"}}}}', NAMESPACE)
        window.go("Lamp")
        # The sentence gives way: the name keeps its room.
        name = next(cell for cell in window.row(LAMP).children if LAMP in (cell.name, cell.tip))
        assert name.box[2] > 200, f"the sentence of the status leaves {name.box[2]} px to the name"
        window.shot("a kind that came by itself")
        window.open_object("CRD", definition)
        act(window, "Supprimer…")
        shown = window.popup(PROTECTED, f"Supprimer CustomResourceDefinition {definition}",
                             "du cluster sont supprimés avec cette définition")
        window.press("Supprimer", within=shown)
        cluster.wait("the definition is still there", lambda: there("crd", definition) is None)
        window.wait_for("the kind stays in the sidebar", lambda: group() is None, timeout=60)

    with window.step("Escape right after a check that is refused: it asks before the text is lost"):
        window.palette("depuis un yaml")
        window.popup(title)
        paste(window, text, config_map("frozen", colour="red").removesuffix("---"))
        check()
        window.see(f"ConfigMap {NAMESPACE}/frozen existe déjà")
        # No click in between: "Vérifier…" was pressed, then dimmed, and the keys are still read (V10, Focus).
        window.key("Escape")
        window.press("Abandonner", within=window.popup(leaving))
        window.closed(leaving)
        window.closed(title)


# --- the workloads -----------------------------------------------------------------------------


def workloads(window, cluster):
    def spec(name):
        return cluster.get("deployment", name, NAMESPACE)["spec"]

    def version(name):
        return spec(name)["template"]["spec"]["containers"][0]["env"][0]["value"]

    with window.step("the menu of a row, with a right click: what it offers, and a name to copy"):
        window.go("Deployments")
        window.click(window.row("web"), button=3)
        items = menu_items(window)
        assert items == ["Logs", "Redirection de port…", "Mettre à l'échelle…", "Redémarrer…",
                         "Revenir en arrière…", "Éditer", "Copier le nom", "Supprimer…"], items
        window.shot("the menu of a row")
        window.click("Copier le nom")
        no_menu(window)
        assert not window.object(), "the menu opened the page of its row"
        window.see("Copié dans le presse-papiers")
        assert clipboard() == "web", f"the clipboard has {clipboard()!r}"

    with window.step("copy the name of an object from the ⋯ of its page: the whole name, where its title is cut"):
        window.open_object("ConfigMaps", LONG)
        window.click("Plus d'actions", role="push button")
        window.shot("a name that is cut, and the menu that copies it")
        window.click("Copier le nom")
        window.see("Copié dans le presse-papiers")
        # The words may still be those of the name copied before.
        window.wait_for(lambda: f"the clipboard has {clipboard()!r}", lambda: clipboard() == LONG)

    with window.step("scale a Deployment from the button at the end of its row"):
        asked = "Mettre à l'échelle Deployment web"

        def ask(replicas):
            window.click("Actions sur web", role="combo box")
            window.click("Mettre à l'échelle…")
            shown = window.popup(asked, "Actuellement : 1")
            window.key("ctrl+a")
            window.type(replicas)
            return shown

        window.go("Deployments")
        window.row("web")
        shown = ask("many")
        button = window.find("Continuer…", role="push button", within=shown)
        assert "disabled" in button.states, "it goes on without a number"
        window.key("ctrl+a")
        window.type("2")
        window.press("Continuer…", within=shown)
        cancel(window, window.popup(PROTECTED, asked, "1 → 2"))
        assert spec("web")["replicas"] == 1, "Annuler scaled it"
        ask("2")
        # In the field, Return goes on; it is the popup that sends.
        window.key("Return")
        window.press("Mettre à l'échelle", within=window.popup(PROTECTED, asked, "1 → 2"))
        window.see("Mise à l'échelle demandée : Deployment web à 2")
        cluster.wait("web does not have 2 replicas", lambda: spec("web")["replicas"] == 2)
        window.wait_for("the list does not say 2/2", lambda: "2/2" in window.row("web").said(), timeout=60)

    with window.step("restart a Deployment with the keyboard only: Shift+F10 on the current row"):
        def ask():
            window.key("shift+F10")
            assert menu_items(window)[3] == "Redémarrer…", menu_items(window)
            window.key("Down", "Down", "Down", "Return")
            return window.popup(PROTECTED, "Redémarrer Deployment web",
                                "Ses Pods sont remplacés selon sa stratégie de mise à jour.")

        window.open_object("Deployments", "web")
        back_to_list(window, "web")
        ask()
        window.key("Escape")
        window.closed(PROTECTED)
        assert restarted(cluster, "web") is None, "Escape restarted it"
        window.press("Redémarrer", within=ask())
        window.see("Redémarrage demandé : Deployment web")
        cluster.wait("web is not restarted", lambda: restarted(cluster, "web"))

    with window.step("roll back a Deployment: what a version changes, Annuler, then for good"):
        asked = "Revenir en arrière : Deployment api"
        window.open_object("Deployments", "api")
        window.click("1 changement", role="push button")
        window.see("Ce que change un retour à la version 1", "one", "two")
        window.click("Revenir à la version 1…", role="push button")
        cancel(window, window.popup(PROTECTED, asked, "2 → 1", "Changements", "one", "two"))
        assert version("api") == "two", "Annuler rolled it back"
        act(window, "Revenir en arrière…")
        shown = window.popup(PROTECTED, asked, "2 → 1", "Changements", "one", "two")
        window.shot("the popup of a rollback")
        window.press("Revenir en arrière", within=shown)
        window.see("Retour en arrière demandé : Deployment api")
        cluster.wait("api still runs the version two", lambda: version("api") == "one")
        # Its old version comes back under a new number.
        window.see("Version 3")

    with window.step("the ReplicaSets of old versions, at zero, are listed by name, not first as if they were wrong"):
        found = json.loads(cluster.kubectl("-n", NAMESPACE, "get", "replicasets", "-o", "json"))["items"]
        wanted = {each["metadata"]["name"]: each["spec"]["replicas"] for each in found}
        old, working = ({name for name, count in wanted.items() if (count == 0) is empty} for empty in (True, False))
        assert min(working) < max(old), f"the names alone cannot tell: {wanted}"
        window.go("ReplicaSets")
        # All of them are well: the order is the one of their names.
        window.wait_for(lambda: f"not in the order of the names: {[row[0] for row in window.rows()]}",
                        lambda: [row[0] for row in window.rows()] == sorted(wanted), timeout=60)
        window.shot("old ReplicaSets among those that work")

    with window.step("suspend a CronJob, then resume it"):
        def suspended():
            return cluster.get("cronjob", "nightly", NAMESPACE)["spec"].get("suspend", False)

        window.open_object("CronJobs", "nightly")
        act(window, "Suspendre…")
        facts = ("Suspendre CronJob nightly", "Aucune exécution planifiée ne démarre.")
        cancel(window, window.popup(PROTECTED, *facts))
        assert not suspended(), "Annuler suspended it"
        act(window, "Suspendre…")
        window.press("Suspendre", within=window.popup(PROTECTED, *facts))
        window.see("Suspendu : CronJob nightly")
        cluster.wait("nightly is not suspended", suspended)
        act(window, "Reprendre…")
        window.press("Reprendre", within=window.popup(PROTECTED, "Reprendre CronJob nightly"))
        window.see("Repris : CronJob nightly")
        cluster.wait("nightly is still suspended", lambda: not suspended())
        window.wait_for("it cannot be suspended again",
                        lambda: window.find("Suspendre…", role="push button", whole=False))

    with window.step("run a CronJob now: its new Job opens"):
        def jobs():
            text = cluster.kubectl("-n", NAMESPACE, "get", "jobs", "-o", "json")
            return [job["metadata"] for job in json.loads(text)["items"]
                    if job["metadata"]["name"].startswith("nightly-manual-")]

        window.open_object("CronJobs", "nightly")
        act(window, "Déclencher…")
        facts = ("Déclencher CronJob nightly", "Nouveau Job", "nightly-manual-")
        cancel(window, window.popup(PROTECTED, *facts))
        assert not jobs(), "Annuler created a Job"
        act(window, "Déclencher…")
        window.press("Créer le Job", within=window.popup(PROTECTED, *facts))
        window.see("créé depuis CronJob nightly")
        made = cluster.wait("no Job", jobs)
        assert len(made) == 1, made
        assert made[0]["ownerReferences"][0]["name"] == "nightly", made
        window.wait_for("the new Job does not open", lambda: window.object() == made[0]["name"])
        window.see("Démarré")


# --- the Node, the Secret -----------------------------------------------------------------------


def node_and_secret(window, cluster):
    with window.step("cordon the Node, then uncordon it"):
        def cordoned():
            return cluster.get("node", NODE)["spec"].get("unschedulable", False)

        try:
            window.open_object("Nodes", NODE)
            act(window, "Cordonner…")
            facts = (f"Cordonner Node {NODE}", "Aucun nouveau Pod n'est placé sur ce Node.")
            cancel(window, window.popup(PROTECTED, *facts))
            assert not cordoned(), "Annuler cordoned it"
            act(window, "Cordonner…")
            window.press("Cordonner", within=window.popup(PROTECTED, *facts))
            window.see(f"Cordonné : Node {NODE}")
            cluster.wait("the Node is not cordoned", cordoned)
            # Its page has the word of its list.
            window.wait_for(lambda: f"the badge does not say that it is cordoned: {window.header()}",
                            lambda: "Ready,SchedulingDisabled" in window.header())
            window.shot("a Node that is cordoned")
            act(window, "Décordonner…")
            window.press("Décordonner", within=window.popup(PROTECTED, f"Décordonner Node {NODE}"))
            window.see(f"Décordonné : Node {NODE}")
            cluster.wait("the Node is still cordoned", lambda: not cordoned())
        finally:
            # The next steps start Pods, whatever happened here.
            cluster.kubectl("uncordon", NODE)

    with window.step("show the values of a Secret, copy one, hide them"):
        def reveal():
            window.click("Afficher les valeurs", role="push button")
            window.see(SPOKEN)

        window.open_object("Secrets", "door")
        window.see("word")
        assert SPOKEN not in window.said(), "a value shows before anybody asks"
        reveal()
        window.shot("the values of a Secret")
        # Each key has its own "Copier": the one of the line that holds this value.
        line = next(node for node in window.nodes() if node.role == "list item" and SPOKEN in node.said())
        window.click(next(part for part in line.all() if part.name == "Copier"))
        window.see("Copié · pensez à vider le presse-papiers")
        assert clipboard() == SPOKEN, "the clipboard has something else"
        window.click("Masquer", role="push button")
        window.gone(SPOKEN)

    with window.step("the values of a Secret hide by themselves: when it is left, when it changes"):
        window.open_object("Secrets", "door")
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
        window.open_object("Secrets", "door")
        reveal()
        # The button that was pressed gave its place to "Masquer": the keys are still read (V10, Focus).
        back_to_list(window, "door")


# --- an object that somebody else deletes ---------------------------------------------------------


def gone_meanwhile(window, cluster):
    """The page that is open keeps what it read, and says that its object is gone (D6)."""
    service = """
apiVersion: v1
kind: Service
metadata: {name: left-open}
spec: {selector: {app: nobody-has-this}, ports: [{port: 80}]}
"""
    for kind, page, manifest, kept, actions in (
        ("Service", "Services", service, ("app=nobody-has-this", "ClusterIP"),
         ("Redirection de port…", "Éditer", "Supprimer…")),
        ("ConfigMap", "ConfigMaps", config_map("left-open"), ("Clés main other",), ("Éditer", "Supprimer…")),
    ):
        def delete(kind=kind):
            cluster.kubectl("-n", NAMESPACE, "delete", kind, "left-open", "--ignore-not-found", check=False)

        try:
            with window.step(f"somebody else deletes the {kind} whose page is open: what it said stays, greyed (D6)"):
                cluster.apply(manifest, NAMESPACE)
                window.open_object(page, "left-open")
                window.see(*kept)
                assert not any(dimmed(window, label) for label in actions), "an action is dimmed already"
                delete()
                window.see(re.compile(r"left-open supprimé à \d\d:\d\d"), *kept)
                for label in actions:
                    window.wait_for(lambda one=label: f"{one!r} does not say why it is dimmed: {dimmed(window, one)!r}",
                                    lambda one=label: "n'existe plus" in dimmed(window, one))
        finally:
            delete()

    failing_pod_gone(window, cluster)


# `main` runs, for its files. `other` waits for a Secret that nobody makes: the Pod has a "Pourquoi".
def half_started(name):
    return f"""
apiVersion: v1
kind: Pod
metadata: {{name: {name}}}
spec:
  containers:
  - {{name: main, image: "{BUSYBOX}", command: [sleep, "86400"]}}
  - name: other
    image: "{BUSYBOX}"
    command: [sleep, "86400"]
    env: [{{name: WORD, valueFrom: {{secretKeyRef: {{name: nowhere, key: word}}}}}}]
"""


def failing_pod_gone(window, cluster):
    def runs(name):
        containers = cluster.get("pod", name, NAMESPACE)["status"].get("containerStatuses", [])
        return any(one["name"] == "main" and "running" in one["state"] for one in containers)

    def delete(name):
        # At once: a Pod that ends slowly says what keeps it, in the place of why it fails (B1).
        cluster.kubectl("-n", NAMESPACE, "delete", "pod", name, "--force", "--grace-period=0",
                        "--ignore-not-found", check=False)

    try:
        with window.step("somebody else deletes a failing Pod whose Pourquoi is open: its chain stays, in grey (D6)"):
            cluster.apply(half_started("leaving"), NAMESPACE)
            cluster.wait("the container of leaving does not run", lambda: runs("leaving"))
            window.open_object("Pods", "leaving", "Pourquoi")
            why = ("Le Secret est absent", f"Secret {NAMESPACE}/nowhere")
            # This cluster has no External Secrets: nothing else could write the Secret, so the cause is sure.
            window.see("Critique", "Cause racine", *why)
            window.gone("Cause probable")
            delete("leaving")
            window.see(re.compile(r"leaving supprimé à \d\d:\d\d"), *why)

        # Another Pod, deleted with its files in front: leaving the tab forgets what was read (F4).
        with window.step("the files of a Pod that goes while they are open: they stay, and nothing is copied (F6)"):
            cluster.apply(half_started("leaving-files"), NAMESPACE)
            cluster.wait("the container of leaving-files does not run", lambda: runs("leaving-files"))
            window.open_object("Pods", "leaving-files", "Fichiers")
            window.row("etc")
            # The other container waits for its Secret. The system draws the menu: only the keys reach it.
            window.click("Conteneur", role="combo box")
            window.key("Down", "Return")
            window.see("other ne tourne pas en ce moment, ou son Pod n'existe plus.")
            window.shot("the files of a container that does not run")
            # The shell does not follow the files there: its list starts with the container that runs (T1).
            act(window, "Shell")
            window.popup(f"Shell {NAMESPACE}/leaving-files")
            window.key("Return")
            cancel(window, window.popup(PROTECTED, "Ouvrir un shell sh dans le conteneur main"))
            window.click("Conteneur", role="combo box")
            window.key("Up", "Return")
            window.row("etc")
            # The menu of the containers has the keys until something else takes them.
            window.tab("Fichiers")
            for label in ("Relire le dossier", "Envoyer un fichier…"):
                assert dimmed(window, label) == "", f"{label!r} is dimmed while the Pod runs"
            delete("leaving-files")
            for label in ("Relire le dossier", "Télécharger le dossier", "Envoyer un fichier…"):
                window.wait_for(lambda one=label: f"{one!r} does not say why it is dimmed: {dimmed(window, one)!r}",
                                lambda one=label: GONE in dimmed(window, one))
            window.see(GONE)
            # An answer of the cluster would take the place of the files.
            window.key("r")
            window.wait_for("the key `r` says nothing", lambda: window.find(GONE, role="status bar", whole=False))
            window.row("etc")
    finally:
        for name in ("leaving", "leaving-files"):
            delete(name)


# --- why an action is dimmed ---------------------------------------------------------------------


def dimmed_actions(window, cluster):
    with window.step("an object whose name no request can carry: refused before the popup, then dimmed"):
        window.open_object("ClusterRoles", "kd-win:odd")
        assert dimmed(window, "Supprimer…") == "", "dimmed before anybody asks"
        act(window, "Supprimer…")
        reason = "Action impossible sur ClusterRole kd-win:odd"
        window.see(reason, "L'app ne peut pas envoyer cette demande : utilisez plutôt kubectl")
        assert window.dialog(PROTECTED) is None, "the popup opens"
        window.wait_for("the action does not say why it is dimmed", lambda: reason in dimmed(window, "Supprimer…"))
        assert cluster.get("clusterrole", "kd-win:odd"), "it is deleted"

    paused = "relancez-le avant de revenir en arrière (kubectl rollout resume deployment/held)"

    with window.step("a paused Deployment does not roll back: its versions say why, and the bar too"):
        window.open_object("Deployments", "held")
        window.see(f"Son déploiement est en pause : {paused}")
        window.wait_for("the version is not dimmed", lambda: dimmed(window, "Revenir à la version 1…"))
        act(window, "Revenir en arrière…")
        window.see(f"Le déploiement de Deployment {NAMESPACE}/held est en pause : rien n'a été envoyé",
                   "Relancez-le d'abord : kubectl rollout resume deployment/held")
        window.closed(PROTECTED)
        window.click("Fermer", role="push button")

    with window.step("the version of a paused Deployment is dimmed with its reason, for a screen reader too"):
        window.open_object("Deployments", "held")
        window.wait_for("the version is dimmed without its reason",
                        lambda: paused in dimmed(window, "Revenir à la version 1…"))

    without_a_network(window, cluster)


def without_a_network(window, cluster):
    actions = ("Redirection de port…", "Mettre à l'échelle…", "Redémarrer…", "Revenir en arrière…",
               "Éditer", "Supprimer…")
    reason = "Hors ligne : cette action demande une connexion à kind-kd-it"

    with app_behind_relay(window, cluster, "offline", "open the app on a network that goes down") as (second, relay):
        def unreachable():
            """The foot says that a server does not answer. It is in the sidebar, which `see` leaves out."""
            return "Serveur injoignable" in second.said(sidebar=True)

        lost = False
        with second.step("the connection goes down: every action is dimmed with the reason, until it is back"):
            second.open_object("Deployments", "web")
            second.wait_for("an action is dimmed while connected", lambda: offered(second, *actions))
            relay.cut()
            second.wait_for("nothing is dimmed", lambda: dimmed(second, "Supprimer…"), timeout=60)
            lost = second.wait_for("the foot does not say what is out of reach", unreachable)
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
            assert second.dialog(PROTECTED) is None, "the popup opens offline"
            connected_again(second, relay)
            second.wait_for("the actions stay dimmed", lambda: offered(second, *actions), timeout=60)
            second.gone("Hors ligne")

        with second.step("the network is back: neither the foot nor the bar still says that a server is out of reach"):
            assert lost, "the foot never said it: this proves nothing"
            connected_again(second, relay)
            second.wait_for("the foot still says it", lambda: not unreachable(), timeout=60)
            second.gone("watches périmées", timeout=60)

        with second.step("the network goes under a popup: its button is dimmed with the reason, then is back"):
            connected_again(second, relay)
            second.open_object("Deployments", "web")
            second.wait_for("the restart is dimmed while connected", lambda: offered(second, "Redémarrer…"))
            before = restarted(cluster, "web")
            # Under a popup the tree has its words only. The dot of the foot stays in sight: green, then grey.
            dot = second.find("Connecté", role="section", whole=False).children[0].centre()
            act(second, "Redémarrer…")
            shown = second.popup(PROTECTED, "Redémarrer Deployment web")
            assert green(second.colours(*dot)), f"the dot of a connection is not green: {second.colours(*dot)}"
            relay.cut()
            second.wait_for("the dot does not say that the network is gone",
                            lambda: not green(second.colours(*dot)), timeout=90)
            second.wait_for("the popup can restart it without a network",
                            lambda: reason in dimmed(second, "Redémarrer"))
            assert second.dialog(PROTECTED), "the popup went with the network"
            second.shot("a popup without a network")
            relay.open()
            second.wait_for("its button stays dimmed", lambda: not dimmed(second, "Redémarrer"), timeout=90)
            cancel(second, shown)
            connected_again(second, relay)
            second.wait_for(lambda: f"the restart stays dimmed: {dimmed(second, 'Redémarrer…')!r}",
                            lambda: offered(second, "Redémarrer…"))
            assert restarted(cluster, "web") == before, "the restart was sent after all"
            second.wait_for("the foot still says it", lambda: not unreachable(), timeout=60)
            second.gone("watches périmées", timeout=60)

        with second.step("the network goes while a folder is on the page: it stays, and is not read again (F2)"):
            connected_again(second, relay)
            only_namespace(second, NAMESPACE)
            pod = cluster.kubectl("-n", NAMESPACE, "get", "pods", "-l", "app=web",
                                  "-o", "jsonpath={.items[0].metadata.name}")
            second.open_object("Pods", pod, "Fichiers")
            second.row("etc")
            assert dimmed(second, "Relire le dossier") == "", "dimmed while connected"
            relay.cut()
            second.wait_for("the folder can be read again without a network",
                            lambda: reason in dimmed(second, "Relire le dossier"), timeout=90)
            second.key("r")
            # The notice itself: the buttons say the reason too, and the badge of an old page moves some of them.
            second.wait_for("the key `r` says nothing", lambda: second.find(reason, role="status bar"))
            second.row("etc")

        with second.step("the network goes while a draft waits to be read again: the draft stays (L8)"):
            connected_again(second, relay)
            second.open_object("ConfigMaps", "shared")
            second.key("ctrl+e")
            edit_line(second, "main: blue", "main: green")
            cluster.kubectl("-n", NAMESPACE, "patch", "configmap", "shared", "--type=merge",
                            "-p", '{"data": {"other": "theirs again"}}')
            second.click("Vérifier…", role="push button")
            second.see("a changé depuis sa lecture")
            assert dimmed(second, "Recharger") == "", "dimmed while connected"
            relay.cut()
            second.wait_for("the draft can be dropped for nothing",
                            lambda: reason in dimmed(second, "Recharger"), timeout=90)
            second.click("Recharger", role="push button")
            assert "main: green" in field(second, "YAML").value, "the draft is lost"
            second.shot("a draft without a network")
            second.click("Annuler", role="push button")
            no_editor(second)


# --- the Pod that does not end ---------------------------------------------------------------------


def finalizer(window, cluster):
    def pod():
        return cluster.get("pod", "stuck", NAMESPACE)

    with window.step("two minutes later the finalizer is what keeps the Pod: take it away"):
        # The app says that it is stuck 2 minutes after the moment it had to be gone (B1).
        due = datetime.fromisoformat(pod()["metadata"]["deletionTimestamp"])
        while (datetime.now(UTC) - due).total_seconds() < 125:
            time.sleep(2)
        window.open_object("Pods", "stuck", "Pourquoi")
        window.see(f"Le finalizer {HOLD} retient stuck", timeout=60)
        window.shot("why a Pod does not end")
        facts = ("Retirer un finalizer : Pod stuck", HOLD, "Aucun autre finalizer : l'objet disparaît aussitôt",
                 "Un finalizer retiré ne se remet pas sur un objet en cours de suppression")
        window.click("Retirer ce finalizer…", role="push button")
        shown = window.popup(PROTECTED, *facts)
        window.shot("the popup of a finalizer")
        cancel(window, shown)
        assert pod()["metadata"]["finalizers"] == [HOLD], "Annuler took it away"
        window.click("Retirer ce finalizer…", role="push button")
        window.press("Retirer", within=window.popup(PROTECTED, *facts))
        window.see("Finalizer retiré : Pod stuck")
        cluster.wait("the Pod is still there", lambda: pod() is None)
        # The page of the Pod stays open: it says that the Pod is gone, its "Pourquoi" too (B1).
        window.see("stuck supprimé à ", GONE)
        window.gone("Lecture de ce qui le retient…")
        # The tree says it a moment before the screen does.
        time.sleep(SETTLE)


def forced(window, cluster):
    def pod():
        return cluster.get("pod", "left", NAMESPACE)

    with window.step("a Pod whose Node does not answer: force its delete, Annuler, then for good"):
        def ask():
            window.click("Forcer la suppression…", role="push button")
            return window.popup(PROTECTED, "Forcer la suppression de Pod left",
                                f"Le Node {SILENT} n'a pas dit que le Pod était arrêté",
                                "un StatefulSet pourrait en lancer un second", "Une suppression ne s'annule pas")

        window.open_object("Pods", "left", "Pourquoi")
        window.see(f"Le Node {SILENT} ne répond plus : rien ne dit que left est arrêté", timeout=60)
        shown = ask()
        window.shot("the popup of a forced delete")
        cancel(window, shown)
        assert pod(), "Annuler deleted it"
        window.press("Forcer la suppression", within=ask())
        cluster.wait("the Pod is still there", lambda: pod() is None)


def play(window, cluster):
    with window.step("prepare what the scenario changes"):
        prepare(window, cluster)
    deletes(window, cluster)
    edits(window, cluster)
    creates(window, cluster)
    workloads(window, cluster)
    node_and_secret(window, cluster)
    gone_meanwhile(window, cluster)
    dimmed_actions(window, cluster)
    finalizer(window, cluster)
    forced(window, cluster)
    # What is not in the namespace.
    for kind, name in (("clusterrole", "kd-win:odd"), ("node", SILENT), ("crd", "lamps.kd-win.test")):
        cluster.kubectl("delete", kind, name, "--ignore-not-found", check=False)
