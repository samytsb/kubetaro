"""The releases of Helm: what one holds, an upgrade (new values, a folder, a repository), one that is
refused, one that fails, one that is stopped, and a roll back. H1 to H9 of docs/behaviour.md.

The chart is tests/kind/charts/web: a ConfigMap, a Secret, a Deployment, and a Job before an upgrade
that can fail. `helm` itself installs the releases and says what became of them.
"""

import contextlib
import functools
import http.server
import json
import pathlib
import re
import shutil
import subprocess
import tempfile
import threading
import time

from cluster import BUSYBOX, KIND
from window import FIELDS, Failed, clipboard

CHART = KIND / "charts" / "web"
# The title of the popup of any action.
PROTECTED = "Action protégée sur kind-kd-it"
# Two releases, each in its namespace: `web` for what goes well, `shop` for what does not.
SPACES = {"web": "kd-win-helm", "shop": "kd-win-helm-fails"}
FIRST, SECOND = "first-witness", "second-witness"


# --- helm, beside the app -------------------------------------------------------------------


def local(*arguments, text=None):
    """What helm prints."""
    done = subprocess.run(["helm", *map(str, arguments)], input=text, capture_output=True,
                          text=True, check=False, timeout=180)
    if done.returncode != 0:
        raise Failed(f"helm {arguments[0]}: {done.stderr.strip()[-600:]}")
    return done.stdout


def helm(cluster, release, *arguments, text=None):
    """What helm prints of a release of the cluster."""
    return local(*arguments, "--namespace", SPACES[release], "--kubeconfig", cluster.kubeconfig,
                 "--kube-context", cluster.context, text=text)


def install(cluster, release):
    helm(cluster, release, "install", release, CHART, "--create-namespace", "--values=-", text=(
        f"greeting: one\nimage: {BUSYBOX}\npassword: {FIRST}\nreplicas: 1\n"))


def history(cluster, release):
    """The revisions as helm says them, the oldest first: `[(1, "superseded"), (2, "deployed")]`."""
    said = json.loads(helm(cluster, release, "history", release, "--output", "json"))
    return [(one["revision"], one["status"]) for one in said]


def last(cluster, release):
    return history(cluster, release)[-1][0]


def becomes(cluster, release, *ends):
    """Waits until the history of a release ends with `ends`."""
    cluster.wait(
        f"the history of {release} does not end with {ends}",
        lambda: tuple(history(cluster, release)[-len(ends):]) == ends, timeout=120,
    )


def greeting(cluster, release):
    return cluster.get("configmap", release, SPACES[release])["data"]["greeting"]


def copy_of_chart(folder, version, *changes):
    """The chart in another folder, at another version, with some `(old, new)` in its templates."""
    chart = pathlib.Path(folder) / f"web-{version}"
    shutil.copytree(CHART, chart)
    about = chart / "Chart.yaml"
    about.write_text(about.read_text().replace("version: 1.0.0", f"version: {version}"))
    for old, new in changes:
        found = [file for file in (chart / "templates").iterdir() if old in file.read_text()]
        assert found, f"no template has {old!r}"
        for file in found:
            file.write_text(file.read_text().replace(old, new))
    return chart


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


@contextlib.contextmanager
def repository(chart):
    """A repository of this computer that holds `chart`, and that helm knows as `local`. Gives what
    publishes another chart there."""
    with tempfile.TemporaryDirectory() as folder:
        def publish(one):
            local("package", one, "--destination", folder)
            local("repo", "index", folder)
        publish(chart)
        server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), functools.partial(Quiet, directory=folder))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        local("repo", "add", "local", f"http://127.0.0.1:{server.server_port}")
        try:
            yield publish
        finally:
            local("repo", "remove", "local")
            server.shutdown()


@contextlib.contextmanager
def panel_gives(folder):
    """The panel of the system gives `folder`, as if somebody had chosen it there.

    It is a window of another program. On a screen without a portal the app runs `zenity` and reads
    the path it prints: this one prints it at once.
    """
    program = pathlib.Path(shutil.which("helm")).with_name("zenity")
    assert not program.exists(), "this zenity is not ours"
    program.write_text(f"#!/bin/sh\nprintf '%s\\n' '{folder}'\n")
    program.chmod(0o755)
    try:
        yield
    finally:
        program.unlink()


# --- what somebody does ---------------------------------------------------------------------


def says(window, name, text, timeout=60):
    """The row of `name` says `text`. The list follows the Secrets of Helm."""
    window.wait_for(
        f"the row {name!r} does not say {text!r}",
        lambda: text in window.row(name).words(), timeout,
    )


def open_release(window, release):
    # The step before may have left what it prepared: the page of the release would ask before it goes.
    leave = window.find("Annuler", role="push button")
    if leave:
        window.click(leave)
    window.open_object("Releases", release)
    window.see("Historique")


def content(window, part):
    """One of the four parts of the content, whose name may end with a count."""
    window.click(part, role="radio button", whole=False)


def show_values(window):
    """What was given at the install or the upgrade: the app keeps the part that was read last."""
    window.click("Afficher le contenu", role="push button")
    content(window, "Valeurs définies")


def open_deployment(window):
    """The Deployment of the release that is open, from the objects of its content."""
    show_values(window)
    window.see("greeting: one")
    content(window, "Objets")
    window.click(window.wait_for("no link to the Deployment", lambda: next(
        (node for node in window.nodes()
         if node.role == "link" and node.tip == "Ouvrir Deployment web"), None)))
    window.see("Deployment dans", SPACES["web"])


def editor(window):
    """The field of the values. The title over it has the same name."""
    return window.find("Valeurs", role=FIELDS)


def is_off(window, name):
    """The button `name` is there and cannot be pressed."""
    button = window.find(name, role="push button")
    return button is not None and "disabled" in button.states


def prepare(window, release):
    """Opens the page that prepares an upgrade."""
    open_release(window, release)
    # helm is looked for when a release opens.
    window.press("Mettre à jour…", timeout=60)
    window.see("Préparer la révision", "Rien n'est envoyé au cluster avant votre confirmation.")
    window.wait_for("the values are not there", lambda: editor(window))


def write(window, cluster, release, **values):
    """Types some values, as somebody who goes to their line with the keyboard."""
    given = helm(cluster, release, "get", "values", release, "--output", "json")
    # One value a line, in the order of the alphabet: Helm keeps them as JSON.
    lines = sorted(json.loads(given))
    window.click(editor(window))
    for name, value in values.items():
        if name in lines:
            window.key("ctrl+Home", *["Down"] * lines.index(name), "Home", "shift+End")
        else:
            window.key("ctrl+End", "Return")
        window.type(f"{name}: {value}")
        window.wait_for(f"the editor does not have {name}: {value}",
                        lambda line=f"{name}: {value}": line in editor(window).value)


def simulate(window):
    window.press("Voir ce qui change", timeout=60)
    window.see("Ce qui change avec la révision", "Calculé par helm sans rien modifier dans le cluster.",
               timeout=60)


def ask(window, action, *facts):
    """Opens the popup of an action, which says `facts`. Two revisions may still be compared before."""
    window.press(action, timeout=60)
    window.popup(PROTECTED, *facts)


def upgrade(window, release):
    """The change that is on the page, confirmed."""
    ask(window, "Mettre à jour…", f"Mettre à jour la release {release}")
    window.press("Mettre à jour")


def play(window, cluster):
    folder = tempfile.mkdtemp()

    with window.step("no release yet"):
        # The app has just opened: it is still asking the cluster what it serves.
        window.entry("Releases", timeout=60)
        window.go("Releases")
        window.see("Aucune release Helm")

    with window.step("install two releases with helm: their rows come by themselves"):
        window.go("Releases")
        install(cluster, "web")
        install(cluster, "shop")
        for release, namespace in SPACES.items():
            says(window, release, "deployed")
            says(window, release, namespace)
            cluster.ready("deployment", release, namespace)

    with window.step("read a release"):
        open_release(window, "web")
        window.see("deployed", "Contenu de la révision 1", "L'app ne le lit qu'à votre demande")
        assert window.find("Révision 1, deployed", whole=False), "its first revision is not there"
        # helm is looked for when a release opens.
        window.wait_for("nothing to change it", lambda: window.find("Mettre à jour…", role="push button"))
        assert window.find("Revenir en arrière…", role="push button"), "no way back"
        assert FIRST not in window.said(), "a value shows without being asked for"

    with window.step("a release cannot be edited, deleted nor uninstalled here"):
        never = re.compile(r"^(Éditer|Supprimer|Désinstaller)")
        open_release(window, "web")
        window.wait_for("nothing to change it", lambda: window.find("Mettre à jour…", role="push button"))
        assert window.find(never) is None, "in its detail"
        for tab in ("Événements", "YAML"):
            assert window.find(tab, role="page tab", whole=False) is None, tab
        window.go("Releases")
        window.click("Actions sur web")
        window.wait_for("the menu of the row", lambda: window.find("Mettre à jour…", whole=False))
        assert window.find(never) is None, "in the menu of its row"
        window.key("Escape")

    with window.step("read its values, its notes and its objects"):
        open_release(window, "web")
        show_values(window)
        window.see("kd-it-web 1.0.0", "greeting: one", f"password: {FIRST}")
        # What was not given at the install is only in all the values.
        assert "hook: none" not in window.said()
        content(window, "Toutes les valeurs")
        window.see("hook: none", "greeting: one")
        window.click("Copier", role="push button")
        window.see("Copié · pensez à vider le presse-papiers")
        copied = clipboard()
        assert "hook: none" in copied and "greeting: one" in copied, copied
        content(window, "Notes")
        window.see("web says one.")
        content(window, "Objets")
        tips = [node.tip for node in window.nodes() if node.role == "link"]
        for kind in ("ConfigMap", "Secret", "Deployment"):
            assert f"Ouvrir {kind} web" in tips, f"no link to the {kind}: {tips}"
        window.shot("the objects of a release")
        content(window, "Valeurs définies")
        window.see("greeting: one")
        window.click("Masquer", role="push button")
        window.gone("greeting: one", FIRST)

    with window.step("Escape right after the content of a release is shown: back to the list"):
        open_release(window, "web")
        window.click("Afficher le contenu", role="push button")
        window.see("Valeurs définies", "Masquer")
        # The button that was pressed says "Masquer" now: the keys are still read (V10, Focus).
        window.key("Escape")
        window.wait_for("the page of the release stays", lambda: not window.object())
        assert "selected" in window.row("web").states, "web is not the current row"

    with window.step("open an object of a release, then come back to the release"):
        open_release(window, "web")
        open_deployment(window)
        window.see("1 Pod prêt sur 1")
        window.shot("a Deployment with one Pod")
        # One press: nobody opened the list of the Deployments (K4, D1).
        window.key("ctrl+bracketleft")
        window.see("Contenu de la révision 1", "Afficher le contenu")
        assert "greeting: one" not in window.said(), "the content was kept"

    with window.step("the content of a release is not kept once an object of it was opened"):
        open_release(window, "web")
        open_deployment(window)
        open_release(window, "web")
        window.see("Contenu de la révision 1", "Afficher le contenu")
        assert "greeting: one" not in window.said(), "the content was kept"

    with window.step("a release with one revision has nowhere to go back to"):
        open_release(window, "web")
        window.press("Revenir en arrière…", timeout=60)
        window.see("Cette release n'a aucune révision plus ancienne vers laquelle revenir.")
        window.click("Annuler", role="push button")
        window.see("Historique")

    with window.step("change a value, put it back, leave without a question"):
        prepare(window, "web")
        write(window, cluster, "web", greeting="two")
        window.see("1 ligne modifiée")
        window.click("Rétablir", role="push button")
        window.gone("1 ligne modifiée")
        assert "greeting: one" in editor(window).value, editor(window).value
        write(window, cluster, "web", greeting="two")
        window.click("Annuler", role="push button")
        window.see("Historique")
        window.gone("Préparer la révision")

    with window.step("leaving a changed editor asks first"):
        question = "Abandonner les modifications ?"
        prepare(window, "web")
        write(window, cluster, "web", greeting="two")
        # The first Escape leaves the field, the second one the page.
        window.key("Escape")
        assert question not in window.said()
        window.key("Escape")
        window.see(question)
        window.click("Continuer l'édition", role="push button", whole=False)
        window.gone(question)
        assert "greeting: two" in editor(window).value, "what was typed is lost"
        window.click(window.entry("Pods"))
        window.see(question)
        window.click("Abandonner", role="push button", whole=False)
        window.wait_for("the Pods are not there", lambda: window.heading() == "Pods")

    with window.step("values with a second document are refused"):
        before = history(cluster, "web")
        prepare(window, "web")
        window.click(editor(window))
        # The values end with a line break: this is an empty line.
        window.key("ctrl+End")
        window.type("---\ngreeting: three")
        # What a field holds is read on one line: the space before "---" and the one after it are line breaks.
        window.wait_for("the second document is not on lines of its own",
                        lambda: editor(window).value.endswith(" --- greeting: three"))
        window.press("Voir ce qui change", timeout=60)
        window.see("Les valeurs contiennent un second document YAML, ligne")
        assert history(cluster, "web") == before

    with window.step("an address with a password is refused"):
        prepare(window, "web")
        window.click("Une adresse", whole=False)
        window.fill("Adresse", "https://user:witness@charts.kd-it.invalid", role="entry", whole=False)
        window.press("Voir ce qui change", timeout=60)
        window.see("Cette adresse contient un mot de passe")

    with window.step("see what new values change, before anything is sent"):
        before = history(cluster, "web")
        after = before[-1][0] + 1
        prepare(window, "web")
        write(window, cluster, "web", greeting="two", password=SECOND, replicas=2, hook="ok")
        simulate(window)
        window.see(f"Ce qui change avec la révision {after}", "3 modifiés", "1 valeur masquée",
                   "Lancé par le chart", "web-before", "avant la mise à jour")
        # The Secret has the password, and so does the ConfigMap: neither may show it.
        said = window.said()
        assert FIRST not in said and SECOND not in said, "a password is on the page"
        window.shot("what an upgrade changes")
        first = window.find(re.compile(" modifié$"), role="push button")
        window.click("Modifier", role="push button")
        window.wait_for("the editor did not come back", lambda: editor(window))
        assert "greeting: two" in editor(window).value, "what was typed is lost"
        assert history(cluster, "web") == before, "the simulation wrote a revision"
        assert greeting(cluster, "web") == "one"
        assert "expanded" in first.states, "the first object that changes is folded (H7)"

    with window.step("upgrade with new values: cancelled, then confirmed"):
        before = history(cluster, "web")
        old, new = before[-1][0], before[-1][0] + 1
        title = "Mettre à jour la release web"
        prepare(window, "web")
        write(window, cluster, "web", greeting="two", password=SECOND, replicas=2, hook="ok")
        simulate(window)
        ask(window, "Mettre à jour…", title, f"Révision {old} → {new}", "kd-it-web 1.0.0", "3 modifiés",
            "Mettre à jour la release avec helm", "Avant, le chart lance : Job web-before.")
        box = window.find(f"Revenir à la révision {old} si la mise à jour échoue", role="check box")
        assert box and "checked" not in box.states, "the box of the way back"
        window.shot("the popup of an upgrade")
        window.key("Escape")
        window.closed(PROTECTED)
        ask(window, "Mettre à jour…", title)
        window.press("Annuler")
        window.closed(PROTECTED)
        time.sleep(1)
        assert history(cluster, "web") == before, "a cancelled upgrade was sent"
        upgrade(window, "web")
        window.see(f"web est à la révision {new}", timeout=90)
        becomes(cluster, "web", (old, "superseded"), (new, "deployed"))
        assert greeting(cluster, "web") == "two"
        assert cluster.get("deployment", "web", SPACES["web"])["spec"]["replicas"] == 2
        window.wait_for("the history does not have it",
                        lambda: window.find(f"Révision {new}, deployed", whole=False))
        window.gone("Mise à jour vers la révision")

    with window.step("upgrade to the chart of a folder"):
        old = last(cluster, "web")
        chart = copy_of_chart(folder, "1.1.0")
        prepare(window, "web")
        window.click("Un fichier de cet ordinateur", whole=False)
        assert is_off(window, "Voir ce qui change"), "no chart was chosen yet"
        with panel_gives(chart):
            window.click("Choisir un dossier…", role="push button")
            window.see(str(chart))
        write(window, cluster, "web", greeting="three")
        simulate(window)
        window.see("1.0.0 → 1.1.0", "1 modifié")
        upgrade(window, "web")
        window.see(f"web est à la révision {old + 1}", timeout=90)
        becomes(cluster, "web", (old + 1, "deployed"))
        assert greeting(cluster, "web") == "three"
        window.click("Afficher le contenu", role="push button")
        window.see("kd-it-web 1.1.0")

    with window.step("read the versions of a repository again with Enter, then go on with Tab"):
        def is_read():
            """What was asked is there: "Actualiser" is dimmed until then, and keeps the keys."""
            window.wait_for("the versions are still being read", lambda: (
                window.find("Actualiser", role="push button") and not is_off(window, "Actualiser")), 60)
            held = window.focused()
            assert held and held.name == "Actualiser", f"the keys went to {held and held.name!r}"
        with repository(copy_of_chart(folder, "1.1.5")) as publish:
            prepare(window, "web")
            window.click("Une autre version", whole=False)
            window.see("local/kd-it-web", "1.1.5", timeout=60)
            window.click("Actualiser", role="push button")
            is_read()
            # The next one is there only if Enter asks helm once more.
            publish(copy_of_chart(folder, "1.1.6"))
            window.key("Return")
            window.see("1.1.6", timeout=60)
            is_read()
            window.shot("the versions of a repository, read again")
        # Tab goes to the next region, Shift+Tab comes back: Escape is then for the page.
        window.key("Tab")
        window.wait_for("Tab goes nowhere", lambda: (
            (held := window.focused()) and held.name != "Actualiser"))
        window.key("shift+Tab", "Escape")
        window.see("Historique")
        window.gone("Préparer la révision")

    with window.step("upgrade to another version of a repository"):
        old = last(cluster, "web")
        with repository(copy_of_chart(folder, "1.2.0")):
            prepare(window, "web")
            window.click("Une autre version", whole=False)
            window.see("local/kd-it-web", "la plus récente")
            window.click("Actualiser", role="push button")
            window.gone("Lecture des versions…", timeout=60)
            window.click(re.compile(r"^1\.2\.0"))
            write(window, cluster, "web", greeting="four")
            simulate(window)
            window.see("→ 1.2.0", "1 modifié")
            upgrade(window, "web")
            window.see(f"web est à la révision {old + 1}", timeout=90)
        becomes(cluster, "web", (old + 1, "deployed"))
        listed = json.loads(helm(cluster, "web", "list", "--output", "json"))
        assert listed[0]["chart"] == "kd-it-web-1.2.0", listed
        assert greeting(cluster, "web") == "four"

    with window.step("the content goes when the release changes elsewhere"):
        open_release(window, "web")
        show_values(window)
        window.see("image:")
        helm(cluster, "web", "upgrade", "web", CHART, "--reuse-values", "--set", "greeting=elsewhere")
        window.see("La release a changé : contenu masqué", timeout=60)
        said = window.said()
        assert "greeting:" not in said and FIRST not in said and SECOND not in said

    with window.step("read an older revision from the history"):
        open_release(window, "web")
        window.click("Révision 1,", whole=False)
        content(window, "Valeurs définies")
        window.see("Contenu de la révision 1", "greeting: one")

    with window.step("roll back from the menu of the row: cancelled, then confirmed"):
        before = history(cluster, "web")
        latest = before[-1][0]
        title = "Revenir à la révision 1 de la release web"
        window.go("Releases")
        window.click("Actions sur web")
        window.click("Revenir en arrière…", whole=False)
        window.see("Vers quelle révision ?", f"sous le numéro {latest + 1}")
        current = window.find(f"Révision {latest}, deployed")
        assert current and "disabled" in current.states, "the revision in place can be chosen"
        window.click("Révision 1, superseded")
        # Two revisions are compared first.
        window.see("ConfigMap", "greeting", "valeur masquée", timeout=60)
        said = window.said()
        assert FIRST not in said and SECOND not in said, "a password is on the page"
        window.shot("what a roll back changes")
        ask(window, "Revenir à la révision 1…", title, f"Révision {latest} → {latest + 1}",
            "Revenir à la révision 1 de la release avec helm")
        window.key("Escape")
        window.closed(PROTECTED)
        time.sleep(1)
        assert history(cluster, "web") == before, "a cancelled roll back was sent"
        ask(window, "Revenir à la révision 1…", title)
        window.press("Revenir en arrière")
        window.see(f"web est revenue à la révision 1, sous le numéro {latest + 1}", timeout=90)
        becomes(cluster, "web", (latest + 1, "deployed"))
        assert greeting(cluster, "web") == "one"
        assert cluster.get("deployment", "web", SPACES["web"])["spec"]["replicas"] == 1

    with window.step("an upgrade that fails says why, and stays until it is closed"):
        old = last(cluster, "shop")
        prepare(window, "shop")
        write(window, cluster, "shop", greeting="two", hook="fail")
        simulate(window)
        upgrade(window, "shop")
        failed = f"La mise à jour vers la révision {old + 1} a échoué"
        window.see(failed, "Ce que helm a répondu :", f"Revenir à la révision {old}…", timeout=120)
        window.shot("an upgrade that failed")
        becomes(cluster, "shop", (old, "deployed"), (old + 1, "failed"))
        assert greeting(cluster, "shop") == "one"
        window.go("Releases")
        says(window, "shop", "failed")
        open_release(window, "shop")
        window.see(failed)
        window.click("Fermer", role="push button")
        window.gone(failed)

    with window.step("go back after the failure: the last revision that worked is chosen"):
        revisions = history(cluster, "shop")
        latest = revisions[-1][0]
        worked = [number for number, status in revisions if status in ("deployed", "superseded")][-1]
        open_release(window, "shop")
        window.press("Revenir en arrière…", timeout=60)
        window.see(f"Revenir à la révision {worked}", "Vers quelle révision ?")
        ask(window, f"Revenir à la révision {worked}…", f"Revenir à la révision {worked} de la release shop")
        window.press("Revenir en arrière")
        window.see(f"shop est revenue à la révision {worked}, sous le numéro {latest + 1}", timeout=90)
        becomes(cluster, "shop", (latest + 1, "deployed"))

    with window.step("an upgrade that fails goes back by itself when the box is ticked"):
        old = last(cluster, "shop")
        prepare(window, "shop")
        write(window, cluster, "shop", greeting="two", hook="fail")
        simulate(window)
        ask(window, "Mettre à jour…", "Mettre à jour la release shop")
        box = f"Revenir à la révision {old} si la mise à jour échoue"
        window.click(box, role="check box")
        def ticked():
            found = window.find(box, role="check box")
            return found and "checked" in found.states
        window.wait_for("the box is not ticked", ticked)
        window.press("Mettre à jour")
        window.see(f"La mise à jour vers la révision {old + 1} a échoué",
                   f"helm a remis la révision {old}.", timeout=150)
        becomes(cluster, "shop", (old + 1, "failed"), (old + 2, "deployed"))
        assert greeting(cluster, "shop") == "one"
        window.click("Fermer", role="push button")

    with window.step("stop an upgrade that runs"):
        old = last(cluster, "shop")
        # Its Job before the upgrade lasts longer than this step.
        chart = copy_of_chart(folder, "1.3.0", ("exit 0", "sleep 300"))
        prepare(window, "shop")
        window.click("Un fichier de cet ordinateur", whole=False)
        with panel_gives(chart):
            window.click("Choisir un dossier…", role="push button")
            window.see(str(chart))
        write(window, cluster, "shop", greeting="two", hook="ok")
        simulate(window)
        upgrade(window, "shop")
        window.see(f"Mise à jour vers la révision {old + 1}", "En cours depuis")
        # One change at a time.
        for action in ("Mettre à jour…", "Revenir en arrière…"):
            assert is_off(window, action), action
        window.click("Arrêter…", role="push button")
        window.see(f"Helm marquera la révision {old + 1} comme échouée.")
        window.click("Laisser finir", role="push button")
        window.see("En cours depuis")
        window.click("Arrêter…", role="push button")
        window.click("Arrêter", role="push button")
        window.see(f"La mise à jour vers la révision {old + 1} a été arrêtée", timeout=60)
        becomes(cluster, "shop", (old + 1, "failed"))
        assert greeting(cluster, "shop") == "one"
        window.click("Fermer", role="push button")

    with window.step("uninstall a release with helm: its row goes"):
        # Its row is the current one after this: no row moves, and none leaves, before R.
        open_release(window, "shop")
        window.go("Releases")
        helm(cluster, "shop", "uninstall", "shop")
        window.wait_for("the row of a release that is gone can still be checked",
                        lambda: window.find("Sélectionner shop", role="check box") is None, 60)
        gone = window.row("shop")
        window.key("shift+r")
        window.wait_for("the release is still in the list",
                        lambda: "shop" not in [cell for row in window.rows() for cell in row])
        window.row("web")
        assert gone.name == "supprimé", "nothing but a line through its words said that it was gone"

    shutil.rmtree(folder, ignore_errors=True)
