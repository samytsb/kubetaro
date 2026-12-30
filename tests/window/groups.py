"""Several rows at once: the boxes, the bar under the list, and one popup for all of them (V10, L8).

Everything happens in `kd-win-groups`. A rule of admission, on this namespace only, says no to the
delete of one ConfigMap: that is how one object of a group is refused. It refuses another one with a
403, the answer that a missing right gives too.
"""

from cluster import BUSYBOX
from objects import PROTECTED, back_to_list, cancel, menu_items, no_menu, only_namespace
from window import clipboard, held

NAMESPACE = "kd-win-groups"
ALL = "Sélectionner toutes les lignes affichées"
LEAVES = ["leaf-1", "leaf-2", "leaf-3", "leaf-4"]
ALREADY = "1 objet ignoré : déjà "


# --- the helpers ----------------------------------------------------------------------------


def checked(window):
    """The names of the checked rows, in the order of the list."""
    return [node.name.removeprefix("Sélectionner ") for node in window.nodes()
            if node.role == "check box" and "checked" in node.states and node.name != ALL]


def checks(window, *names):
    """These rows are checked and no other; the bar is there when there is one."""
    window.wait_for(f"the checked rows are not {list(names)}", lambda: checked(window) == list(names))
    window.wait_for("the bar does not follow the checks", lambda: bool(names) == bool(
        window.find("Tout désélectionner", role="push button")))


def shown(window):
    """The names of the rows of the list."""
    return [row[0] for row in window.rows()]


def open_list(window, page):
    """A list without a check, whatever the step before left."""
    window.go(page)
    clear = window.find("Tout désélectionner", role="push button")
    if clear:
        window.click(clear)
    checks(window)


def box(window, *names):
    for name in names:
        window.click(f"Sélectionner {name}", role="check box")


def bar(window, label):
    """A button of the bar."""
    window.click(label, role="push button")


def ask(window, title, *names, facts=()):
    """The popup of the group, once it lists each of these objects."""
    return window.popup(title, *(f"{NAMESPACE}/{name}" for name in names), *facts)


# --- what the scenario needs ------------------------------------------------------------------


def config_map(name):
    return f"apiVersion: v1\nkind: ConfigMap\nmetadata: {{name: {name}}}\ndata: {{main: blue}}\n---\n"


def deployment(name, replicas):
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
      containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, "86400"]}}]
---"""


def cron_job(name, suspended):
    return f"""
apiVersion: batch/v1
kind: CronJob
metadata: {{name: {name}}}
spec:
  schedule: "0 3 1 1 *"
  suspend: {suspended}
  jobTemplate:
    spec:
      template:
        spec:
          restartPolicy: Never
          containers: [{{name: main, image: "{BUSYBOX}", command: ["true"]}}]
---"""


# For a delete the object is `oldObject`. Without a `reason` the API server answers 422, and 403 with this one.
RULE = f"""
apiVersion: admissionregistration.k8s.io/v1
kind: ValidatingAdmissionPolicy
metadata: {{name: {NAMESPACE}}}
spec:
  failurePolicy: Fail
  matchConstraints:
    resourceRules:
    - {{apiGroups: [""], apiVersions: [v1], operations: [DELETE], resources: [configmaps]}}
  validations:
  - {{expression: "oldObject.metadata.name != 'kept'", message: this one stays}}
  - {{expression: "oldObject.metadata.name != 'guarded'", message: this one is guarded, reason: Forbidden}}
---
apiVersion: admissionregistration.k8s.io/v1
kind: ValidatingAdmissionPolicyBinding
metadata: {{name: {NAMESPACE}}}
spec:
  policyName: {NAMESPACE}
  validationActions: [Deny]
  matchResources:
    namespaceSelector: {{matchLabels: {{kubernetes.io/metadata.name: {NAMESPACE}}}}}
"""


def prepare(window, cluster):
    maps = [*LEAVES, "old-1", "old-2", "old-3", "gone-1", "gone-2", "free-1", "free-2", "kept", "guarded"]
    apps = {"app-1": 1, "app-2": 1, "app-3": 2}
    jobs = {"tick-1": "false", "tick-2": "false", "tick-3": "true"}
    cluster.apply("".join([*map(config_map, maps), *(deployment(*app) for app in apps.items()),
                           *(cron_job(*job) for job in jobs.items())]), NAMESPACE)
    cluster.apply(RULE)
    for app in apps:
        cluster.ready("deployment", app, NAMESPACE)
    # The API server takes a rule in after a moment.
    cluster.wait("the rule lets a delete go", lambda: "deleted" not in cluster.kubectl(
        "-n", NAMESPACE, "delete", "configmap", "kept", "--dry-run=server", check=False))
    only_namespace(window, NAMESPACE)


# --- the checks ------------------------------------------------------------------------------


def check_rows(window):
    with window.step("check rows with the mouse: boxes, Ctrl+click, Shift+click, the cross"):
        open_list(window, "ConfigMaps")
        box(window, "leaf-1")
        window.see("1 ConfigMap sélectionné")
        box(window, "leaf-2")
        checks(window, "leaf-1", "leaf-2")
        window.see("2 ConfigMaps sélectionnés")
        assert not window.object(), "a box opens the page of its row"
        # A ConfigMap has nothing to restart nor to scale.
        for label in ("Redémarrer…", "Mettre à l'échelle…"):
            assert window.find(label, role="push button") is None, f"the bar offers {label}"
        with held("ctrl"):
            window.click(window.row("leaf-4"))
        checks(window, "leaf-1", "leaf-2", "leaf-4")
        with held("shift"):
            window.click(window.row("leaf-3"))
        checks(window, *LEAVES)
        window.shot("four rows checked and their bar")
        box(window, "leaf-2")
        checks(window, "leaf-1", "leaf-3", "leaf-4")
        assert not window.object(), "a click opened a page"
        bar(window, "Tout désélectionner")
        checks(window)

    with window.step("copy the names of the checked rows: one per line, in the order of the list"):
        open_list(window, "ConfigMaps")
        box(window, "leaf-3", "leaf-1")
        bar(window, "Copier les noms")
        window.see("2 noms copiés")
        checks(window, "leaf-1", "leaf-3")
        assert clipboard().splitlines() == ["leaf-1", "leaf-3"], f"the clipboard has {clipboard()!r}"

    with window.step("check rows at the keyboard: x, Shift+Down, Shift+Up, then Escape drops them"):
        open_list(window, "ConfigMaps")
        window.open_object("ConfigMaps", "leaf-1")
        back_to_list(window, "leaf-1")
        window.key("x")
        checks(window, "leaf-1")
        window.key("shift+Down", "shift+Down")
        checks(window, "leaf-1", "leaf-2", "leaf-3")
        window.key("shift+Up")
        checks(window, "leaf-1", "leaf-2")
        # The current row followed: `x` is about it.
        window.key("x")
        checks(window, "leaf-1")
        window.key("Escape")
        checks(window)

    with window.step("check every row that the filter shows: Ctrl+A, then the box of the header"):
        open_list(window, "ConfigMaps")
        window.key("slash")
        window.type("leaf")
        window.key("Return")
        window.wait_for("the filter does not filter", lambda: shown(window) == LEAVES)
        window.key("ctrl+a")
        checks(window, *LEAVES)
        assert "checked" in window.find(ALL, role="check box").states, "the box of the header does not say all"
        window.click(ALL, role="check box")
        checks(window)
        window.click(ALL, role="check box")
        checks(window, *LEAVES)
        # Another filter keeps the checks, and the bar says how many it hides.
        window.key("slash", "ctrl+a")
        window.type("leaf-1")
        window.key("Return")
        window.wait_for("the filter does not filter", lambda: shown(window) == ["leaf-1"])
        window.see("4 ConfigMaps sélectionnés", "dont 3 masqués par le filtre")
        window.shot("a filter hides checked rows")
        # Escape: the checks first, the filter after them.
        window.key("Escape")
        checks(window)
        assert shown(window) == ["leaf-1"], "one Escape dropped the filter too"
        window.key("Escape")
        window.wait_for("Escape keeps the filter", lambda: "old-1" in shown(window))
        checks(window)

    with window.step("the menu of a checked row is the one of the group, the menu of another row is its own"):
        open_list(window, "Deployments")
        box(window, "app-1", "app-2")
        window.click(window.row("app-1"), button=3)
        items = menu_items(window)
        assert items == ["Redémarrer…", "Mettre à l'échelle…", "Copier les noms", "Supprimer…"], items
        window.shot("the menu of a group")
        window.key("Escape")
        no_menu(window)
        window.click(window.row("app-3"), button=3)
        items = menu_items(window)
        assert "Copier le nom" in items and "Éditer" in items, items
        window.key("Escape")
        no_menu(window)
        checks(window, "app-1", "app-2")
        window.key("Escape")
        checks(window)


# --- the actions -------------------------------------------------------------------------------


def act_on_rows(window, cluster):
    def there(name):
        return cluster.get("configmap", name, NAMESPACE)

    def app(name):
        return cluster.get("deployment", name, NAMESPACE)["spec"]

    def restarted(name):
        return app(name)["template"]["metadata"].get("annotations", {}).get("kubectl.kubernetes.io/restartedAt")

    with window.step("delete three ConfigMaps: the popup lists them, Annuler, then for good"):
        old = ("old-1", "old-2", "old-3")
        title = "Supprimer 3 ConfigMaps"
        facts = [there(name)["metadata"]["uid"][:8] for name in old]
        facts += ["kind-kd-it", "kubernetes-admin", "Une suppression ne s'annule pas"]
        open_list(window, "ConfigMaps")
        box(window, *old)
        bar(window, "Supprimer…")
        asked = ask(window, title, *old, facts=facts)
        assert "leaf-1" not in asked.said(), "the popup lists a row that is not checked"
        window.shot("the popup of a group")
        cancel(window, asked)
        assert all(there(name) for name in old), "Annuler deleted one"
        checks(window, *old)
        bar(window, "Supprimer…")
        window.press("Supprimer", within=ask(window, title, *old))
        window.see("Suppression demandée : 3 ConfigMaps")
        window.closed(title)
        cluster.wait("one of them is still there", lambda: not any(there(name) for name in old))
        checks(window)
        assert there("leaf-1"), "a row that was not checked is deleted"

    with window.step("delete two ConfigMaps with the keyboard: x, Shift+Down, Ctrl+BackSpace, then Ctrl+Suppr"):
        title = "Supprimer 2 ConfigMaps"
        open_list(window, "ConfigMaps")
        window.open_object("ConfigMaps", "gone-1")
        back_to_list(window, "gone-1")
        window.key("x", "shift+Down")
        checks(window, "gone-1", "gone-2")
        window.key("ctrl+BackSpace")
        ask(window, title, "gone-1", "gone-2")
        # "Annuler" has the focus: Return cancels.
        window.key("Return")
        window.closed(title)
        assert there("gone-1") and there("gone-2"), "Return deleted them"
        window.key("ctrl+Delete")
        window.press("Supprimer", within=ask(window, title, "gone-1", "gone-2"))
        cluster.wait("one of them is still there", lambda: not (there("gone-1") or there("gone-2")))
        checks(window)

    with window.step("restart two Deployments of three"):
        title = "Redémarrer 2 Deployments"
        effect = "Les Pods sont remplacés selon la stratégie de mise à jour de chaque objet."
        open_list(window, "Deployments")
        box(window, "app-1", "app-2")
        bar(window, "Redémarrer…")
        cancel(window, ask(window, title, "app-1", "app-2", facts=[effect]))
        assert not restarted("app-1") and not restarted("app-2"), "Annuler restarted one"
        bar(window, "Redémarrer…")
        window.press("Redémarrer", within=ask(window, title, "app-1", "app-2"))
        window.see("Redémarrage demandé : 2 Deployments")
        cluster.wait("one of them is not restarted", lambda: restarted("app-1") and restarted("app-2"))
        assert not restarted("app-3"), "a row that was not checked is restarted"
        checks(window)

    with window.step("scale three Deployments to 2: the one that has 2 already is left out, and said"):
        first, title = "Mettre à l'échelle 3 Deployments", "Mettre à l'échelle 2 Deployments"
        open_list(window, "Deployments")
        box(window, "app-1", "app-2", "app-3")
        bar(window, "Mettre à l'échelle…")
        asked = window.popup(first, "Un nombre de 0 à 1000")
        go_on = window.find("Continuer…", role="push button", within=asked)
        assert "disabled" in go_on.states, "it goes on without a number"
        window.type("2")
        window.press("Continuer…", within=asked)
        asked = ask(window, title, "app-1", "app-2", "app-3",
                    facts=["1 → 2", f"{ALREADY}à ce nombre de réplicas"])
        window.shot("the popup of a group with one left out")
        assert [app(name)["replicas"] for name in ("app-1", "app-2")] == [1, 1], "scaled before the popup"
        window.press("Mettre à l'échelle", within=asked)
        window.see("Mise à l'échelle demandée : 2 Deployments à 2")
        cluster.wait("one of them has not 2 replicas",
                     lambda: all(app(name)["replicas"] == 2 for name in ("app-1", "app-2", "app-3")))

    with window.step("suspend three CronJobs, one of them suspended already"):
        title = "Suspendre 2 CronJobs"
        open_list(window, "CronJobs")
        box(window, "tick-1", "tick-2", "tick-3")
        bar(window, "Suspendre…")
        window.press("Suspendre", within=ask(window, title, "tick-1", "tick-2", facts=[f"{ALREADY}suspendu"]))
        window.see("Suspension acceptée : 2 CronJobs")
        cluster.wait("one of them is not suspended", lambda: all(
            cluster.get("cronjob", name, NAMESPACE)["spec"]["suspend"] for name in ("tick-1", "tick-2")))

    with window.step("delete three ConfigMaps, one of them refused: said with its reason, and still checked"):
        title, result = "Supprimer 3 ConfigMaps", "2 acceptés sur 3"
        open_list(window, "ConfigMaps")
        box(window, "free-1", "free-2", "kept")
        bar(window, "Supprimer…")
        window.press("Supprimer", within=ask(window, title, "free-1", "free-2", "kept"))
        told = window.popup(result, title, "1 refusé : Échec de la suppression (HTTP 422)", "kept",
                            "Réponse du cluster : ", "this one stays", "Ce qui n'a pas été accepté reste sélectionné")
        window.shot("a group with one refused")
        assert "free-1" not in told.said(), "it says that free-1 is refused"
        window.press("Fermer", within=told)
        window.closed(result)
        cluster.wait("free-1 or free-2 is still there", lambda: not (there("free-1") or there("free-2")))
        assert there("kept"), "the refused one is gone"
        checks(window, "kept")
        window.see("1 ConfigMap sélectionné")
        window.shot("the refused one is still checked")
        # One checked row: the popup is the one of a single object.
        bar(window, "Supprimer…")
        cancel(window, window.popup(PROTECTED, "Supprimer ConfigMap kept"))
        checks(window, "kept")
        window.key("Escape")
        checks(window)

    with window.step("delete a ConfigMap that a rule refuses with a 403: the cluster says no, no right is missing"):
        window.open_object("ConfigMaps", "guarded")
        window.click("Supprimer…", role="push button", whole=False)
        window.press("Supprimer", within=window.popup(PROTECTED, "Supprimer ConfigMap guarded"))
        window.see(f"Échec de la suppression de ConfigMap {NAMESPACE}/guarded (HTTP 403)",
                   "Réponse du cluster : ", "this one is guarded")
        window.shot("a 403 that is no missing right")
        assert "auth can-i" not in window.said(), "it says that a right is missing"
        assert there("guarded"), "it is deleted"
        # What it said stays until somebody closes it, also when a copy has its own word to say.
        window.click("Plus d'actions", role="push button")
        window.click("Copier le nom")
        window.see("Copié dans le presse-papiers", "this one is guarded")
        window.shot("the refusal stays over what a copy says")
        window.click("Fermer", role="push button")
        window.gone("this one is guarded")


def play(window, cluster):
    try:
        with window.step("prepare several objects of each kind"):
            prepare(window, cluster)
        check_rows(window)
        act_on_rows(window, cluster)
    finally:
        # The rule is an object of the whole cluster.
        for kind in ("validatingadmissionpolicybinding", "validatingadmissionpolicy"):
            cluster.kubectl("delete", kind, NAMESPACE, "--ignore-not-found", check=False)
