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
    """A repository of this computer that holds `chart`, and that helm knows as `local`."""
    with tempfile.TemporaryDirectory() as folder:
        local("package", chart, "--destination", folder)
        local("repo", "index", folder)
        server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), functools.partial(Quiet, directory=folder))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        local("repo", "add", "local", f"http://127.0.0.1:{server.server_port}")
        try:
            yield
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


def releases(window):
    """The list of the releases. A step that failed may have left an editor: it asks before it goes."""
    window.click(window.entry("Releases"))
    leave = window.wait_for(
        "the release stays open over the list",
        lambda: window.find("Abandonner", role="push button") or not window.object())
    if leave is not True:
        window.click(leave)
    window.go("Releases")


def says(window, name, text, timeout=60):
    """The row of `name` says `text`. The list follows the Secrets of Helm."""
    window.wait_for(
        f"the row {name!r} does not say {text!r}",
        lambda: text in window.row(name).words(), timeout,
    )


def open_release(window, release):
    releases(window)
    window.click(window.row(release))
    window.wait_for("the release is not open", lambda: window.find(release, role="heading"))
    window.see("Historique")


def content(window, part):
    """One of the four parts of the content, whose name may end with a count."""
    window.click(re.compile(rf"^{part}\s*\d*$"))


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
    for node in window.nodes():
        if node.id == "helm-values" or (node.role in FIELDS and node.name == "Valeurs"):
            return node
    return None


def is_off(window, name):
    """The button `name` is there and cannot be pressed."""
    button = window.find(name, role="push button")
    return button is not None and "disabled" in button.states


def press(window, name):
    """Presses a button once it can be: helm is looked for, or two revisions are compared."""
    def look():
        button = window.find(name, role="push button")
        return button if button and "disabled" not in button.states else None
    window.click(window.wait_for(f"the button {name!r} cannot be pressed", look, 60))


def prepare(window, release):
    """Opens the page that prepares an upgrade."""
    open_release(window, release)
    press(window, "Mettre à jour…")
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
    press(window, "Voir ce qui change")
    window.see("Ce qui change avec la révision", "Calculé par helm sans rien modifier dans le cluster.",
               timeout=60)


def popup(window, action, title):
    """Opens the popup of an action. Its button ignores the first 500 ms (L8)."""
    press(window, action)
    window.see(title)
    time.sleep(0.7)


def upgrade(window, release):
    """The change that is on the page, confirmed."""
    popup(window, "Mettre à jour…", f"Mettre à jour la release {release}")
    window.click("Mettre à jour", role="push button")


def play(window, cluster):
    folder = tempfile.mkdtemp()

    with window.step("no release yet"):
        # The app has just opened: it is still asking the cluster what it serves.
        window.wait_for("no Releases in the sidebar", lambda: window.find("Releases", role="link"), 60)
        releases(window)
        window.see("Aucune release Helm")

    with window.step("install two releases with helm: their rows come by themselves"):
        releases(window)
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
        releases(window)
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

    with window.step("open an object of a release, then come back to the release"):
        open_release(window, "web")
        open_deployment(window)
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
        press(window, "Revenir en arrière…")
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
        window.click(re.compile(r"^Pods( [\d\s]+)?$"), role="link")
        window.see(question)
        window.click("Abandonner", role="push button", whole=False)
        window.wait_for("the Pods are not there", lambda: window.heading() == "Pods")

    with window.step("values with a second document are refused"):
        before = history(cluster, "web")
        prepare(window, "web")
        window.click(editor(window))
        # The values end with a line break: this is an empty line. `type` cannot write one.
        window.key("ctrl+End")
        window.type("---")
        window.key("Return")
        window.type("greeting: three")
        window.wait_for("the second document is not on lines of its own",
                        lambda: "\n---\ngreeting: three" in editor(window).value)
        press(window, "Voir ce qui change")
        window.see("Les valeurs contiennent un second document YAML, ligne")
        assert history(cluster, "web") == before

    with window.step("an address with a password is refused"):
        prepare(window, "web")
        window.click("Une adresse", whole=False)
        window.fill("Adresse", "https://user:witness@charts.kd-it.invalid", role="entry", whole=False)
        press(window, "Voir ce qui change")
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
        window.click("Modifier", role="push button")
        window.wait_for("the editor did not come back", lambda: editor(window))
        assert "greeting: two" in editor(window).value, "what was typed is lost"
        assert history(cluster, "web") == before, "the simulation wrote a revision"
        assert greeting(cluster, "web") == "one"

    with window.step("upgrade with new values: cancelled, then confirmed"):
        before = history(cluster, "web")
        old, new = before[-1][0], before[-1][0] + 1
        title = "Mettre à jour la release web"
        prepare(window, "web")
        write(window, cluster, "web", greeting="two", password=SECOND, replicas=2, hook="ok")
        simulate(window)
        popup(window, "Mettre à jour…", title)
        window.see(f"Révision {old} → {new}", "kd-it-web 1.0.0", "3 modifiés",
                   "Mettre à jour la release avec helm", "Avant, le chart lance : Job web-before.")
        box = window.find(f"Revenir à la révision {old} si la mise à jour échoue", role="check box")
        assert box and "checked" not in box.states, "the box of the way back"
        window.shot("the popup of an upgrade")
        window.key("Escape")
        window.gone(title)
        popup(window, "Mettre à jour…", title)
        window.click("Annuler", role="push button")
        window.gone(title)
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
        releases(window)
        window.click("Actions sur web")
        window.click("Revenir en arrière…", whole=False)
        window.see("Vers quelle révision ?", f"sous le numéro {latest + 1}")
        current = window.find(f"Révision {latest}, deployed")
        assert current and "disabled" in current.states, "the revision in place can be chosen"
        window.click("Révision 1, superseded")
        window.wait_for("the two revisions are not compared", lambda: (
            window.find("Revenir à la révision 1…", role="push button")
            and not is_off(window, "Revenir à la révision 1…")), 60)
        window.see("ConfigMap", "greeting", "valeur masquée")
        said = window.said()
        assert FIRST not in said and SECOND not in said, "a password is on the page"
        window.shot("what a roll back changes")
        popup(window, "Revenir à la révision 1…", title)
        window.see(f"Révision {latest} → {latest + 1}", "Revenir à la révision 1 de la release avec helm")
        window.key("Escape")
        window.gone(title)
        time.sleep(1)
        assert history(cluster, "web") == before, "a cancelled roll back was sent"
        popup(window, "Revenir à la révision 1…", title)
        window.click("Revenir en arrière", role="push button")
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
        releases(window)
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
        press(window, "Revenir en arrière…")
        window.see(f"Revenir à la révision {worked}", "Vers quelle révision ?")
        popup(window, f"Revenir à la révision {worked}…", f"Revenir à la révision {worked} de la release shop")
        window.click("Revenir en arrière", role="push button")
        window.see(f"shop est revenue à la révision {worked}, sous le numéro {latest + 1}", timeout=90)
        becomes(cluster, "shop", (latest + 1, "deployed"))

    with window.step("an upgrade that fails goes back by itself when the box is ticked"):
        old = last(cluster, "shop")
        prepare(window, "shop")
        write(window, cluster, "shop", greeting="two", hook="fail")
        simulate(window)
        popup(window, "Mettre à jour…", "Mettre à jour la release shop")
        box = f"Revenir à la révision {old} si la mise à jour échoue"
        window.click(box, role="check box")
        def ticked():
            found = window.find(box, role="check box")
            return found and "checked" in found.states
        window.wait_for("the box is not ticked", ticked)
        # The popup is made again with the other choice: its button waits again.
        time.sleep(0.7)
        window.click("Mettre à jour", role="push button")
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
        releases(window)
        window.row("shop")
        helm(cluster, "shop", "uninstall", "shop")
        window.wait_for("the release is still in the list",
                        lambda: "shop" not in [cell for row in window.rows() for cell in row], timeout=60)
        window.row("web")

    shutil.rmtree(folder, ignore_errors=True)
