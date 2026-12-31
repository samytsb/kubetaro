"""Who can do what in the cluster (Q1 to Q8), then the same app in the hands of a small account.

The rights of the scenario are in `kd-win-rights`. The small account is the one of the fixtures
(`kd-it-restricted.kubeconfig`): it reads the Pods and the ExternalSecrets of `kd-it-app`, and
nothing else. Last, the app stays open while one account after the other signs in. `clusters.py`
takes some of its helpers here.
"""

import json
import pathlib
import re
import shutil
import tempfile
import time

from cluster import BUSYBOX, Cluster
from looks import speak
from objects import paste
from second import second_app
from window import FIELDS, Failed, clipboard, put_clipboard

NAMESPACE = "kd-win-rights"
# Its quota has no room for one more ConfigMap.
FULL = "kd-win-rights-full"
PAGE = "Droits d'accès"
WHO, ACCOUNT = "Qui a ce droit", "Les droits d'un compte"
ROBOT = f"system:serviceaccount:{NAMESPACE}:robot"
RUNNER = f"system:serviceaccount:{NAMESPACE}:runner"

# The small account, and what it sees.
SMALL = "system:serviceaccount:kd-it-app:kd-it-reader"
SMALL_NAMESPACE = "kd-it-app"
POD = "running"


# --- the helpers ----------------------------------------------------------------------------


def is_now(window, state, name, **where):
    """The element `name` (see `find`) is there, and is "selected", "pressed", "expanded" or "focused"."""
    node = window.find(name, **where)
    return node is not None and state in node.states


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


# --- the page ---------------------------------------------------------------------------------


def selected(window, tab):
    window.wait_for(f"the tab {tab!r} is not the one shown",
                    lambda: is_now(window, "selected", tab, role="page tab", whole=False))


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


def pressed(window, question):
    window.wait_for(f"{question!r} is not the question",
                    lambda: is_now(window, "pressed", question, role="toggle button"))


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


def binding(name, of_role, kind, who, role_kind="Role"):
    of = f"namespace: {NAMESPACE}" if kind == "ServiceAccount" else "apiGroup: rbac.authorization.k8s.io"
    return f"""
apiVersion: rbac.authorization.k8s.io/v1
kind: RoleBinding
metadata: {{name: {name}}}
roleRef: {{apiGroup: rbac.authorization.k8s.io, kind: {role_kind}, name: {of_role}}}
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

LOGGED = "a line for those who may read it"
WEB = f"""
apiVersion: v1
kind: Pod
metadata: {{name: web}}
spec:
  serviceAccountName: robot
  terminationGracePeriodSeconds: 0
  containers: [{{name: main, image: "{BUSYBOX}", command: [sh, -c, "echo {LOGGED}; exec sleep 86400"]}}]
"""

QUOTA = """
apiVersion: v1
kind: ResourceQuota
metadata: {name: full}
spec: {hard: {configmaps: "1"}}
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

        def unfolded():
            return is_now(window, "expanded", last, role="push button")
        window.wait_for("no line of the accounts of Kubernetes", lambda: window.find(last, role="push button"))
        assert not unfolded(), "it is unfolded at first"
        window.key("End", "Right")
        window.wait_for("the line does not unfold", unfolded)
        window.key("Left")
        window.wait_for("the line does not fold", lambda: not unfolded())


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
        window.tab(ACCOUNT)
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
        window.wait_for("the role does not open", lambda: window.object() == "read-secrets")
        window.see("Règles")
        window.wait_for("the rule is not in the table",
                        lambda: any("secrets" in row and "get, list" in row for row in window.rows()))
        window.tab("YAML")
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
        window.wait_for("the binding does not open", lambda: window.object() == "people-read")
        window.see("Sujets")
        window.wait_for("marie is not among those it names", lambda: any("marie" in row for row in window.rows()))
        assert window.find("marie", role="link") is None, "a user is no object of the cluster: nothing opens"
        # Nobody saw the list of the bindings: one step back in the history is the answer (Q1, K4).
        window.key("ctrl+bracketleft")
        window.wait_for("the answer does not come back", lambda: window.heading() == PAGE)
        selected(window, WHO)
        there(window, "marie")

    with window.step("open the binding of a ServiceAccount: its name is a link, which opens it"):
        ask(window, "Lire les Secrets")
        window.click("robot-reads", role="push button")
        window.wait_for("the binding does not open", lambda: window.object() == "robot-reads")
        # Among those it names: what is linked to it, beside, may have the same link.
        named = window.wait_for("its ServiceAccount is not a link", lambda: next(
            (node for row in window.nodes() if row.role == "table row" for node in row.all()
             if node.role == "link" and node.tip == "Ouvrir ServiceAccount robot"), None))
        window.shot("a binding that names a ServiceAccount")
        window.click(named)
        window.wait_for("the ServiceAccount does not open", lambda: window.object() == "robot")
        first = pane = tipped(window, "Ce que le ServiceAccount robot peut faire")
        while pane.role != "scroll pane":
            pane = pane.parent
        room = first.box[1] - pane.box[1]
        assert room >= 16, f"the first button of the page is stuck under its tabs: {room} px"

    with window.step("the rights of the ServiceAccount of a Pod, from the page of the Pod"):
        window.open_object("Pods", "web")
        window.click(tipped(window, "Ce que le ServiceAccount robot peut faire"))
        window.wait_for("the page of the rights does not open", lambda: window.heading() == PAGE)
        token(window, f"ServiceAccount {NAMESPACE} / robot")
        window.see(f"Dans {NAMESPACE}, robot peut lire les Secrets")
        window.key("ctrl+bracketleft")
        window.wait_for("the page of the Pod does not come back", lambda: window.object() == "web")

    with window.step("the rights of a ServiceAccount, from its own page"):
        window.open_object("ServiceAccounts", "runner")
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
        names = {row[0] for row in window.rows()}
        assert {"read-secrets", "one-secret", "run-pods", "clean-pods"} <= names, names
        # The server prints a date for them: the column is the age of every other list.
        assert window.find("Age", role="section") and "Created At" not in window.said(), "the column of the age"
        window.shot("the list of the Roles, with their age")
        window.go("RoleBindings")
        window.wait_for("the row of lost does not say its role", lambda: "gone" in " ".join(
            next((row for row in window.rows() if row[0] == "lost"), [])))


CREATE = "Créer depuis un YAML"


def refused_creation(window, name, namespace, *says):
    """Checks a ConfigMap, that the cluster refuses. Gives the popup, which says why with `says`."""
    window.palette("depuis un yaml")
    shown = window.popup(CREATE)
    paste(window, "Manifestes à créer", "apiVersion: v1\nkind: ConfigMap\n"
          f"metadata: {{name: {name}, namespace: {namespace}}}\ndata: {{is: one too many}}\n")
    window.press("Vérifier…", within=shown)
    return window.popup(CREATE, "1 problème, rien n'a été créé", *says)


def give_up(window, shown):
    window.press("Annuler", within=shown)
    window.press("Abandonner", within=window.popup("Abandonner ce texte ?"))
    window.closed(CREATE)


def full_quota(window, cluster):
    """This account has every right: what refuses is the quota. The API server says 403 for both."""

    def used():
        return cluster.get("resourcequota", "full", FULL).get("status", {}).get("used", {}).get("configmaps")

    with window.step("create what a full quota refuses: the cluster refuses it, and no right is missing"):
        cluster.apply(QUOTA, FULL)
        # The ConfigMap that Kubernetes puts in every namespace takes the only place.
        cluster.wait("the quota counts nothing", lambda: used() == "1")
        shown = refused_creation(window, "one-too-many", FULL,
                                 f"Le cluster refuse ConfigMap {FULL}/one-too-many", "exceeded quota: full")
        assert "auth can-i" not in shown.said(), "it says that a right is missing"
        window.shot("a creation that a full quota refuses")
        give_up(window, shown)
        assert cluster.get("configmap", "one-too-many", FULL) is None, "it was created"
        cluster.kubectl("delete", "namespace", FULL, "--wait=false")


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
        seen = {(namespace, name) for name, namespace, *_ in small.rows()}
        assert {namespace for namespace, _ in seen} == {SMALL_NAMESPACE}, seen
        there_are = reader.kubectl("get", "pods", "-n", SMALL_NAMESPACE, "-o", "name").split()
        assert len(seen) == len(there_are), (seen, there_are)
        small.see("Vue limitée à 1 namespace (droits)", "Accès refusé (403) : list, watch pods sur tout le cluster",
                  "à demander à un admin")
        put_clipboard("")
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
            SMALL_NAMESPACE in row for row in small.rows()))
        small.see("Vue limitée à 1 namespace (droits)", "non lisible : droits insuffisants")

    for page, plural in REFUSED.items():
        with small.step(f"a small account: {page} is refused, and says so"):
            small.go(page)
            small.see(f"Vue limitée : list refusé sur {plural}", f"kubectl auth can-i list {plural}")
            # What an empty list says is a row of one cell.
            assert not any(len(row) > 1 for row in small.rows()), small.rows()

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
        # It read a part of the cluster: it does not say that the rest is well.
        small.see("Rien d'autre dans ce qui a pu être lu")
        small.gone("Tout le reste va bien", timeout=5)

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
    """Actions on the fixtures: each one is sure to be refused, or it is not tried."""

    def refused(verb, *more):
        if can(cluster, SMALL, verb, "pods", *more, namespace=SMALL_NAMESPACE):
            raise Failed(f"the small account can {verb} pods {more}: the step would change the fixtures")

    def state():
        found = cluster.get("pod", POD, SMALL_NAMESPACE)
        return found["metadata"]["uid"], found["metadata"].get("deletionTimestamp"), found["metadata"]["labels"]

    before = state()

    with small.step("a small account: a creation is refused, and the command to check the right is there once"):
        assert not can(cluster, SMALL, "create", "configmaps", namespace=SMALL_NAMESPACE), "it may create one"
        command = f"kubectl auth can-i create configmaps --namespace={SMALL_NAMESPACE} --context=kind-kd-it"
        shown = refused_creation(small, "one-more", SMALL_NAMESPACE,
                                 f"Création de ConfigMap {SMALL_NAMESPACE}/one-more refusée (403)", command)
        # An element says what is in it too: only the last one down counts.
        say = [node for node in shown.all() if command in node.name]
        last = [node for node in say if not any(other is not node and other.inside(node) for other in say)]
        assert len(last) == 1, last
        small.shot("a creation that the rights refuse")
        give_up(small, shown)

    with small.step("a small account: the logs of a Pod are refused"):
        refused("get", "--subresource", "log")
        small.open_object("Pods", POD, "Logs")
        small.see("Accès refusé (403)", "pods/log",
                  f"kubectl auth can-i get pods --namespace={SMALL_NAMESPACE} --context=kind-kd-it --subresource=log")

    with small.step("a small account: the Events of a Pod are refused, and its tab does not say that it has none"):
        assert not can(cluster, SMALL, "list", "events", namespace=SMALL_NAMESPACE), "it may list the Events"
        small.open_object("Pods", POD, "Événements")
        small.see("Impossible de lire les Events : accès refusé")
        assert "Aucun avertissement" not in small.said(), "it says that there is none, and it does not know"

    with small.step("a small account: the page of a Secret that a Pod names is refused, and its values too"):
        assert not can(cluster, SMALL, "get", "secrets", namespace=SMALL_NAMESPACE), "it may read it"
        small.open_object("Pods", "api-s1", "Vue d'ensemble")
        small.click(tipped(small, "Ouvrir Secret db", role="link"))
        small.wait_for("the Secret does not open", lambda: small.object() == "db")
        small.wait_for(lambda: f"nothing beside its name says it: {small.header()}",
                       lambda: "non lisible (403)" in small.header(), timeout=60)
        small.shot("the page of a Secret that is refused")
        small.press("Afficher les valeurs")
        small.see(f"Lecture du Secret {SMALL_NAMESPACE}/db refusée (403)",
                  f"kubectl auth can-i get secrets --namespace={SMALL_NAMESPACE} --context=kind-kd-it")
        small.shot("the values of a Secret that are refused")

    with small.step("a small account: a shell is refused, and the app says which right is missing"):
        refused("create", "--subresource", "exec")
        small.open_object("Pods", POD)
        small.click("Shell", role="push button", whole=False)
        # The container first, even when there is one only, then the popup (T1).
        small.click("app", role="list item", within=small.popup(f"Shell {SMALL_NAMESPACE}/{POD}"))
        shown = small.popup(PROTECTED, "Ouvrir un shell sh dans le conteneur app", f"{SMALL_NAMESPACE}/{POD}", SMALL)
        small.shot("the popup of a shell")
        small.press("Ouvrir le shell", within=shown)
        small.closed(PROTECTED)
        small.see("Ce compte ne peut pas ouvrir de shell ici depuis l'app (403)", "pods/exec")
        small.shot("a shell that the cluster refuses")
        small.click(re.compile(f"^Fermer {POD}"), role="push button")
        small.gone("Ce compte ne peut pas ouvrir de shell")

    with small.step("a small account: a change of the YAML is refused, and nothing is written"):
        refused("patch")
        small.open_object("Pods", POD)
        small.key("ctrl+e")
        small.wait_for("the editor does not have the keys", lambda: is_now(small, "focused", "YAML", role=FIELDS))
        small.key("ctrl+Home")
        small.type("witness: here\n")
        small.press("Vérifier…")
        small.see(f"Modification de Pod {SMALL_NAMESPACE}/{POD} refusée (403)",
                  f"kubectl auth can-i patch pods --namespace={SMALL_NAMESPACE} --context=kind-kd-it")
        assert small.dialog(PROTECTED) is None, "the popup opens for a change that is refused"
        small.shot("a change that the cluster refuses")
        small.click("Annuler", role="push button")
        small.wait_for("the editor stays open", lambda: small.find("YAML", role=FIELDS) is None)
        assert state() == before, "the Pod changed"

    with small.step("a small account: delete a Pod, cancel, then confirm: the cluster refuses"):
        def ask_to_delete():
            small.click(small.row(POD), button=3)
            small.click("Supprimer…", role="menu item", whole=False)
            return small.popup(PROTECTED, f"Supprimer Pod {POD}", SMALL_NAMESPACE, SMALL)

        refused("delete")
        small.go("Pods")
        shown = ask_to_delete()
        small.shot("the popup of a delete")
        small.press("Annuler", within=shown)
        small.closed(PROTECTED)
        assert f"Suppression de Pod {SMALL_NAMESPACE}/{POD} refusée" not in small.said(), "Annuler asked the cluster"
        small.press("Supprimer", within=ask_to_delete())
        small.see(f"Suppression de Pod {SMALL_NAMESPACE}/{POD} refusée (403)",
                  f"kubectl auth can-i delete pods --namespace={SMALL_NAMESPACE} --context=kind-kd-it")
        small.shot("a delete that the cluster refuses")
        small.row(POD)
        assert state() == before, "the Pod changed"


# --- the app stays open, and somebody else signs in -----------------------------------------------------

# A name as people make them: a refusal that names it takes two lines in a small window.
LONG = "payments-continuous-deployment-read-only-service-account-of-the-platform-engineering-team"
# `first`, `third` and `fifth` read what is in the namespace. The two others list its Pods and open none.
SIGNED_IN = "".join([
    *(account(name) for name in ("first", LONG, "third", "fourth", "fifth")),
    role("list-pods", '- {apiGroups: [""], resources: [pods], verbs: [list, watch]}'),
    *(binding(name, "view", "ServiceAccount", name, role_kind="ClusterRole") for name in ("first", "third", "fifth")),
    *(binding(name, "list-pods", "ServiceAccount", name) for name in (LONG, "fourth")),
])
# `fourth` finds a release of Helm, and may not read it.
RELEASE = "".join([
    role("list-secrets", '- {apiGroups: [""], resources: [secrets], verbs: [list, watch]}'),
    binding("fourth-lists", "list-secrets", "ServiceAccount", "fourth"),
    """
apiVersion: v1
kind: Secret
type: helm.sh/release.v1
metadata:
  name: sh.helm.release.v1.shop.v1
  labels: {owner: helm, name: shop, status: deployed, version: "1"}
stringData: {release: "a witness, that nobody reads"}
""",
])


class Login:
    """A kubeconfig whose token is in a file, as many clouds make it. The app reads the file again once the
    server refuses the token it has, then asks whose the new one is (L3)."""

    def __init__(self, cluster, name):
        self.cluster, self.name = cluster, name
        self.home = pathlib.Path(tempfile.mkdtemp(prefix="kd-win-login-"))
        config = json.loads(cluster.kubectl("config", "view", "--raw", "--minify", "-o", "json"))
        config["users"] = [{"name": "somebody", "user": {"tokenFile": str(self.home / "token")}}]
        config["contexts"][0]["context"].update(user="somebody", namespace=NAMESPACE)
        self.config = str(self.home / "config.json")
        pathlib.Path(self.config).write_text(json.dumps(config))
        self.write()

    def write(self):
        """The file has the token of `name`."""
        token_of_it = self.cluster.kubectl("-n", NAMESPACE, "create", "token", self.name).strip()
        # In one move: the app never reads half a token.
        (self.home / "next").write_text(token_of_it)
        (self.home / "next").rename(self.home / "token")

    def becomes(self, window, name):
        """`name` signs in, and the account before is no more: its token is worth nothing."""
        before, self.name = self.name, name
        self.write()
        self.cluster.kubectl("-n", NAMESPACE, "delete", "serviceaccount", before)
        user = f"system:serviceaccount:{NAMESPACE}:{name}"
        # The server knows a good token for ten seconds more. Then a reading of the app is refused: it
        # makes one every 15 s by itself.
        window.wait_for(f"the foot does not name {user}", lambda: user in window.said(sidebar=True), timeout=120)


def another_user(window, cluster, login):
    """Nothing that an account read stays for the next one: each step has a page open meanwhile."""
    asked = f"kubectl auth can-i get pods --namespace={NAMESPACE} --context=kind-kd-it"

    with window.step("an account that sees one Pod: the overview counts it, and names what it could not read (O1)"):
        window.go("Vue d'ensemble")
        # Six sources are refused: two have their name, and the tooltip has them all.
        window.see("Rien ne requiert votre attention dans ce qui a pu être lu",
                   "1 Pod dans 1 namespace visible, aucun en échec.",
                   "Impossible de lire les ExternalSecrets, les SecretStores et 4 autres", timeout=60)
        assert not re.search(r"\b1 Pods\b", window.said()), window.said()

    with window.step("another account signs in while a YAML is open: it goes, and the refusal has its command"):
        window.open_object("Pods", "web", "YAML")
        window.see("serviceAccountName: robot")
        login.becomes(window, LONG)
        window.gone("serviceAccountName: robot")
        window.see("Accès refusé (403)", f"get pods dans {NAMESPACE}", f"{NAMESPACE}:{LONG}", asked, timeout=60)

    with window.step("a refusal that takes two lines in the smallest window"):
        left, top, right, bottom = window.frame()
        try:
            window.resize(1100, 700)
            window.wait_for("it is on one line", lambda: (said := window.find(
                re.compile(r"^Accès refusé \(403\) : get pods"), role="paragraph")) and said.box[3] > 30)
            window.shot("a refusal on two lines")
        finally:
            window.resize(right - left, bottom - top)

    with window.step("in German, the cache of another identity is a longer sentence: its button stays in sight (L6)"):
        left, top, right, bottom = window.frame()

        def whole(where):
            window.see("Cache einer anderen Identität ausgeblendet · angezeigte Daten: die von "
                       f"system:serviceaccount:{NAMESPACE}:{LONG}")
            window.wait_for("its button is out of the window",
                            lambda: window.in_sight("Cache löschen", role="push button"))
            window.shot(f"the cache of another identity in German, {where}")

        try:
            speak(window, "de")
            whole("the usual window")
            window.resize(1100, 700)
            whole("the smallest window")
        finally:
            # The steps after this one read French.
            window.resize(right - left, bottom - top)
            speak(window, "fr")

    with window.step("another account signs in while the page of the rights is open: it is about that one"):
        window.go(PAGE)
        window.key("2")
        token(window, f"Vous {NAMESPACE} / {login.name}")
        login.becomes(window, "third")
        window.wait_for("the page is still about the account before", lambda: window.find(
            starts(f"Vous {NAMESPACE} / third"), role="combo box"), timeout=60)
        window.gone(f"{NAMESPACE} / {LONG}", f"{NAMESPACE}:{LONG}")

    with window.step("another account that may read a log signs in while it is open: its lines come back"):
        window.open_object("Pods", "web", "Logs")
        window.see(LOGGED)
        login.becomes(window, "fifth")
        # The foot may name it a moment before the lines of the other one go.
        time.sleep(3)
        window.wait_for("the lines do not come back", lambda: LOGGED in (said := window.said())
                        and "Connexion au flux…" not in said, timeout=60)

    with window.step("another account signs in while a log is open: its lines go"):
        window.open_object("Pods", "web", "Logs")
        window.see(LOGGED)
        login.becomes(window, "fourth")
        window.gone(LOGGED)
        window.see("Accès refusé (403)", "pods/log", f"{asked} --subresource=log", timeout=60)

    with window.step("nothing is wrong with the one Pod it reads: Problèmes says that this is not everything (I1)"):
        window.go("Problèmes")
        window.see("Rien ne requiert votre attention dans ce qui a pu être lu", timeout=60)
        window.gone("Rien ne requiert votre attention pour l'instant", "Tout le reste va bien", timeout=5)
        # Once it was all asked for: before its answer a figure is a dash too.
        window.see("Impossible de lire les Deployments : accès refusé",
                   "Impossible de lire les PersistentVolumeClaims : accès refusé",
                   "Impossible de lire les Events : accès refusé", timeout=60)
        # What it may not read has no figure: "0 / 0" would say that there is none.
        window.see("Nodes prêts —", "Secrets synchronisés —")

    get = f"kubectl auth can-i get secrets --namespace={NAMESPACE} --context=kind-kd-it"

    with window.step("a release of Helm that this account may list and not read"):
        cluster.apply(RELEASE, NAMESPACE)
        user = f"system:serviceaccount:{NAMESPACE}:fourth"
        # Before the page asks: a list that is refused is only asked for again after a minute.
        cluster.wait("fourth may not list the Secrets", lambda: can(cluster, user, "list", "secrets"))
        assert not can(cluster, user, "get", "secrets"), "fourth may read the release"
        window.go("Releases")
        window.row("shop", timeout=60)
        window.open_object("Releases", "shop")
        window.click("Afficher le contenu", role="push button")
        window.see(f"Lecture du Secret {NAMESPACE}/sh.helm.release.v1.shop.v1 refusée (403)", get)
        said = window.said()
        assert "Vérifier les droits avec" not in said, "the command is there twice"
        assert "witness" not in said, "it was read"

    with window.step("a change of that release: what it may not read, and the command to check it"):
        window.open_object("Releases", "shop")
        # helm is looked for when a release opens.
        window.press("Mettre à jour…", timeout=60)
        window.see("Préparer la révision 2",
                   f"Lecture du Secret {NAMESPACE}/sh.helm.release.v1.shop.v1 refusée (403)", get, timeout=60)
        window.shot("a change of a release that is not read")
        put_clipboard("")
        window.click("Copier la commande", role="push button")
        window.wait_for("the command is not copied", lambda: clipboard().strip() == get)
        assert "witness" not in window.said(), "it was read"
        window.click("Annuler", role="push button")
        window.gone("Préparer la révision")


def play(window, cluster):
    with window.step("prepare the rights of a few accounts"):
        cluster.apply(RIGHTS + SIGNED_IN + WEB, NAMESPACE)
        cluster.kubectl("-n", NAMESPACE, "wait", "--for=condition=Ready", "pod/web", "--timeout=90s")
        # The filter of the namespaces offers it once the app knows it.
        window.go("Namespaces")
        window.row(NAMESPACE)
    questions(window, cluster)
    accounts(window, cluster)
    raw_rules(window, cluster)
    full_quota(window, cluster)

    restricted = str(pathlib.Path(cluster.kubeconfig).parent / "kd-it-restricted.kubeconfig")
    with second_app(window, "small-account", "open the app with an account that may do little",
                    restricted, cluster.context) as small:
        what_it_sees(small, Cluster(restricted, cluster.context))
        what_it_tries(small, cluster)

    login = None
    with window.step("an account whose token is in a file"):
        login = Login(cluster, "first")
    if login:
        with second_app(window, "another-user", "open the app with that account",
                        login.config, cluster.context, says=f"{NAMESPACE}:first") as other:
            another_user(other, cluster, login)
        shutil.rmtree(login.home, ignore_errors=True)
