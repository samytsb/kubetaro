"""Argo CD: its Applications (what they deploy and deployed, refresh, sync, way back, why one
fails) and its ApplicationSets.

The source is this repository at the commit of the run (tests/kind/argo), as in
crates/shell/tests/kind/kind_argo.rs. The Applications and the ApplicationSets have to live in the
namespace of Argo CD; what they deploy goes to namespaces of this scenario.
"""

import json
import os
import re

from window import Failed, clipboard, flat

REPO = f"{os.environ['GITHUB_SERVER_URL']}/{os.environ['GITHUB_REPOSITORY']}.git"
COMMIT = os.environ["GITHUB_SHA"]
APPS = "applications.argoproj.io"
PROJECT = "kd-win"

SHOP, HOME = "kd-win-shop", "kd-win-argo"
BOTH, OTHER = "kd-win-both", "kd-win-other"
LOST, NOWHERE = "kd-win-lost", "kd-win-nowhere"
STEPS, DEV, PROD = "kd-win-steps", "kd-win-argo-dev", "kd-win-argo-prod"
OLD = "kd-win-old"
# What somebody typed where the app must not show it.
ELEMENT_WITNESS = "kd-win-witness-element-4d18"
ADDRESS_WITNESS = "kd-win-witness-address-b3f0"

FORCED = "Actualisation forcée : reconstruire aussi les manifestes qu'Argo CD garde en cache"
PRUNE = "Supprimer aussi ce qui n'est plus dans la source (prune)"
PRUNE_BACK = "Supprimer aussi ce qui n'est pas dans cette version (prune)"
# The two buttons at the top of an object that fails.
AFTER_A_FAILURE = ("Ce qui a changé juste avant", "Rapport d'incident…")


# --- what the cluster gets ----------------------------------------------------------------------

def source(folder):
    return {"repoURL": REPO, "targetRevision": COMMIT, "path": f"tests/kind/argo/{folder}"}


def argo(kind, name, spec):
    return {"apiVersion": "argoproj.io/v1alpha1", "kind": kind,
            "metadata": {"name": name, "namespace": "argocd"}, "spec": spec}


def application(name, namespace, **sources):
    server = "https://kubernetes.default.svc"
    return argo("Application", name, {
        "project": PROJECT, "destination": {"server": server, "namespace": namespace}, **sources})


def application_set(name, generator, project=PROJECT, made="{{.name}}", **more):
    """One Application per element, which deploys to the namespace of its name."""
    template = application(made, "{{.name}}", source=source("one"))
    template["spec"].update(project=project, syncPolicy={"automated": {}})
    metadata = {"name": made, "labels": {"env": "{{.env}}"}}
    return argo("ApplicationSet", name, {
        "goTemplate": True, "goTemplateOptions": ["missingkey=error"], "generators": [generator],
        "template": {"metadata": metadata, "spec": template["spec"]}, **more})


def elements(*pairs):
    return {"list": {"elements": [
        {"name": name, "env": env, "password": ELEMENT_WITNESS} for name, env in pairs]}}


def apply(cluster, *objects):
    cluster.apply(json.dumps({"apiVersion": "v1", "kind": "List", "items": objects}))


def change(cluster, name, spec):
    patch = json.dumps({"spec": spec})
    cluster.kubectl("-n", "argocd", "patch", APPS, name, "--type=merge", "-p", patch)


def status(cluster, name):
    return (cluster.get(APPS, name, "argocd") or {}).get("status", {})


def compared(cluster, name, sync, count):
    """Waits until Argo CD compared `name` with its source: `count` resources, all of them `sync`."""
    def look():
        found = [one.get("status") for one in status(cluster, name).get("resources", [])]
        return found == [sync] * count
    cluster.wait(f"{name} has not {count} resources {sync}", look)


def versions(cluster, name):
    return [version["id"] for version in status(cluster, name).get("history", [])]


def last_sync(cluster, name):
    """The operation that waits for Argo CD, and when the last one started: a sync changes one or the other."""
    found = cluster.get(APPS, name, "argocd")
    return found.get("operation"), found["status"].get("operationState", {}).get("startedAt")


def last_refresh(cluster, name):
    """The refresh that waits for Argo CD, and when it compared last."""
    found = cluster.get(APPS, name, "argocd")
    asked = found["metadata"].get("annotations", {}).get("argocd.argoproj.io/refresh")
    return asked, found["status"]["reconciledAt"]


def deployed(cluster, name, namespace=HOME):
    """The version that a ConfigMap of the source holds in the cluster. None: it is not there."""
    found = cluster.get("configmap", name, namespace)
    return found and found["data"]["version"]


def wait_deployed(cluster, name, version, namespace=HOME):
    cluster.wait(f"{namespace}/{name} is not at {version}",
                 lambda: deployed(cluster, name, namespace) == version)


# --- what the window says -----------------------------------------------------------------------

def cells(window, name):
    """The words of the cells of the row of `name`."""
    return [cell.words() or cell.tip for cell in window.row(name).children if cell.role == "table cell"]


def in_row(window, name, *words, timeout=60):
    """The row of `name` has a cell with each of `words`."""
    window.wait_for(f"the row of {name} does not say {words}",
                    lambda: set(words) <= set(cells(window, name)), timeout)


def above(window, first, second):
    """`first` and `second` are both on the page, in this order."""
    names = [node.name for node in window.nodes()]
    return first in names and second in names[names.index(first):]


def pair(window, label, wanted):
    """The page has the line `label`, and the pattern `wanted` in its value."""
    found = []

    def look():
        nodes = window.nodes()
        found[:] = [next(node for node in nodes[at:] if node.role == "description value").words()
                    for at, term in enumerate(nodes)
                    if term.role == "description term" and term.words() == label]
        return any(re.search(wanted, value) for value in found)

    try:
        window.wait_for(f"{label!r} is not {wanted!r}", look)
    except Failed as error:
        raise Failed(f"{error}, but {found}") from None


def is_open(window, name):
    window.wait_for(f"{name} is not open", lambda: window.object() == name)


def version(window, number):
    """What the row of a version says in "Historique". Empty: it is not there."""
    for node in window.nodes():
        if node.role == "table cell" and node.name == str(number):
            return node.parent.words()
    return ""


def in_place(window, number):
    window.wait_for(f"the version {number} is not in place",
                    lambda: "en place" in version(window, number), 60)


def names(window):
    """The first cell of each row."""
    return [row[0] for row in window.rows()]


def well_again(window):
    """The page of an Application that was just synced has nothing left of its failure."""
    window.see("Synced", "Healthy", "Dernières versions", timeout=60)
    window.wait_for("the tab « Pourquoi » stays",
                    lambda: window.find("Pourquoi", role="page tab", whole=False) is None, 60)
    window.gone(*AFTER_A_FAILURE)


def tab_by_key(window, key, name):
    """Shows the tab `name` of the detail with its key."""
    def shown():
        found = window.find(name, role="page tab", whole=False)
        return found and "selected" in found.states

    window.key(key)
    window.wait_for(f"{key} does not show the tab {name!r}", shown)


def protected(cluster):
    """The title of the popup of an action: it names the cluster (L8)."""
    return f"Action protégée sur {cluster.context}"


def popup(window, cluster, order, submit):
    """The popup of an action is open, says the order, and has read the object: its button is not grey."""
    window.popup(protected(cluster), order)

    def ready():
        button = window.find(submit, role="push button")
        return button and "disabled" not in button.states

    window.wait_for(f"{submit!r} stays grey", ready)


def tick(window, label):
    window.click(label, role="check box")

    def ticked():
        box = window.find(label, role="check box")
        return box and "checked" in box.states

    window.wait_for(f"{label!r} is not ticked", ticked)


def give_up(window, cluster, escape=False):
    if escape:
        window.key("Escape")
    else:
        window.click("Annuler", role="push button")
    window.closed(protected(cluster))


def sync(window, cluster, name):
    """Opens the popup of the sync from the detail."""
    window.click("Synchroniser…", role="push button", whole=False)
    popup(window, cluster, f"Synchroniser Application {name}", "Synchroniser")


def back_to(window, cluster, name, version):
    """Opens the popup of the way back, from the version chosen in "Historique"."""
    window.tab("Historique")
    window.click(window.row(str(version)))
    window.click(f"Revenir à la version {version}…", role="push button")
    popup(window, cluster, f"Revenir en arrière : Application {name}", "Revenir en arrière")


# --- the scenario -------------------------------------------------------------------------------

def play(window, cluster):
    applications(window, cluster)
    several(window, cluster)
    failing(window, cluster)
    sets(window, cluster)
    what_changed(window)


def applications(window, cluster):
    with window.step("Argo CD compares the Applications of the scenario"):
        for name in (HOME, BOTH, OTHER, DEV, PROD):
            cluster.kubectl("create", "namespace", name)
        apply(cluster, argo("AppProject", PROJECT, {
            "sourceRepos": ["*"],
            "destinations": [{"server": "https://kubernetes.default.svc", "namespace": "kd-win-*"}],
        }))
        apply(
            cluster,
            application(SHOP, HOME, source=source("one")),
            application(BOTH, BOTH, sources=[source("one"), source("extra")]),
            application(OTHER, OTHER, source=source("extra")),
            application(LOST, HOME, source=source("nobody-wrote-it")),
            # Nobody made this namespace: the comparison works, the sync fails.
            application(NOWHERE, "kd-win-nowhere", source=source("one")),
        )
        for name, count in ((SHOP, 1), (BOTH, 2), (OTHER, 1), (NOWHERE, 1)):
            compared(cluster, name, "OutOfSync", count)
        cluster.wait(f"{LOST} has no condition", lambda: status(cluster, LOST).get("conditions"))

    with window.step("the list says how each Application goes"):
        # The kinds of Argo are in the sidebar once the app knows what the cluster serves.
        window.entry("Applications", timeout=60)
        window.go("Applications")
        in_row(window, SHOP, "OutOfSync", PROJECT, status(cluster, SHOP)["health"]["status"])
        in_row(window, LOST, status(cluster, LOST)["sync"]["status"])
        window.click("Désynchronisées", role="page tab", whole=False)
        # The one that cannot be compared is not out of sync: nobody knows.
        window.wait_for("the view does not have the four that drift",
                        lambda: sorted(names(window)) == sorted([SHOP, BOTH, OTHER, NOWHERE]))
        window.click("Tous", role="page tab", whole=False)
        window.row(LOST)

    with window.step("refresh an Application from the menu of its row"):
        window.go("Applications")
        title = f"Actualiser Application {SHOP}"
        before = last_refresh(cluster, SHOP)
        window.click(f"Actions sur {SHOP}")
        window.click("Actualiser…")
        popup(window, cluster, title, "Actualiser")
        window.see("Argo CD la compare de nouveau à sa source. Rien n'est déployé, sauf si elle se "
                   "synchronise toute seule.")
        pair(window, "Action", "refresh à normal$")
        give_up(window, cluster)
        assert last_refresh(cluster, SHOP) == before, "« Annuler » asked for a refresh"

        window.click(f"Actions sur {SHOP}")
        window.click("Actualiser…")
        popup(window, cluster, title, "Actualiser")
        tick(window, FORCED)
        pair(window, "Action", "refresh à hard$")
        window.press("Actualiser")
        window.see(f"Actualisation demandée : Application {SHOP}")

        def again():
            asked, when = last_refresh(cluster, SHOP)
            return asked is None and when != before[1]
        cluster.wait("Argo CD did not compare again", again)

    with window.step("the Overview says where it comes from and what drifts"):
        window.open_object("Applications", SHOP)
        pair(window, "Projet", f"^{PROJECT}$")
        # G5: 12 characters of a commit, as everywhere.
        pair(window, "Source", re.escape(f"{REPO} · tests/kind/argo/one @ {COMMIT[:12]}") + r"(?![0-9a-f])")
        pair(window, "Destination", f"/ {HOME}$")
        pair(window, "Synchronisation automatique", "^manuelle$")
        # G7: the first resources to look at, and no version before the first sync.
        window.see("Ressources à regarder", "settings", "Toutes (1)")
        assert "Dernières versions" not in window.said()
        window.shot("the Overview of an Application")
        window.click("Toutes (1)", role="push button")
        in_row(window, "settings", "ConfigMap", HOME, "OutOfSync")
        # G3: Argo CD does not write this health, and the app never calls it healthy.
        window.see("Argo CD n'écrit pas la santé de chaque ressource dans l'Application.")
        window.tab("Historique")
        window.see("L'historique est vide : aucune synchronisation complète n'a encore réussi")

    with window.step("open the popup of a sync, and give up"):
        window.open_object("Applications", SHOP)
        for escape in (True, False):
            sync(window, cluster, SHOP)
            pair(window, "Objet", f"argocd/{SHOP}")
            pair(window, "Source", re.escape(REPO))
            pair(window, "Révision cible", COMMIT[:12])
            pair(window, "Dernière comparaison", COMMIT[:12])
            pair(window, "Action", "sans prune")
            window.see("Argo CD déploie ce que désigne la révision cible au moment de la synchronisation.")
            give_up(window, cluster, escape)
        assert last_sync(cluster, SHOP) == (None, None), "a sync started"
        assert deployed(cluster, "settings") is None

    with window.step("sync it: the first version"):
        window.open_object("Applications", SHOP)
        sync(window, cluster, SHOP)
        window.press("Synchroniser")
        window.see(f"Synchronisation demandée : Application {SHOP}")
        wait_deployed(cluster, "settings", "one")
        # The detail is open: it follows the Application by itself.
        window.see("Synced", "Healthy", "Dernières versions", "Historique (1)", timeout=60)
        window.gone("Ressources à regarder")
        window.click("Historique (1)", role="push button")
        in_place(window, 0)
        assert "kubernetes-admin" in version(window, 0), version(window, 0)
        window.see("Version 0", "C'est la version en place.", "Argo CD garde au plus 10 synchronisations réussies.")
        pair(window, "Révision", f"^{COMMIT}$")
        pair(window, "Dépôt", re.escape(REPO))
        pair(window, "Chemin", "^tests/kind/argo/one$")
        pair(window, "Lancée par", "kubernetes-admin")
        assert not window.find("Revenir à la version 0…"), "the version in place has no way back (G6)"

    with window.step("the source moves on: look at what drifts, with the keys"):
        change(cluster, SHOP, {"source": source("two")})
        compared(cluster, SHOP, "OutOfSync", 2)
        window.open_object("Applications", SHOP)
        tab_by_key(window, "r", "Ressources")
        window.wait_for("the tab does not have the two resources",
                        lambda: names(window) == ["only-in-two", "settings"])
        window.see("À regarder 2", "Comparée il y a",
                   "Les ReplicaSets et les Pods qu'elle fait naître n'y sont pas.")
        # G7: `/` goes to the filter, Enter comes back to the rows, Escape clears.
        window.key("slash")
        window.type("configmap only")
        window.wait_for("the filter does not keep one row", lambda: names(window) == ["only-in-two"])
        window.key("ctrl+a")
        window.type("nothing-has-it")
        window.see("Aucune ressource ne correspond à ce filtre")
        window.key("Escape")
        window.row("settings")
        window.shot("the resources of an Application")
        # Nothing is broken, it only drifts: the tag of the cause is amber, not red.
        window.tab("Pourquoi")
        window.see("Cause racine", "Diffère de ce que déclare Git")
        window.shot("why an Application that only drifts")

    with window.step("open a resource and come back"):
        window.open_object("Applications", SHOP)
        window.tab("Ressources")
        window.click(window.row("settings"))
        is_open(window, "settings")
        window.key("ctrl+bracketleft")
        is_open(window, SHOP)

    with window.step("sync again: both resources, a second version"):
        window.open_object("Applications", SHOP)
        sync(window, cluster, SHOP)
        window.press("Synchroniser")
        wait_deployed(cluster, "settings", "two")
        wait_deployed(cluster, "only-in-two", "two")
        tab_by_key(window, "h", "Historique")
        in_place(window, 1)
        assert "en place" not in version(window, 0)
        window.tab("Ressources")
        window.click("À regarder", role="toggle button", whole=False)
        window.see("Rien à regarder")

    with window.step("open the popup of the way back, and give up"):
        window.open_object("Applications", SHOP)
        before = last_sync(cluster, SHOP)
        back_to(window, cluster, SHOP, 0)
        # The versions are elements of their own in the line.
        pair(window, "Version", r"(^| )1 (→ )?0( |$)")
        window.see(
            "Argo CD redéploie cette version avec ses réglages d'alors, sans lancer les hooks",
            "La source de l'Application ne change pas : la prochaine synchronisation remettra ce que Git demande.",
            "Ce qui a été ajouté depuis cette version reste sur le cluster.",
        )
        window.shot("the popup of a way back")
        give_up(window, cluster, escape=True)
        assert last_sync(cluster, SHOP) == before and deployed(cluster, "settings") == "two"

    with window.step("go back to the first version, and keep what is newer"):
        window.open_object("Applications", SHOP)
        back_to(window, cluster, SHOP, 0)
        window.press("Revenir en arrière")
        window.see(f"Retour en arrière demandé : Application {SHOP}")
        wait_deployed(cluster, "settings", "one")
        in_place(window, 2)
        assert deployed(cluster, "only-in-two") == "two", "deleted without the prune"
        path = cluster.get(APPS, SHOP, "argocd")["spec"]["source"]["path"]
        assert path.endswith("/two"), f"the source of the Application moved: {path}"

    with window.step("go back again, and delete what is newer"):
        window.open_object("Applications", SHOP)
        back_to(window, cluster, SHOP, 0)
        tick(window, PRUNE_BACK)
        window.see("Ce qui a été ajouté depuis cette version sera supprimé du cluster.")
        window.press("Revenir et supprimer")
        cluster.wait("only-in-two is still there", lambda: deployed(cluster, "only-in-two") is None)
        assert deployed(cluster, "settings") == "one"
        cluster.wait("no version 3", lambda: 3 in versions(cluster, SHOP))

    with window.step("sync with the prune: what left the source is deleted"):
        window.open_object("Applications", SHOP)
        sync(window, cluster, SHOP)
        window.press("Synchroniser")
        wait_deployed(cluster, "only-in-two", "two")
        cluster.wait("no version 4", lambda: 4 in versions(cluster, SHOP))
        change(cluster, SHOP, {"source": source("one")})
        compared(cluster, SHOP, "OutOfSync", 2)
        window.tab("Ressources")
        in_row(window, "only-in-two", "N'est plus dans la source")
        sync(window, cluster, SHOP)
        window.see("1 ressource n'est plus dans la source et reste sur le cluster :")
        tick(window, PRUNE)
        window.see("1 ressource sera supprimée du cluster :", "only-in-two", "Une suppression ne s'annule pas")
        pair(window, "Action", "avec prune")
        window.shot("the popup of a sync that deletes")
        window.press("Synchroniser et supprimer")
        cluster.wait("only-in-two is still there", lambda: deployed(cluster, "only-in-two") is None)
        wait_deployed(cluster, "settings", "one")
        cluster.wait("no version 5", lambda: 5 in versions(cluster, SHOP))

    with window.step("no way back while Argo CD syncs by itself"):
        change(cluster, SHOP, {"source": source("two"), "syncPolicy": {"automated": {}}})
        wait_deployed(cluster, "settings", "two")
        cluster.wait("no version 6", lambda: 6 in versions(cluster, SHOP))
        window.open_object("Applications", SHOP)
        pair(window, "Synchronisation automatique", "^automatique$")
        window.tab("Historique")
        in_place(window, 6)
        assert "Automatique" in version(window, 6), version(window, 6)
        before = last_sync(cluster, SHOP)
        window.click(window.row("0"))
        window.see("La synchronisation automatique est active.", "Argo CD redéploierait aussitôt",
                   "Bloqué par la synchronisation automatique.")
        button = window.find("Revenir à la version 0…", role="push button")
        assert button and "disabled" in button.states, str(button)
        window.shot("a way back that Argo CD would refuse")
        # Enter on the row asks for the same: the reason, and no popup.
        window.key("Return")
        window.see("Argo CD synchronise cette Application tout seul et annulerait le retour en arrière : "
                   "rien n'a été envoyé")
        assert "Action protégée" not in window.said()
        assert last_sync(cluster, SHOP) == before and deployed(cluster, "settings") == "two"

    with window.step("the events and the YAML of an Application"):
        window.open_object("Applications", SHOP)
        tab_by_key(window, "e", "Événements")
        # What Argo CD writes for each operation that ends.
        window.see("OperationCompleted")
        tab_by_key(window, "v", "YAML")
        window.see("kind: Application", f"name: {SHOP}")


def several(window, cluster):
    with window.step("check two Applications and sync them at once"):
        window.go("Applications")
        window.click(f"Sélectionner {BOTH}", role="check box")
        window.click(f"Sélectionner {OTHER}", role="check box")
        window.see("2 Applications sélectionnés")
        title = "Synchroniser 2 Applications"
        window.click("Synchroniser…", role="push button")
        window.popup(title, BOTH, OTHER, "Argo CD déploie chacune à la révision cible de sa propre spec.")
        window.click("Annuler", role="push button")
        window.closed(title)
        assert last_sync(cluster, BOTH) == last_sync(cluster, OTHER) == (None, None), "a sync started"
        window.click("Synchroniser…", role="push button")
        window.popup(title)
        window.press("Synchroniser")
        window.see("Synchronisation demandée : 2 Applications")
        # L8: the Applications that Argo CD accepted lose their check.
        window.gone("Applications sélectionnés")
        wait_deployed(cluster, "settings", "one", BOTH)
        wait_deployed(cluster, "extra", "extra", BOTH)
        wait_deployed(cluster, "extra", "extra", OTHER)
        in_row(window, BOTH, "Synced", "Healthy")
        in_row(window, OTHER, "Synced", "Healthy")

    with window.step("a version with two sources"):
        window.open_object("Applications", BOTH)
        # It drifted for minutes: the list of the problems still has it, and its page knows better.
        well_again(window)
        window.tab("Historique")
        # G5: the revision of the first source, and how many others.
        window.wait_for("the row does not count the other source",
                        lambda: "et 1 de plus" in version(window, 0))
        window.see("Source 1", "Source 2")
        pair(window, "Chemin", "^tests/kind/argo/one$")
        pair(window, "Chemin", "^tests/kind/argo/extra$")


def failing(window, cluster):
    with window.step("why an Application cannot be compared"):
        window.open_object("Applications", LOST)
        tab_by_key(window, "w", "Pourquoi")
        window.see(f"Argo CD signale ComparisonError pour {LOST}", "Cause racine",
                   "Argo CD ne peut pas comparer l'application à sa source", "nobody-wrote-it")
        window.shot("why an Application cannot be compared")
        window.click("Copier la chaîne", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        assert LOST in copied and "ComparisonError" in copied, copied
        # The word beside the button has no end of its own: it goes with the tab, for good.
        window.tab("YAML")
        window.gone("Copié dans le presse-papiers", timeout=2)
        window.tab("Pourquoi")
        window.see("Copier la chaîne")
        window.gone("Copié dans le presse-papiers", timeout=2)

    with window.step("why the last sync of an Application failed"):
        window.open_object("Applications", NOWHERE)
        sync(window, cluster, NOWHERE)
        window.press("Synchroniser")
        cluster.wait("the sync did not fail", lambda: status(cluster, NOWHERE).get(
            "operationState", {}).get("phase") == "Failed")
        pair(window, "Dernière opération", "^Failed$")
        window.tab("Pourquoi")
        window.see(f"La dernière synchro de {NOWHERE} a échoué", "Cause racine",
                   'namespaces "kd-win-nowhere" not found')
        window.tab("Historique")
        # G5: only the syncs that succeeded are there.
        window.see("L'historique est vide : aucune synchronisation complète n'a encore réussi")

    # Around the step: its picture and its text are those of an Application that is still there.
    try:
        with window.step("the health of a resource quotes an address and a token: neither is shown"):
            # Argo CD 3 keeps the health of the resources for itself. This is what an older one writes, in an
            # Application that the one of the cluster leaves alone.
            old = application(OLD, HOME, source=source("one"))
            old["metadata"]["annotations"] = {"argocd.argoproj.io/skip-reconcile": "true"}
            message = f"cannot pull https://reader:{ADDRESS_WITNESS}@kd-it.invalid/shop with Bearer {ADDRESS_WITNESS}"
            broken = {"group": "apps", "version": "v1", "kind": "Deployment", "namespace": HOME, "name": "web",
                      "status": "Synced", "health": {"status": "Degraded", "message": message}}
            apply(cluster, old)
            cluster.kubectl("-n", "argocd", "patch", APPS, OLD, "--type=merge", "-p", json.dumps({"status": {
                "sync": {"status": "Synced"}, "health": {"status": "Degraded"}, "resources": [broken]}}))
            window.open_object("Applications", OLD)
            for tab, words in (("Ressources", "cannot pull https://kd-it.invalid/shop with Bearer [redacted]"),
                               ("Vue d'ensemble", "Ressources à regarder")):
                window.tab(tab)
                window.see(words, "web", "Degraded")
                window.shot(f"a resource that fails, {tab}")
                # The Overview has the message in a tooltip only.
                said = " ".join(text for node in window.nodes()
                                for text in (node.name, node.text, node.value, node.tip) if text)
                assert "[redacted]" in said, f"« {tab} » does not have the message: this proves nothing"
                assert ADDRESS_WITNESS not in said and "reader:" not in said, f"« {tab} » shows a password"
    finally:
        cluster.kubectl("-n", "argocd", "delete", APPS, OLD, "--ignore-not-found", check=False)


def sets(window, cluster):
    with window.step("an ApplicationSet that goes step by step"):
        def stage(env):
            return {"matchExpressions": [{"key": "env", "operator": "In", "values": [env]}]}

        # The last step takes no Application by itself: somebody syncs them.
        stages = [stage("dev"), {**stage("prod"), "maxUpdate": 0}]
        apply(cluster, application_set(
            STEPS, elements((DEV, "dev"), (PROD, "prod")),
            strategy={"type": "RollingSync", "rollingSync": {"steps": stages}},
            syncPolicy={"applicationsSync": "sync"}))
        wait_deployed(cluster, "settings", "one", DEV)
        window.go("ApplicationSets")
        in_row(window, STEPS, "Progressing", "2")
        window.open_object("ApplicationSets", STEPS)
        window.see("Synchronisation par étapes : Argo CD en est à l'étape 2 sur 2.", timeout=90)
        window.see("Une étape ne commence qu'une fois toutes les Applications de l'étape d'avant Healthy.",
                   "Applications créées", DEV, PROD, "Générateurs", "2 éléments")
        pair(window, "Projet du modèle", f"^{PROJECT}$")
        pair(window, "Ce qu'il a le droit de faire", "^créer, modifier, supprimer$")
        pair(window, "Synchronisation progressive", "^2 étapes$")
        # G13: neither a parameter nor a value of a generator.
        assert ELEMENT_WITNESS not in window.said()
        window.shot("an ApplicationSet that waits")

    with window.step("its Applications, by step"):
        window.open_object("ApplicationSets", STEPS)
        window.click("Toutes (2)", role="push button")
        window.see("Étape 1", "env in (dev) · 1 Application",
                   "Étape 2", "env in (prod) · 1 Application · 0 à la fois")
        in_row(window, DEV, "Synced", "Healthy")
        in_row(window, PROD, "OutOfSync", "Waiting")
        assert ELEMENT_WITNESS not in window.said()
        assert deployed(cluster, "settings", PROD) is None

    with window.step("sync the Application that the last step leaves to somebody"):
        window.open_object("ApplicationSets", STEPS)
        window.tab("Applications")
        window.click(window.row(PROD))
        is_open(window, PROD)
        window.see(*AFTER_A_FAILURE)
        sync(window, cluster, PROD)
        window.press("Synchroniser")
        window.see(f"Synchronisation demandée : Application {PROD}")
        wait_deployed(cluster, "settings", "one", PROD)
        well_again(window)

    with window.step("open an Application of the set and come back"):
        window.open_object("ApplicationSets", STEPS)
        window.tab("Applications")
        window.click(window.row(PROD))
        is_open(window, PROD)
        # D1: one place back is what was open before it, not the list of its kind, never shown.
        window.key("ctrl+bracketleft")
        is_open(window, STEPS)

    with window.step("once the last step is done, the ApplicationSet waits for nothing"):
        window.open_object("ApplicationSets", STEPS)
        window.gone("Synchronisation par étapes", timeout=90)
        window.go("ApplicationSets")
        in_row(window, STEPS, "Up to date")

    lost = {"git": {
        "repoURL": f"https://reader:{ADDRESS_WITNESS}@kd-it.invalid/shop.git",
        "revision": "main", "directories": [{"path": "apps/*"}]}}
    one = elements(("kd-win-never", "dev"))
    failing_sets = [
        ("kd-win-no-repository", application_set("kd-win-no-repository", lost),
         "Argo CD n'arrive pas à lire le générateur git : rien n'est créé ni mis à jour depuis"),
        ("kd-win-no-parameter", application_set("kd-win-no-parameter", one, made="{{.nobody_gives_it}}"),
         "Le modèle ne va pas avec ce que donnent les générateurs : rien n'est créé ni mis à jour depuis"),
        ("kd-win-no-project", application_set("kd-win-no-project", one, project="kd-win-nobody-made-it"),
         "Certaines Applications ne sont pas valides : Argo CD ne les crée pas et ne les met pas à jour."),
    ]
    with window.step("the list says which ApplicationSets fail"):
        apply(cluster, *(made for _, made, _ in failing_sets), application_set("kd-win-empty", elements()))
        window.go("ApplicationSets")
        for name, _, _ in failing_sets:
            in_row(window, name, "Error", "0")
        in_row(window, "kd-win-empty", "Empty", "0")

    for name, _, why in failing_sets:
        with window.step(f"why {name} makes nothing"):
            window.open_object("ApplicationSets", name)
            window.see(why)
            # G13: the message of Argo CD, word for word, without a password.
            window.click("Copier le message", role="push button")
            window.see("Copié dans le presse-papiers")
            copied, said = flat(clipboard()), window.said()
            assert len(copied) > 20 and copied in said, copied
            for witness in (ELEMENT_WITNESS, ADDRESS_WITNESS):
                assert witness not in copied and witness not in said, f"{name} shows a password"
            if name == "kd-win-no-repository":
                window.see("chemins apps/* · révision main", "kd-it.invalid/shop.git")

    with window.step("the address of a generator loses its user name"):
        window.open_object("ApplicationSets", "kd-win-no-repository")
        window.see("kd-it.invalid/shop.git", "Conditions")
        # G13: in the message under the sentence, and in the conditions, which repeat it.
        assert "reader:" not in window.said(), "the user name of the address is on the page"

    with window.step("generators that find nothing are not an error"):
        window.open_object("ApplicationSets", "kd-win-empty")
        window.see("Les générateurs ne trouvent rien : il n'y a aucune Application à créer.",
                   "Pour Argo CD, ce n'est pas une erreur.", "0 élément")
        assert not window.find("Copier le message"), "there is no message to copy"

    # G14: this Argo CD writes the Applications of a set. The app says "none", not that it is too old.
    with window.step("an ApplicationSet that made nothing says none"):
        window.open_object("ApplicationSets", "kd-win-no-parameter")
        window.see("Aucune Application n'a été créée.")
        assert "à partir de la version 2.12" not in window.said()
        assert cluster.get(APPS, "kd-win-never", "argocd") is None


def what_changed(window):
    with window.step("what changed has the syncs, with a commit cut as everywhere (J1)"):
        window.go("Ce qui a changé")
        tab_by_key(window, "3", "Argo CD")
        # Not one character more than the 12 of the other pages.
        commit = rf"révision\s*{COMMIT[:12]}(?![0-9a-f])"
        line = re.compile(rf"({SHOP}|{OTHER})\s*synchronisée.*{commit}.*lancée à la main")
        # The app reads the Applications every two minutes: a sync comes here some time after it.
        window.wait_for("no sync has the 12 characters of its commit", lambda: any(
            node.role == "list item" and line.search(node.name) for node in window.nodes()), 150)
        window.shot("the syncs among what changed")
        tab_by_key(window, "1", "Tout")
