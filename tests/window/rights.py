"""Who can do what in the cluster (Q1 to Q8), then the same app in the hands of a small account.

The rights of the scenario are in `kd-win-rights`. The small account is the one of the fixtures
(`kd-it-restricted.kubeconfig`): it reads the Pods and the ExternalSecrets of `kd-it-app`, and
nothing else. `clusters.py` takes its helpers here.
"""

import contextlib
import os
import pathlib
import re
import subprocess
import tempfile
import time
from unittest import mock

from cluster import BUSYBOX, Cluster
from window import FIELDS, Failed, clipboard, open_app

NAMESPACE = "kd-win-rights"
PAGE = "Droits d'accès"
WHO, ACCOUNT = "Qui a ce droit", "Les droits d'un compte"
ROBOT = f"system:serviceaccount:{NAMESPACE}:robot"
RUNNER = f"system:serviceaccount:{NAMESPACE}:runner"

# The small account, and what it sees.
SMALL = "system:serviceaccount:kd-it-app:kd-it-reader"
SMALL_NAMESPACE = "kd-it-app"
POD = "running"

# The button of an action, and "Ses droits", ignore the mouse for 500 ms after what they are on opened.
GUARD = 0.7


# --- the helpers ----------------------------------------------------------------------------


def second_app(window, name, *arguments, programs=None):
    """The app once more, over the first window, with folders of its own: one app runs for one
    folder of settings. Its steps go in the report of the first. `programs`: a folder of programs
    that come before the ones of the system."""
    own = pathlib.Path(tempfile.mkdtemp(prefix=f"kd-win-{name}-"))
    told = {f"XDG_{folder}_HOME": str(own / folder.lower()) for folder in ("CONFIG", "DATA", "STATE", "CACHE")}
    if programs:
        told["PATH"] = f"{programs}:{os.environ['PATH']}"
    with mock.patch.dict(os.environ, told):
        other = open_app(window.app.args[0], window.out / name, *arguments,
                         "--lang", "fr", "--window-bounds", "0,0,1440,900")
    # The numbers of the pictures of the two windows must not meet.
    other.out, other.steps, other.pictures = window.out, window.steps, 500
    return other


def close_app(other, window):
    other.app.terminate()
    with contextlib.suppress(subprocess.TimeoutExpired):
        other.app.wait(10)
    window.front()


def tipped(window, tip, role="push button"):
    """The element whose tooltip is `tip`: its name alone does not tell which one it is."""
    return window.wait_for(f"nothing with the tooltip {tip!r}", lambda: next(
        (node for node in window.nodes() if node.tip == tip and node.role == role and node.shown()), None))


def starts(text):
    """The name of an element that says more after `text`."""
    return re.compile(rf"^{re.escape(text)}(\W|$)")


def token(window, name):
    """The filter `name` of the page, with what it holds: "Namespace tous"."""
    return window.wait_for(f"no filter {name!r}", lambda: window.find(starts(name), role="combo box"))


def pick(window, name, typed, option):
    """Picks `option` in the filter `name`: its field has the keys as soon as it opens."""
    window.click(token(window, name))
    window.type(typed)
    window.click(starts(option), role="list item")


def only_namespace(window, namespace):
    """The page keeps to this namespace. A second click on it would take it off."""
    if token(window, "Namespace").name == f"Namespace {namespace}":
        return
    pick(window, "Namespace", namespace, namespace)
    window.key("Escape")
    window.wait_for(f"the filter does not say {namespace}",
                    lambda: window.find(starts(f"Namespace {namespace}"), role="combo box"))


def every_namespace(window):
    button = window.find(re.compile("^Retirer le filtre Namespace"), role="push button")
    if button:
        window.click(button)
    window.wait_for("a namespace is still picked", lambda: window.find("Namespace tous", role="combo box"))


def dialog(window, title):
    """The popup named `title`, or None: its title is a heading right inside it."""
    heading = window.find(title, role="heading")
    return heading.parent if heading else None


def popup(window, title, *facts):
    """The popup `title`, once it says each of `facts` and its buttons answer (L8)."""
    shown = window.wait_for(f"no popup {title!r}", lambda: dialog(window, title))
    window.see(*facts)
    time.sleep(GUARD)
    return shown


def no_popup(window, title):
    window.wait_for(f"the popup {title!r} stays open", lambda: dialog(window, title) is None)


def open_object(window, page, name):
    """The page of an object, from its row in the list (V4)."""
    window.go(page)
    window.click(window.row(name))
    window.wait_for(f"the page of {name} does not open", lambda: window.find(name, role="heading"))
    time.sleep(GUARD)


# --- the page ---------------------------------------------------------------------------------


def selected(window, tab):
    window.wait_for(f"the tab {tab!r} is not the one shown", lambda: any(
        node.name.startswith(tab) and node.role == "page tab" and "selected" in node.states
        for node in window.nodes()))


def line(window, name):
    """The line of an account or of a right, or None. Its name goes on with the rest of the line."""
    return window.find(starts(name), role="list item")


def there(window, *names):
    for name in names:
        window.wait_for(f"no line {name!r}", lambda name=name: line(window, name))


def not_there(window, *names):
    for name in names:
        assert line(window, name) is None, f"{name!r} has a line"


def service_accounts(window, count):
    """The title over the ServiceAccounts of the answer has their number."""
    window.wait_for(f"the page does not count {count} ServiceAccounts", lambda: window.find(
        re.compile(rf"^ServiceAccounts ?{count}$"), role="heading"))


def is_open(window, fold):
    button = window.find(fold, role="push button")
    return button is not None and "expanded" in button.states


def pressed(window, question):
    def look():
        button = window.find(question, role="toggle button")
        return button is not None and "pressed" in button.states
    window.wait_for(f"{question!r} is not the question", look)


def ask(window, question):
    """Who has this right, in the namespace of the scenario."""
    window.go(PAGE)
    only_namespace(window, NAMESPACE)
    window.click(question, role="toggle button")
    pressed(window, question)


def rights_of(window, typed, option, says):
    """The rights of an account, from the keyboard: the second tab, then the field of the accounts."""
    window.go(PAGE)
    window.key("2")
    selected(window, ACCOUNT)
    window.key("slash")
    window.type(typed)
    window.click(starts(option), role="list item")
    window.wait_for(f"the page is not about {says!r}", lambda: window.find(says, role="combo box"))


def opened(window):
    """The name of the account that the second tab is about, without what it is: "Utilisateur marie"."""
    selected(window, ACCOUNT)
    shown = window.wait_for("the page is about no account", lambda: window.find(
        re.compile("^(Utilisateur|Groupe|ServiceAccount) "), role="combo box"))
    return shown.name.split(" ", 1)[1]


def can(cluster, account, verb, resource, *more, namespace=NAMESPACE):
    """What the API server says itself: the page has to say the same."""
    said = cluster.kubectl("auth", "can-i", verb, resource, "-n", namespace, "--as", account, *more, check=False)
    return said.startswith("yes")


# --- the rights of the scenario ---------------------------------------------------------------


def role(name, rules):
    return f"""
apiVersion: rbac.authorization.k8s.io/v1
kind: Role
metadata: {{name: {name}}}
rules:
{rules}
---"""


def binding(name, of_role, kind, who):
    of = f"namespace: {NAMESPACE}" if kind == "ServiceAccount" else "apiGroup: rbac.authorization.k8s.io"
    return f"""
apiVersion: rbac.authorization.k8s.io/v1
kind: RoleBinding
metadata: {{name: {name}}}
roleRef: {{apiGroup: rbac.authorization.k8s.io, kind: Role, name: {of_role}}}
subjects: [{{kind: {kind}, name: {who}, {of}}}]
---"""


def account(name):
    return f"""
apiVersion: v1
kind: ServiceAccount
metadata: {{name: {name}}}
---"""


RIGHTS = "".join([
    account("robot"),
    account("runner"),
    role("read-secrets", '- {apiGroups: [""], resources: [secrets], verbs: [get, list]}'),
    role("one-secret", '- {apiGroups: [""], resources: [secrets], resourceNames: [db], verbs: [get]}'),
    role("run-pods", '- {apiGroups: [""], resources: [pods, pods/exec], verbs: [create]}'),
    role("clean-pods", '- {apiGroups: [""], resources: [pods], verbs: [get, delete]}'),
    binding("robot-reads", "read-secrets", "ServiceAccount", "robot"),
    binding("people-read", "read-secrets", "User", "marie"),
    binding("paul-reads-one", "one-secret", "User", "paul"),
    binding("runner-runs", "run-pods", "ServiceAccount", "runner"),
    binding("support-cleans", "clean-pods", "Group", "support"),
    # Its role does not exist: it gives nothing (Q5).
    binding("lost", "gone", "ServiceAccount", "robot"),
])

WEB = f"""
apiVersion: v1
kind: Pod
metadata: {{name: web}}
spec:
  serviceAccountName: robot
  terminationGracePeriodSeconds: 0
  containers: [{{name: main, image: "{BUSYBOX}", command: [sleep, "86400"]}}]
"""


# --- the questions ----------------------------------------------------------------------------


def questions(window, cluster):
    with window.step("ask who can read the Secrets of a namespace"):
        ask(window, "Lire les Secrets")
        selected(window, WHO)
        window.see(f"lire les Secrets de {NAMESPACE}", "Lu à ")
        there(window, f"{NAMESPACE} / robot", "marie", "paul")
        # One Secret only, and the page says which one.
        assert "seulement db" in line(window, "paul").name, line(window, "paul")
        assert "get list" in line(window, "marie").name.replace(",", ""), line(window, "marie")
        # `runner` cannot read them itself: it is not among those who can (Q3).
        not_there(window, f"{NAMESPACE} / runner", "support")
        window.see("Seul le RBAC est lu", "Le cluster ne connaît pas les membres d'un groupe")
        # The cluster says the same.
        assert can(cluster, ROBOT, "get", "secrets") and can(cluster, "marie", "list", "secrets")
        assert not can(cluster, RUNNER, "get", "secrets") and not can(cluster, "paul", "get", "secrets")
        assert can(cluster, "paul", "get", "secrets/db")

    with window.step("unfold those who can reach the Secrets through a Pod"):
        ask(window, "Lire les Secrets")
        by_pod = window.click(re.compile(r"^Par un Pod, \d+ compte"), role="push button")
        assert "créer des Pods ou y ouvrir un shell permet d'atteindre ces Secrets" in by_pod.name, by_pod
        there(window, f"{NAMESPACE} / runner")
        window.click(by_pod.name, role="push button")
        window.wait_for("the line of runner stays", lambda: line(window, f"{NAMESPACE} / runner") is None)
        assert can(cluster, RUNNER, "create", "pods")

    with window.step("go through the ready questions with the key N"):
        ask(window, "Ouvrir un shell")
        window.see(f"ouvrir un shell dans {NAMESPACE}")
        there(window, f"{NAMESPACE} / runner")
        not_there(window, f"{NAMESPACE} / robot", "marie")
        window.key("n")
        pressed(window, "Supprimer")
        window.see(f"supprimer des Pods, des workloads ou des volumes dans {NAMESPACE}")
        there(window, "support")
        not_there(window, f"{NAMESPACE} / runner", "marie")
        for question, says in [("Changer les droits", "changer les droits"), ("Tout faire", "tout faire")]:
            window.key("n")
            pressed(window, question)
            window.see(f"{says} dans {NAMESPACE}")
            not_there(window, "support", "marie", f"{NAMESPACE} / robot")

    with window.step("ask another right: a verb and a resource from the lists"):
        ask(window, "Autre…")
        pick(window, "Verbe", "delete", "delete")
        token(window, "Verbe delete")
        pick(window, "Ressource", "pods", "pods")
        token(window, "Ressource pods")
        window.see(f"supprimer des Pods dans {NAMESPACE}")
        there(window, "support")
        not_there(window, "marie", f"{NAMESPACE} / runner")

    with window.step("ask about a resource the cluster does not have, then about a URL, with the key /"):
        ask(window, "Autre…")
        # The entry of the page gives it the keys; the question stays.
        window.go(PAGE)
        pressed(window, "Autre…")
        window.key("slash")
        window.type("widgets")
        window.click(starts("widgets"), role="list item")
        window.see("widgets n'est pas une ressource que l'app connaît sur ce cluster")
        pick(window, "Verbe", "get", "get")
        pick(window, "Ressource", "/metrics", "/metrics")
        window.see("lire /metrics")
        window.gone("widgets n'est pas une ressource")

    with window.step("walk the answer at the keyboard, open the account of a line, and come back on it"):
        ask(window, "Lire les Secrets")
        there(window, "marie", "paul")
        window.go(PAGE)
        second = [node.name for node in window.nodes() if node.role == "list item" and node.shown()][1]
        window.key("Home", "j", "Return")
        assert second.startswith(opened(window)), (second, opened(window))
        window.key("ctrl+bracketleft")
        selected(window, WHO)
        # The line somebody left from is still the current one.
        window.key("Return")
        assert second.startswith(opened(window)), (second, opened(window))
        window.key("ctrl+bracketleft")
        selected(window, WHO)

    with window.step("fold and unfold the last line with the arrows"):
        ask(window, "Lire les Secrets")
        window.go(PAGE)
        last = re.compile(r"^Comptes de Kubernetes, \d+")
        window.wait_for("no line of the accounts of Kubernetes", lambda: window.find(last, role="push button"))
        assert not is_open(window, last), "it is unfolded at first"
        window.key("End", "Right")
        window.wait_for("the line does not unfold", lambda: is_open(window, last))
        window.key("Left")
        window.wait_for("the line does not fold", lambda: not is_open(window, last))


# --- one account --------------------------------------------------------------------------------


def accounts(window, cluster):
    with window.step("click an account to see its rights, and a binding that gives nothing"):
        ask(window, "Lire les Secrets")
        there(window, f"{NAMESPACE} / robot")
        window.click(line(window, f"{NAMESPACE} / robot"))
        selected(window, ACCOUNT)
        token(window, f"ServiceAccount {NAMESPACE} / robot")
        window.see(f"Dans {NAMESPACE}, robot peut lire les Secrets", "Utilisé par 1 Pod")
        there(window, "Lire les Secrets")
        assert "gone" not in window.said(), "the missing role shows before its line is unfolded"
        window.click(re.compile("^1 binding ne donne rien"), role="push button")
        window.see("le rôle n'existe pas", "gone", "lost")

    with window.step("pick an account by hand: one that opens shells, then one that nobody named"):
        rights_of(window, f"{NAMESPACE}/runner", f"{NAMESPACE} / runner", f"ServiceAccount {NAMESPACE} / runner")
        window.see(f"Dans {NAMESPACE}, runner peut ", "ouvrir un shell dans les Pods", "créer des Pods")
        there(window, "Ouvrir un shell dans les Pods", "Créer des Pods")
        window.see("Qui crée des Pods, ou y ouvre un shell, atteint aussi les Secrets", "Utilisé par aucun Pod")
        rights_of(window, f"{NAMESPACE}/nobody", f"{NAMESPACE} / nobody", f"ServiceAccount {NAMESPACE} / nobody")
        window.see("nobody n'a aucun droit")

    with window.step("add a group to a user: the cluster does not know the groups"):
        rights_of(window, "marie", "marie", "Utilisateur marie")
        window.see(f"Dans {NAMESPACE}, marie peut lire les Secrets",
                   "Le cluster ne connaît pas les groupes d'un utilisateur")
        assert "par le groupe support" not in window.said()
        pick(window, "Ses groupes", "support", "support")
        window.key("Escape")
        token(window, "Ses groupes support")
        window.see("par le groupe support")
        assert not can(cluster, "marie", "delete", "pods")
        assert can(cluster, "marie", "delete", "pods", "--as-group", "support")

    with window.step("see your own rights"):
        window.go(PAGE)
        window.click(ACCOUNT, role="page tab", whole=False)
        window.key("slash")
        window.type("Vous")
        window.click(starts("Vous kubernetes-admin"), role="list item")
        token(window, "Vous kubernetes-admin")
        window.see("kubernetes-admin peut", "tout faire")


# --- the raw rules, and the links ------------------------------------------------------------------


def raw_rules(window, cluster):
    with window.step("open the role that gives a right: its rules, then its YAML"):
        ask(window, "Lire les Secrets")
        window.click(tipped(window, "Role read-secrets"))
        window.wait_for("the role does not open", lambda: window.find("read-secrets", role="heading"))
        window.see("Règles")
        window.wait_for("the rule is not in the table",
                        lambda: any("secrets" in row and "get, list" in row for row in window.rows()))
        window.click("YAML", role="page tab", whole=False)
        window.see("apiGroups:", "rules:", NAMESPACE)
        # Escape goes back to the list of its kind, on its row (V4), then the history to the answer (K4).
        window.key("Escape")
        window.wait_for("the page of the role stays", lambda: not window.object())
        assert window.heading() == "Roles", window.heading()
        assert "selected" in window.row("read-secrets").states, "the row of the role is not selected"
        window.key("ctrl+bracketleft")
        selected(window, WHO)
        there(window, "marie")

    with window.step("open the binding that gives a right: who it names"):
        ask(window, "Lire les Secrets")
        window.click("people-read", role="push button")
        window.wait_for("the binding does not open", lambda: window.find("people-read", role="heading"))
        window.see("Sujets")
        window.wait_for("marie is not among those it names", lambda: any("marie" in row for row in window.rows()))
        # Nobody saw the list of the bindings: one step back in the history is the answer (Q1, K4).
        window.key("ctrl+bracketleft")
        window.wait_for("the answer does not come back", lambda: window.heading() == PAGE)
        selected(window, WHO)
        there(window, "marie")

    with window.step("the rights of the ServiceAccount of a Pod, from the page of the Pod"):
        open_object(window, "Pods", "web")
        window.click(tipped(window, "Ce que le ServiceAccount robot peut faire"))
        window.wait_for("the page of the rights does not open", lambda: window.heading() == PAGE)
        token(window, f"ServiceAccount {NAMESPACE} / robot")
        window.see(f"Dans {NAMESPACE}, robot peut lire les Secrets")
        window.key("ctrl+bracketleft")
        window.wait_for("the page of the Pod does not come back", lambda: window.find("web", role="heading"))

    with window.step("the rights of a ServiceAccount, from its own page"):
        open_object(window, "ServiceAccounts", "runner")
        window.click(tipped(window, "Ce que le ServiceAccount runner peut faire"))
        window.wait_for("the page of the rights does not open", lambda: window.heading() == PAGE)
        token(window, f"ServiceAccount {NAMESPACE} / runner")
        window.see("ouvrir un shell dans les Pods")

    with window.step("a new binding shows once the roles are read again"):
        ask(window, "Lire les Secrets")
        there(window, f"{NAMESPACE} / robot")
        service_accounts(window, 1)
        late = account("latecomer") + binding("late-reads", "read-secrets", "ServiceAccount", "latecomer")
        cluster.apply(late, NAMESPACE)
        window.click("Actualiser", role="push button")
        there(window, f"{NAMESPACE} / latecomer")
        service_accounts(window, 2)

    with window.step("the lists of the roles and of the bindings"):
        window.go("Roles")
        window.row("read-secrets")
        names = {row[0] for row in window.rows() if row}
        assert {"read-secrets", "one-secret", "run-pods", "clean-pods"} <= names, names
        window.go("RoleBindings")
        window.wait_for("the row of lost does not say its role", lambda: "gone" in " ".join(
            next((row for row in window.rows() if row and row[0] == "lost"), [])))


# --- the same app, with an account that may do little ------------------------------------------------

# A page of the sidebar, and what it asks the cluster for.
REFUSED = {
    "Nodes": "nodes",
    "Deployments": "deployments",
    "CronJobs": "cronjobs",
    "ConfigMaps": "configmaps",
    "Secrets": "secrets",
    "Services": "services",
    "PersistentVolumeClaims": "persistentvolumeclaims",
    "ClusterRoles": "clusterroles",
}
# The pages that put several lists together.
OTHERS = ["Problèmes", "Ce qui a changé", "Dimensionnement", "Qui peut parler à qui"]
PROTECTED = "Action protégée sur kind-kd-it"


def what_it_sees(small, reader):
    with small.step("a small account: the overview says who you are and what it could not read"):
        small.see("Vous n'avez pas le droit de lister les Nodes", "kubectl auth can-i list nodes", timeout=60)
        small.wait_for("the foot does not name the account", lambda: SMALL in small.said(sidebar=True))

    with small.step("a small account: only the Pods it may read, why, and the command to check it"):
        small.go("Pods")
        small.row(POD, timeout=60)
        seen = {(row[1], row[0]) for row in small.rows() if len(row) > 1}
        assert {namespace for namespace, _ in seen} == {SMALL_NAMESPACE}, seen
        there_are = reader.kubectl("get", "pods", "-n", SMALL_NAMESPACE, "-o", "name").split()
        assert len(seen) == len(there_are), (seen, there_are)
        small.see("Vue limitée à 1 namespace (droits)", "Accès refusé (403) : list, watch pods sur tout le cluster",
                  "à demander à un admin")
        small.click("Copier la commande", role="push button")
        command = clipboard().strip()
        assert command == "kubectl auth can-i list pods --all-namespaces --context=kind-kd-it", command
        # What the page gives to an admin is true.
        assert reader.kubectl("auth", "can-i", "list", "pods", "--all-namespaces", check=False).startswith("no")

    with small.step("a small account: the ExternalSecrets, and the stores it cannot read"):
        entry = re.compile(r"^External Secrets( [\d\s]+)?$")
        if small.find(entry, role="link") is None:
            small.click(re.compile(r"^external-secrets\.io( [\d\s]+)?$"), role="push button")
        small.go("External Secrets")
        small.wait_for("no ExternalSecret of its namespace", lambda: any(
            len(row) > 1 and SMALL_NAMESPACE in row for row in small.rows()))
        small.see("Vue limitée à 1 namespace (droits)", "non lisible : droits insuffisants")

    for page, plural in REFUSED.items():
        with small.step(f"a small account: {page} is refused, and says so"):
            small.go(page)
            small.see(f"Vue limitée : list refusé sur {plural}", f"kubectl auth can-i list {plural}")
            assert not any(small.rows()), small.rows()

    with small.step("a small account: a list in the namespace it knows is refused too, with its own command"):
        small.go("Deployments")
        only_namespace(small, SMALL_NAMESPACE)
        small.see(f"kubectl auth can-i list deployments --namespace {SMALL_NAMESPACE} --context=kind-kd-it")
        assert small.find("Copier la commande", role="push button"), "the command cannot be copied"
        small.gone("dans tous les namespaces")
        every_namespace(small)

    with small.step("a small account: a list that is refused does not say that it is loading"):
        small.go("Nodes")
        small.see("Vue limitée : list refusé sur nodes")
        # Nothing will come: neither the word nor the lines of a list that is on its way.
        small.gone("Chargement…", timeout=5)

    with small.step("a small account: a refused list opened again gives the same reason"):
        small.go("Nodes")
        small.see("Vue limitée : list refusé sur nodes")
        small.go("Pods")
        small.go("Nodes")
        small.see("Vue limitée : list refusé sur nodes")
        # The server refused the list. It never said that it has no columns for the Nodes.
        assert "(406)" not in small.said(), "the page says that the server does not give the columns"

    for page in OTHERS:
        with small.step(f"a small account: {page} opens"):
            small.go(page)
            if page == "Problèmes":
                # The Pods it reads have problems: the page still finds them.
                small.see("ne peut pas télécharger son image", SMALL_NAMESPACE)

    with small.step("a small account: Problèmes does not say that there is no warning, it cannot read them"):
        may = reader.kubectl("auth", "can-i", "list", "events", "-n", SMALL_NAMESPACE, check=False)
        assert may.startswith("no"), f"the small account may list the Events: {may}"
        small.go("Problèmes")
        small.see("Événements récents")
        small.gone("Aucun avertissement récent", timeout=5)
        small.see("Impossible de lire les Events : accès refusé")

    with small.step("a small account: the page of the rights never says that nobody has a right"):
        small.go(PAGE)
        small.see("Réponse incomplète", "ne peut pas lister les ClusterRoleBindings (403)",
                  "Aucun compte trouvé qui peut lire les Secrets d'au moins un namespace, "
                  "mais la réponse est incomplète")
        assert "Personne ne peut" not in small.said(), "it says nobody can, and it does not know"
        small.key("2")
        token(small, "Vous kd-it-app / kd-it-reader")
        small.see("Aucun droit sensible trouvé pour kd-it-reader, mais la réponse est incomplète")


def what_it_tries(small, cluster):
    """Actions on a Pod of the fixtures: each one is sure to be refused, or it is not tried."""

    def refused(verb, *more):
        if can(cluster, SMALL, verb, "pods", *more, namespace=SMALL_NAMESPACE):
            raise Failed(f"the small account can {verb} pods {more}: the step would change the fixtures")

    def state():
        found = cluster.get("pod", POD, SMALL_NAMESPACE)
        return found["metadata"]["uid"], found["metadata"].get("deletionTimestamp"), found["metadata"]["labels"]

    before = state()

    with small.step("a small account: the logs of a Pod are refused"):
        refused("get", "--subresource", "log")
        open_object(small, "Pods", POD)
        small.click("Logs", role="page tab", whole=False)
        small.see("Accès refusé (403)", "pods/log",
                  f"kubectl auth can-i get pods --namespace={SMALL_NAMESPACE} --context=kind-kd-it --subresource=log")

    with small.step("a small account: a shell is refused, and the app says which right is missing"):
        refused("create", "--subresource", "exec")
        open_object(small, "Pods", POD)
        small.click("Shell", role="push button", whole=False)
        # The container first, even when there is one only, then the popup (T1).
        title = small.wait_for("no list of the containers", lambda: small.find(
            f"Shell {SMALL_NAMESPACE}/{POD}", role="heading"))
        small.click("app", role="list item", within=title.parent)
        shown = popup(small, PROTECTED, "Ouvrir un shell", "dans le conteneur app", f"{SMALL_NAMESPACE}/{POD}", SMALL)
        small.click("Ouvrir le shell", role="push button", within=shown)
        no_popup(small, PROTECTED)
        small.see("Ce compte ne peut pas ouvrir de shell ici depuis l'app (403)", "pods/exec")
        small.click(re.compile(f"^Fermer {POD}"), role="push button")
        small.gone("Ce compte ne peut pas ouvrir de shell")

    with small.step("a small account: a change of the YAML is refused, and nothing is written"):
        refused("patch")
        open_object(small, "Pods", POD)
        small.key("ctrl+e")
        small.wait_for("the editor does not have the keys", lambda: any(
            node.name == "YAML" and node.role in FIELDS and "focused" in node.states for node in small.nodes()))
        small.key("ctrl+Home")
        small.type("witness: here")
        # A line break in `type` is lost: the key is pressed.
        small.key("Return")
        small.click("Vérifier…", role="push button")
        small.see(f"Modification de Pod {SMALL_NAMESPACE}/{POD} refusée (403)",
                  "Vérifier les droits avec kubectl auth can-i patch")
        assert dialog(small, PROTECTED) is None, "the popup opens for a change that is refused"
        small.click("Annuler", role="push button")
        small.wait_for("the editor stays open", lambda: not any(
            node.name == "YAML" and node.role in FIELDS for node in small.nodes()))
        assert state() == before, "the Pod changed"

    with small.step("a small account: delete a Pod, cancel, then confirm: the cluster refuses"):
        refused("delete")
        small.go("Pods")
        small.click(small.row(POD), button=3)
        small.click("Supprimer…", role="menu item", whole=False)
        shown = popup(small, PROTECTED, f"Supprimer Pod {POD}", SMALL_NAMESPACE, SMALL)
        small.click("Annuler", role="push button", within=shown)
        no_popup(small, PROTECTED)
        assert f"Suppression de Pod {SMALL_NAMESPACE}/{POD} refusée" not in small.said(), "Annuler asked the cluster"
        small.click(small.row(POD), button=3)
        small.click("Supprimer…", role="menu item", whole=False)
        shown = popup(small, PROTECTED, f"Supprimer Pod {POD}")
        small.click("Supprimer", role="push button", within=shown)
        small.see(f"Suppression de Pod {SMALL_NAMESPACE}/{POD} refusée (403)", "kubectl auth can-i delete pods")
        small.shot("a delete that the cluster refuses")
        small.row(POD)
        assert state() == before, "the Pod changed"


def play(window, cluster):
    with window.step("prepare the rights of a few accounts"):
        cluster.apply(RIGHTS + WEB, NAMESPACE)
        cluster.kubectl("-n", NAMESPACE, "wait", "--for=condition=Ready", "pod/web", "--timeout=90s")
        # The filter of the namespaces offers it once the app knows it.
        window.go("Namespaces")
        window.row(NAMESPACE)
    questions(window, cluster)
    accounts(window, cluster)
    raw_rules(window, cluster)

    restricted = str(pathlib.Path(cluster.kubeconfig).parent / "kd-it-restricted.kubeconfig")
    small = None
    try:
        with window.step("open the app with an account that may do little"):
            small = second_app(window, "small-account", "--kubeconfig", restricted, "--context", cluster.context)
        if small:
            what_it_sees(small, Cluster(restricted, cluster.context))
            what_it_tries(small, cluster)
    finally:
        if small:
            close_app(small, window)
