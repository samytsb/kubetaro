"""The lists and the keyboard: what somebody does all day, on every page.

Rules of docs/behaviour.md: V1 to V4 and V8 to V10 (the lists, their tokens, their columns, their rows), K1 to K6
(the keys, the palette, the shortcuts sheet), L2 and P3 (the context picker), O7 and O9 (the sidebar). The command
key of the rules is Ctrl here.

Most steps work on five Pods of a namespace of their own: every order is known, and a small page is read faster than
the sixty Pods of the cluster. The fixtures of tests/kind are only looked at.
"""

import json
import re
import time

from cluster import BUSYBOX
from window import Failed, clipboard, flat, held, run

NS = "kd-win-lists"
# The order the app gives by itself (V1): the severity, then the name.
FIRST = ["delta", "echo", "alpha", "bravo", "charlie"]
MAPS = ["blue", "green", "kube-root-ca.crt"]
CHECK_ALL = "Sélectionner toutes les lignes affichées"
# Why an action on a row that was deleted is dimmed.
GONE = "Cet objet n'existe plus"

# What somebody clicks one after the other: a column, how the list then names its order, and its rows. A second click
# on a column turns it over. Rows that are equal are in the order of their names, both ways.
BY_NAME = [
    ("Nom", "Tri : nom ↑", ["alpha", "bravo", "charlie", "delta", "echo"]),
    ("Nom", "Tri : nom ↓", ["echo", "delta", "charlie", "bravo", "alpha"]),
]
BY_STATE = [
    ("Ready", "Tri : ready ↑", ["delta", "echo", "alpha", "bravo", "charlie"]),
    ("Statut", "Tri : statut ↑", ["delta", "echo", "alpha", "bravo", "charlie"]),
    ("Statut", "Tri : statut ↓", ["alpha", "bravo", "charlie", "echo", "delta"]),
    # A Pod without a node comes first.
    ("Node", "Tri : node ↑", ["echo", "alpha", "bravo", "charlie", "delta"]),
]
BY_NUMBER = [
    # The restarts start with the largest number.
    ("Redémarrages", "Tri : redémarrages ↓", ["charlie", "alpha", "bravo", "delta", "echo"]),
    ("Redémarrages", "Tri : redémarrages ↑", ["alpha", "bravo", "delta", "echo", "charlie"]),
    # The smallest age is the last Pod made (see `prepare`).
    ("Âge", "Tri : âge ↑", ["bravo", "delta", "echo", "alpha", "charlie"]),
    ("Âge", "Tri : âge ↓", ["charlie", "alpha", "echo", "delta", "bravo"]),
]

# The keys of the shortcuts sheet (K6), group by group, as a PC keyboard names them in French.
SHEET_KEYS = {
    "Partout": "Ctrl K Ctrl O Ctrl Maj N Ctrl J Ctrl 5 G I G C G O G P G E G A Ctrl [ Tab Maj Tab b ?",
    "Listes": "j k ↑ ↓ Entrée esc 1 4 / c Maj F10 ≣ x Maj ↑ Maj ↓ Ctrl A esc Maj R",
}
# What these keys do, as the sheet says it. The steps of this file press the keys of each line.
ANYWHERE = [
    "Rechercher ou lancer", "Changer de contexte", "Changer de namespace", "Assistant", "Écrire dans le terminal",
    "Aller à Problèmes", "Aller à Ce qui a changé", "Aller à Vue d'ensemble", "Aller à Pods",
    "Aller à External Secrets", "Retour", "Zone suivante / précédente", "Replier ou déplier la barre latérale",
    "Cette fiche",
]
LISTS = [
    "Se déplacer", "Ouvrir le détail", "Quitter le détail", "Vues enregistrées", "Filtrer", "Choisir les colonnes",
    "Ouvrir le menu de la ligne", "Cocher la ligne", "Étendre la sélection", "Cocher toutes les lignes affichées",
    "Tout désélectionner", "Retrier une liste figée",
]

# A language, the end of the id of its line in the menu, then three texts of the page "Problèmes" in it: the title,
# the search of the sidebar (the title of the palette too) and the first tab. Last, the button of the palette.
LANGUAGES = [
    ("English", "en", "Issues", "Search or run…", "Open", "All shortcuts"),
    ("Español", "es", "Incidencias", "Buscar o ejecutar…", "Abiertas", "Todos los atajos"),
    ("Deutsch", "de", "Probleme", "Suchen oder starten…", "Offen", "Alle Tastenkürzel"),
    ("Português", "pt", "Problemas", "Buscar ou executar…", "Abertos", "Todos os atalhos"),
    ("Français", "fr", "Problèmes", "Rechercher ou lancer…", "Ouverts", "Tous les raccourcis"),
]


# --- the cluster ------------------------------------------------------------------------------


def pod(name, app, script="sleep 100000", image=BUSYBOX, labels=None, container=None, **spec):
    main = {"name": "main", "image": image, "imagePullPolicy": "IfNotPresent", "command": ["sh", "-c", script]}
    return json.dumps({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {"name": name, "labels": {"app": app, **(labels or {})}},
        "spec": {
            "terminationGracePeriodSeconds": 0, "automountServiceAccountToken": False,
            "containers": [{**main, **(container or {})}], **spec,
        },
    })


def prepare(cluster):
    """Five Pods that differ in each column, and two ConfigMaps with three keys and two."""
    pods = [
        # It fails once, then runs: one restart.
        pod("charlie", "web", "[ -e /once/done ] && exec sleep 100000; touch /once/done; exit 1",
            container={"volumeMounts": [{"name": "once", "mountPath": "/once"}]},
            volumes=[{"name": "once", "emptyDir": {}}]),
        pod("alpha", "web", labels={"tier": ""}),
        # No node has this label: it waits for ever.
        pod("echo", "web", nodeSelector={"kd-win-lists/nowhere": "true"}),
        pod("delta", "api", image="kd-it.invalid/kd-it/absent:1.0", container={"imagePullPolicy": "Never"}),
        # The one that uses something: 30 Mi, and all the CPU of a small limit.
        pod("bravo", "api", "dd if=/dev/zero of=/dev/shm/held bs=1M count=30; while :; do :; done",
            container={"resources": {"requests": {"cpu": "10m"}, "limits": {"cpu": "50m"}}}),
    ]
    for text in pods:
        cluster.apply(text, NS)
        # An age is in whole seconds: two Pods of the same second would have no order.
        time.sleep(1.1)
    maps = [{"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": name}, "data": dict.fromkeys(keys, "1")}
            for name, keys in (("blue", "abc"), ("green", "ab"))]
    cluster.apply("\n---\n".join(map(json.dumps, maps)), NS)

    def settled():
        items = json.loads(cluster.kubectl("-n", NS, "get", "pods", "-o", "json"))["items"]
        main = {item["metadata"]["name"]: item["status"].get("containerStatuses", [{}])[0] for item in items}
        waiting = main["delta"].get("state", {}).get("waiting", {}).get("reason")
        return (all(main[name].get("ready") for name in ("alpha", "bravo", "charlie"))
                and main["charlie"]["restartCount"] == 1 and waiting == "ErrImageNeverPull")

    cluster.wait("the five Pods are not as they should be", settled, 120)


# --- what the page says -----------------------------------------------------------------------


def by_id(window, start):
    """The elements whose id starts with `start`: the lines of the menus and of the palette are numbered."""
    return [node for node in window.nodes() if node.id.startswith(start) and node.shown()]


def option(window, menu, name):
    """The line `name` of the open menu `menu`."""
    return window.wait_for(f"no line {name!r} in {menu}", lambda: next(
        (node for node in by_id(window, f"{menu}-") if node.words() == name), None))


def closed(window, menu):
    window.wait_for(f"{menu} is still open", lambda: not by_id(window, menu))


def names(window):
    """The first cell of each row. What an empty list says is a row of one cell, not an object."""
    return [cells[0] for cells in window.rows() if len(cells) > 1]


def shows(window, expected, timeout=15):
    """The list holds the rows `expected`, in this order, and no other one."""
    seen = []

    def look():
        seen[:] = names(window)
        return seen == list(expected)

    try:
        window.wait_for("", look, timeout)
    except Failed as error:
        raise Failed(f"the rows are {seen}, not {list(expected)}") from error


def title_of(header):
    """The name of a column: its arrow is another child, and a narrow column shows a sign with the name in its tip."""
    return next((child.tip or child.name for child in header.children if child.tip or child.name), "")


def columns(window):
    return [title_of(node) for node in window.nodes() if node.role == "column header" and node.shown()]


def cells(window):
    """Each row by its name: its cells by the name of their column."""
    titles = columns(window)
    return {row[0]: dict(zip(titles, row)) for row in window.rows() if len(row) > 1}


def rows_that_are(window, state):
    """The names of the rows in `state`."""
    return [
        next(cell.words() or cell.tip for cell in node.children if cell.role == "table cell")
        for node in window.nodes() if node.role == "table row" and node.shown() and state in node.states
    ]


def chosen(window, name):
    """The current row is the one of `name`."""
    window.wait_for(f"the current row is not {name!r}", lambda: rows_that_are(window, "selected") == [name], 10)


def checked(window, *expected):
    """The rows whose box is checked are `expected`."""
    def look():
        boxes = [node.name for node in window.nodes() if node.role == "check box" and "checked" in node.states]
        return [name.removeprefix("Sélectionner ") for name in boxes if name != CHECK_ALL] == list(expected)
    window.wait_for(f"the checked rows are not {list(expected)}", look, 10)


def opened(window, name):
    """The detail of `name` has the place of the list (V4)."""
    window.wait_for(f"the detail of {name!r} is not open", lambda: window.object() == name)


def tab_is(window, name):
    """The tab `name` is the one shown (its count is left out)."""
    window.wait_for(f"the tab {name!r} is not the one shown", lambda: any(
        node.role == "page tab" and "selected" in node.states and re.fullmatch(rf"{name}( \d+)?", node.name)
        for node in window.nodes()))


def entry(window, page):
    """The entry of `page` in the sidebar: its name ends with what it counts ("Pods 5", "Pods : 5 en échec")."""
    return window.find(re.compile(rf"^{re.escape(page)}( :| \d|$)"), "link")


def on_page(window, title):
    window.wait_for(f"the page is not {title!r}", lambda: window.heading() == title)


def copied(window, text):
    """The clipboard holds `text`: it comes a moment after the click."""
    window.wait_for(f"the clipboard does not hold {text!r}", lambda: clipboard().strip() == text, 10)


def brightness():
    """How light the screen is, from 0 to 255: the mean of its pixels."""
    pixel = run("import", "-window", "root", "-depth", "8", "-resize", "1x1!", "txt:-")
    return int(re.search(r"#([0-9A-Fa-f]{2})", pixel).group(1), 16)


# --- what somebody does -----------------------------------------------------------------------


def rest():
    """The mouse waits on the top bar: a line of a menu that opens under it would take the place of the keyboard."""
    run("xdotool", "mousemove", "--sync", "1000", "24")


def token_of(namespaces):
    if len(namespaces) > 1:
        return f"Namespace {len(namespaces)} namespaces"
    return f"Namespace {namespaces[0] if namespaces else 'tous'}"


def token(window, *namespaces):
    """The token of the namespaces says `namespaces`, or all of them."""
    name = token_of(namespaces)
    window.wait_for(f"the token is not {name!r}", lambda: window.find(name, "combo box"))


def pick(window, *namespaces):
    """Every list shows `namespaces`, or all of them (V3)."""
    now = window.wait_for("no token of the namespaces", lambda: window.find(re.compile("^Namespace "), "combo box"))
    if now.name == token_of(namespaces):
        return
    # Not with the × of the token: it has its own step, and this one has to work whatever that step says.
    window.click(now)
    # The keys start on "Tous les namespaces", which takes back what was chosen.
    window.key("space")
    for name in namespaces:
        window.key("ctrl+a")
        window.type(name)
        window.key("space")
    window.key("Return")
    token(window, *namespaces)


def tidy(window, *namespaces, nodes=None):
    """The list as the app first shows it, on `namespaces` (all of them without one), the keys in its rows."""
    nodes = [node for node in nodes or window.nodes() if node.shown()]
    ready = any(node.role == "table" and "focused" in node.states for node in nodes)
    for node in nodes:
        # An arrow ends the word of any order but the one of the app.
        button = node.role == "push button" and (
            node.name == "Tout désélectionner" or re.search(" [↑↓]$", node.name))
        view = node.role == "page tab" and node.name == "Tous" and "selected" not in node.states
        if button or view:
            window.click(node)
            ready = False
    if any(node.role == "entry" and node.value for node in nodes):
        window.key("ctrl+2", "slash", "Escape")
    if any(node.role == "combo box" and node.name.startswith("Namespace ") and node.name != token_of(namespaces)
           for node in nodes):
        pick(window, *namespaces)
        ready = False
    rest()
    if not ready:
        window.key("ctrl+2")
    if any("pour réordonner" in node.name for node in nodes):
        window.key("shift+r")


def pods(window, *namespaces):
    """The page of the Pods, tidy, on `namespaces` (the one of this file without any)."""
    nodes = window.nodes()
    # Nothing has the focus: no key does anything until a click. The step that left it so has said it already.
    lost = not any("focused" in node.states for node in nodes)
    # A detail over the list has a second title.
    if lost or [node.name for node in nodes if node.role == "heading" and node.shown()] != ["Pods"]:
        window.go("Pods")
        nodes = None
    tidy(window, *(namespaces or (NS,)), nodes=nodes)


def search(window, text):
    """Types `text` in the filter of the list (`/`), in the place of what it holds."""
    # From the field itself the first key is a letter, which the text then replaces.
    window.key("slash", "ctrl+a")
    window.type(text)


def sort(window, column, label):
    """Clicks the header of `column`: the list then says `label`."""
    window.click(window.wait_for(f"no column {column!r}", lambda: next(
        (node for node in window.nodes() if node.role == "column header" and title_of(node) == column), None)))
    window.wait_for(f"the list does not say {label!r}", lambda: window.find(label, "push button"))


def follow(window, clicks):
    """Sorts by each of `clicks` (`BY_NAME`): the list says its order, and its rows are in it."""
    for column, label, rows in clicks:
        sort(window, column, label)
        shows(window, rows)


def answers(window):
    return by_id(window, "palette-row-")


def ask(window, text, first):
    """Types `text` in the palette: its first answer, the one that Enter runs, starts with `first`."""
    rest()
    window.key("ctrl+k")
    window.type(text)
    window.wait_for(f"the first answer to {text!r} is not {first!r}", lambda: any(
        node.words().startswith(first) for node in answers(window)[:1]))


def lit(window):
    """The number and the words of the answer the palette would run."""
    return next(((at, node.words()) for at, node in enumerate(answers(window)) if "selected" in node.states), (-1, ""))


def issues(window):
    """The problems of the page "Problèmes" (its other lines are titles and events)."""
    return [node.name for node in window.nodes() if node.role == "list item" and "concerné" in node.name]


def sheet_group(window, title):
    """What the sheet says under `title`, up to the next title: the words of each line."""
    said, inside = [], False
    for node in window.nodes():
        if node.role == "heading":
            inside = node.name == title
        elif inside and node.role == "list item":
            said.append(node.words())
    return said


# --- the scenario -----------------------------------------------------------------------------


def play(window, cluster):
    the_list(window, cluster)
    the_filters(window, cluster)
    the_rows(window, cluster)
    the_namespaces(window, cluster)
    the_custom_resources(window)
    the_keys(window)
    the_palette(window)
    the_picker(window, cluster)
    the_frame(window)
    the_sheet(window)
    the_languages(window)
    with window.step("leave the app as it was"):
        pods(window)
        pick(window)
        cluster.kubectl("delete", "namespace", NS, "--wait=false")


def the_list(window, cluster):
    with window.step("look at the Pods of one namespace"):
        prepare(cluster)
        pods(window)
        shows(window, FIRST, 30)
        found = cells(window)
        states = [found[name]["Statut"] for name in FIRST]
        assert states == ["ErrImageNeverPull", "Pending", "Running", "Running", "Running"], states
        assert found["charlie"]["Redémarrages"] == "1", found["charlie"]
        assert found["echo"]["Node"] == "—", found["echo"]
        assert found["delta"]["Ready"] == "0/1" and found["alpha"]["Ready"] == "1/1", found
        # The count of the title: what is shown, over all there is (V1).
        everyone = len(json.loads(cluster.kubectl("get", "pods", "-A", "-o", "json"))["items"])
        window.see(f"Pods 5 / {everyone}")

    with window.step("sort the Pods by name, and go back to the order of the app"):
        pods(window)
        follow(window, BY_NAME)
        window.click("Tri : nom ↓", "push button")
        window.wait_for("the order is not the one of the app", lambda: window.find("Tri : gravité", "push button"))
        shows(window, FIRST)

    with window.step("sort the Pods by their state and their node"):
        pods(window)
        follow(window, BY_STATE)

    with window.step("sort the Pods by restarts and by age"):
        pods(window)
        follow(window, BY_NUMBER)

    with window.step("the ConfigMaps: a first key, then the sort of a column of the API server"):
        window.go("ConfigMaps")
        tidy(window, NS)
        shows(window, MAPS)
        # With no current row, any move takes the first one.
        assert rows_that_are(window, "selected") == [], "a row is chosen before any key"
        window.key("j")
        chosen(window, "blue")
        sort(window, "Data", "Tri : Data ↑")
        shows(window, ["kube-root-ca.crt", "green", "blue"])
        sort(window, "Data", "Tri : Data ↓")
        shows(window, ["blue", "green", "kube-root-ca.crt"])
        sort(window, "Name", "Tri : Name ↑")
        shows(window, MAPS)

    with window.step("hide a column with the mouse: the filter still reads it"):
        pods(window)
        before = columns(window)
        window.click("Colonnes", "combo box", whole=False)
        window.shot("the menu of the columns")
        window.click(option(window, "cols-menu", "Node"))
        without = [column for column in before if column != "Node"]
        window.wait_for("the column is still there", lambda: columns(window) == without)
        window.key("Escape")
        closed(window, "cols-menu")
        # The end of the name of the node: every Pod has one, but echo.
        search(window, "control-plane")
        shows(window, ["delta", "alpha", "bravo", "charlie"])
        window.key("Escape")
        window.click("Colonnes", "combo box", whole=False)
        window.click(option(window, "cols-menu", "Colonnes par défaut"))
        window.key("Escape")
        window.wait_for("the columns are not back", lambda: "Node" in before and columns(window) == before)

    with window.step("hide two columns from the keyboard (`c`), and take them back"):
        pods(window)
        before = columns(window)
        window.key("c", "space", "Down", "space")
        window.wait_for("the first two columns are still there",
                        lambda: columns(window) == [c for c in before if c not in ("Namespace", "Ready")])
        window.key("Return")
        closed(window, "cols-menu")
        # The rows have the keys again.
        window.key("Home")
        chosen(window, "delta")
        window.key("c", "Up", "Up", "space", "c")
        closed(window, "cols-menu")
        window.wait_for("the columns are not back", lambda: "Ready" in before and columns(window) == before)


def the_filters(window, cluster):
    with window.step("filter by words, in any case, then by label"):
        pods(window)
        search(window, "ALPHA")
        shows(window, ["alpha"])
        # Every word has to be there: three Pods run, one of them has the letters.
        search(window, "running char")
        shows(window, ["charlie"])
        # Enter keeps the text and gives the keys back to the rows.
        window.key("Return", "j")
        chosen(window, "charlie")
        search(window, "app=web")
        shows(window, ["echo", "alpha", "charlie"])
        # A label with nothing in it.
        search(window, "tier=")
        shows(window, ["alpha"])
        window.key("Escape")
        shows(window, FIRST)

    with window.step("a filter that finds nothing: its letters are not shortcuts, it says so, Escape clears it"):
        pods(window)
        # Alone, each of these letters does something: the sidebar, a page, the sheet, a row, a view (K5).
        search(window, "bgp?j1")
        window.see("Aucun résultat pour « bgp?j1 »", "Le filtre cherche dans les noms")
        assert window.heading() == "Pods", window.heading()
        assert window.find("Replier la barre latérale", "push button"), "the sidebar is folded"
        window.key("Escape")
        shows(window, FIRST)
        left = next(node.value for node in window.nodes() if node.role == "entry")
        assert "bgp" not in left, left

    with window.step("the saved views, from `1` to `4`, from a tab and from the token"):
        pods(window)
        for key, tab, rows in (("2", "En échec", ["delta"]), ("4", "Redémarrés", ["charlie"]),
                               ("3", "En attente", ["echo"]), ("1", "Tous", FIRST)):
            window.key(key)
            shows(window, rows)
            tab_is(window, tab)
        # The count of a view is the one of the namespace (V2).
        window.click("Redémarrés 1", "page tab")
        shows(window, ["charlie"])
        window.click("Retirer le filtre Statut Redémarrés", "push button")
        shows(window, FIRST)

    # Alone in its step: on Linux a button that goes away with its click takes the keyboard with it.
    with window.step("the × of a view gives the keys back to the rows"):
        pods(window)
        window.key("2", "Home")
        chosen(window, "delta")
        window.click("Retirer le filtre Statut En échec", "push button")
        shows(window, FIRST)
        window.key("End")
        chosen(window, "charlie")

    with window.step("sort the Pods by CPU, then by memory"):
        pods(window)
        # The first reading of metrics-server needs the Pod to be there for two of its rounds.
        window.wait_for("the CPU of bravo is not measured", lambda: re.search(
            r"\d", cells(window).get("bravo", {}).get("CPU", "")), 90)
        for column, word in (("CPU", "CPU"), ("Mémoire", "mémoire")):
            sort(window, column, f"Tri : {word} ↓")
            # Nothing is measured for a Pod that does not run: it is the smallest.
            window.wait_for(f"the largest {word} is not first", lambda: (
                (order := names(window))[:1] == ["bravo"] and order[3:] == ["delta", "echo"]))
            sort(window, column, f"Tri : {word} ↑")
            window.wait_for(f"the largest {word} is not last", lambda: (
                (order := names(window))[-1:] == ["bravo"] and order[:2] == ["delta", "echo"]))
        assert cluster.get("pod", "bravo", NS)["status"]["phase"] == "Running", "bravo stopped"


def the_rows(window, cluster):
    with window.step("go through the rows with the keys"):
        pods(window)
        for keys, name in (
            (("Home", "j", "j"), "alpha"), (("k",), "echo"), (("Down", "Down"), "bravo"), (("Up",), "alpha"),
            # Both ends stop.
            (("End", "j"), "charlie"), (("Page_Up", "k"), "delta"), (("Page_Down",), "charlie"),
        ):
            window.key(*keys)
            chosen(window, name)

    with window.step("open a row with Enter, see the next one with `j`, come back with Escape"):
        pods(window)
        window.key("Home", "j", "j", "Return")
        opened(window, "alpha")
        window.key("j")
        opened(window, "bravo")
        window.key("Escape")
        shows(window, FIRST)
        # The list followed the detail (V4).
        chosen(window, "bravo")

    with window.step("open a row with the mouse, come back with the arrow"):
        pods(window)
        # The middle of the row: any cell opens it, not only the name.
        window.click(window.row("charlie"))
        opened(window, "charlie")
        window.click("Retour", "push button")
        shows(window, FIRST)
        chosen(window, "charlie")

    with window.step("check rows from the keyboard, filter, and Escape"):
        pods(window)
        window.key("Home", "x")
        checked(window, "delta")
        window.see("1 Pod sélectionné")
        window.key("shift+Down", "shift+Down")
        checked(window, "delta", "echo", "alpha")
        # Going back unchecks the row left (V10).
        window.key("shift+Up")
        checked(window, "delta", "echo")
        window.key("ctrl+a")
        checked(window, *FIRST)
        window.see("5 Pods sélectionnés")
        # The checks stay under a filter, and the bar says how many it hides.
        search(window, "alpha")
        shows(window, ["alpha"])
        window.see("dont 4 masqués par le filtre")
        # Escape undoes one thing at a time: the text of the field first, then the checks.
        window.key("Escape")
        checked(window, *FIRST)
        window.key("Escape")
        checked(window)
        window.gone("Pods sélectionnés")
        shows(window, FIRST)

    with window.step("copy the names of the checked rows"):
        pods(window)
        window.key("Home", "ctrl+a")
        checked(window, *FIRST)
        window.click("Copier les noms", "push button")
        window.see("5 noms copiés")
        copied(window, "\n".join(FIRST))

    with window.step("check rows with the mouse: the box, Shift, Ctrl, the box of the header"):
        pods(window)
        window.click("Sélectionner echo", "check box")
        checked(window, "echo")
        with held("shift"):
            window.click(window.row("charlie"))
        checked(window, "echo", "alpha", "bravo", "charlie")
        with held("ctrl"):
            window.click(window.row("bravo"))
        checked(window, "echo", "alpha", "charlie")
        window.click(CHECK_ALL, "check box")
        checked(window, *FIRST)
        window.click(CHECK_ALL, "check box")
        checked(window)
        # None of these clicks opened a row.
        shows(window, FIRST)

    with window.step("the menu of the current row (Shift+F10, the menu key)"):
        pods(window)
        window.key("Home", "j", "j", "shift+F10")
        option(window, "row-menu-item", "Copier le nom")
        items = [node.words() for node in by_id(window, "row-menu-item-")]
        assert items == ["Logs", "Shell", "Redirection de port…", "Éditer", "Copier le nom", "Copier la chaîne",
                         "Supprimer…"], items
        window.shot("the menu of a row")
        window.key("Escape")
        closed(window, "row-menu")
        window.key("Menu")
        option(window, "row-menu-item", "Logs")
        window.key("Escape")
        closed(window, "row-menu")
        # Escape closed the menu alone, and the rows have the keys. Opened with them, the menu starts on its first line.
        window.key("shift+F10", "Down", "Up", "Return")
        opened(window, "alpha")
        tab_is(window, "Logs")

    with window.step("the menu of any row (its button, a right click)"):
        pods(window)
        window.click("Actions sur bravo", "combo box")
        option(window, "row-menu-item", "Supprimer…")
        window.key("Escape")
        closed(window, "row-menu")
        window.click(window.row("charlie"), button=3)
        window.click(option(window, "row-menu-item", "Logs"))
        opened(window, "charlie")
        tab_is(window, "Logs")
        assert cluster.get("pod", "bravo", NS), "bravo was deleted"

    # Alone in its step, as the names of the checked rows.
    with window.step("copy the name of a row from its menu, with the keys then with the mouse"):
        pods(window)
        window.key("Home", "j", "j", "shift+F10")
        option(window, "row-menu-item", "Copier le nom")
        # From the end: "Supprimer…", "Copier la chaîne", then this one.
        window.key("End", "Up", "Up", "Return")
        copied(window, "alpha")
        closed(window, "row-menu")
        window.click(window.row("charlie"), button=3)
        window.click(option(window, "row-menu-item", "Copier le nom"))
        copied(window, "charlie")
        shows(window, FIRST)

    with window.step("the rows do not move under a current row, until Shift+R"):
        pods(window)
        window.key("Home")
        chosen(window, "delta")
        try:
            cluster.apply(pod("able", "web"), NS)
            window.wait_for("able does not run in the list",
                            lambda: cells(window).get("able", {}).get("Ready") == "1/1", 60)
            # At the end: its place, by name, is before alpha.
            shows(window, [*FIRST, "able"])
            window.see("à jour · R pour réordonner")
            window.key("shift+r")
            shows(window, ["delta", "echo", "able", "alpha", "bravo", "charlie"])
            cluster.kubectl("-n", NS, "delete", "pod", "able")
            # It stays, greyed: there is nothing left to check.
            window.wait_for("the row can still be checked",
                            lambda: window.find("Sélectionner able", "check box") is None)
            assert "able" in names(window), "the row went away by itself"
            # Its menu keeps what the app still holds, and says why the rest is dimmed (V9). So do the keys.
            window.click(window.row("able"), button=3)
            for label in ("Éditer", "Supprimer…"):
                line = option(window, "row-menu-item", label)
                assert "disabled" in line.states and GONE in f"{line.tip} {line.parent.tip}", line
            assert "disabled" not in option(window, "row-menu-item", "Copier le nom").states, "nothing can be copied"
            window.shot("the menu of a row whose Pod is gone")
            window.key("Escape")
            closed(window, "row-menu")
            window.key("j", "j")
            chosen(window, "able")
            window.key("ctrl+BackSpace")
            window.see(GONE)
            assert window.dialog("Action protégée sur kind-kd-it") is None, "the popup of a delete opens"
            window.key("shift+r")
            shows(window, FIRST)
        finally:
            cluster.kubectl("-n", NS, "delete", "pod", "able", "--ignore-not-found")


def the_namespaces(window, cluster):
    with window.step("a second namespace with the mouse, the sort by namespace, then all of them"):
        pods(window)
        window.click(token_of([NS]), "combo box")
        # What was chosen is first, checked, under the line of all of them.
        lines = [(line.words(), "selected" in line.states) for line in by_id(window, "ns-menu-")]
        assert lines[:2] == [("Tous les namespaces", False), (NS, True)], lines
        assert len(lines) > 2 and not any(on for _, on in lines[2:]), lines
        window.shot("the menu of the namespaces")
        window.click(option(window, "ns-menu", "kd-it-other"))
        token(window, NS, "kd-it-other")
        window.key("Escape")
        closed(window, "ns-menu")
        shows(window, ["image-pull", "delta", "echo", "running", "alpha", "bravo", "charlie"])
        sort(window, "Namespace", "Tri : namespace ↑")
        shows(window, ["image-pull", "running", "alpha", "bravo", "charlie", "delta", "echo"])
        sort(window, "Namespace", "Tri : namespace ↓")
        shows(window, ["alpha", "bravo", "charlie", "delta", "echo", "image-pull", "running"])
        window.click("Retirer le filtre Namespace 2 namespaces", "push button")
        token(window)
        window.wait_for("the other Pods are not back", lambda: len(names(window)) > 7)

    # Alone in its step, as the × of a view.
    with window.step("the × of the namespaces gives the keys back to the rows"):
        pods(window)
        window.key("Home")
        chosen(window, "delta")
        window.click(f"Retirer le filtre {token_of([NS])}", "push button")
        token(window)
        window.wait_for("the other Pods are not back", lambda: len(names(window)) > len(FIRST))
        window.key("End")
        window.wait_for("End does not go to the last row", lambda: (
            (at := rows_that_are(window, "selected")) and at == names(window)[-1:]))

    with window.step("pick a namespace from the keyboard (Ctrl+Shift+N): every list follows"):
        window.go("Pods")
        tidy(window)
        window.key("ctrl+shift+n")
        window.type("zzqqxx")
        window.see("Aucun namespace ne correspond")
        window.key("ctrl+a")
        window.type("win-li")
        window.key("space", "Return")
        closed(window, "ns-menu")
        token(window, NS)
        shows(window, FIRST)
        window.go("ConfigMaps")
        token(window, NS)
        shows(window, MAPS)

    with window.step("the problems of one namespace, then of one Pod"):
        pods(window)
        window.go("Problèmes")
        token(window, NS)
        window.wait_for("the problems are not the ones of the namespace", lambda: (
            (found := issues(window)) and all(f"{NS}/" in issue for issue in found)))
        search(window, "delta")
        window.wait_for("the problems are not the ones of delta", lambda: (
            (found := issues(window)) and all(f"{NS}/delta" in issue for issue in found)))
        search(window, "zzqqxx")
        window.wait_for("a problem is left", lambda: not issues(window))
        window.key("Escape")
        window.wait_for("the problems are not back", lambda: issues(window))
        # A namespace without a problem speaks for itself, not for the ones it hides (I2).
        pick(window, "kube-system")
        window.see("Rien dans le namespace kube-system")
        assert "Rien ne requiert votre attention" not in window.said(), "it says that the cluster has no problem"
        # It may have warnings all the same: the page has some when kubectl has, and only then (I2).
        warned = bool(json.loads(cluster.kubectl(
            "-n", "kube-system", "get", "events", "--field-selector", "type=Warning", "-o", "json"))["items"])
        window.wait_for(f"kubectl gives warnings: {warned}, and the page says the contrary", lambda: warned == any(
            node.role == "list item" and " kube-system/" in node.words() for node in window.nodes())
            and warned != ("Aucun avertissement récent" in window.said()))
        window.shot("the problems of a namespace that has none")
        pick(window, NS)
        window.wait_for("the problems are not back", lambda: issues(window))


def the_custom_resources(window):
    with window.step("the External Secrets: a view, an empty one, a key that has none"):
        window.go("External Secrets")
        tidy(window)
        shows(window, ["db", "api-keys"])
        window.key("2")
        shows(window, ["db"])
        tab_is(window, "En échec")
        # There are three views: the key does nothing (V2).
        window.key("4")
        tab_is(window, "En échec")
        window.key("3")
        window.see("Rien dans « En retard »")
        window.key("1")
        shows(window, ["db", "api-keys"])
        tab_is(window, "Tous")

    with window.step("the button of an empty list clears the text, then the view, and gives the keys back"):
        window.go("External Secrets")
        tidy(window)
        search(window, "zzqqxx")
        window.see("Aucun résultat pour « zzqqxx »")
        window.click("Effacer le filtre", "push button")
        shows(window, ["db", "api-keys"])
        window.key("End")
        chosen(window, "api-keys")
        window.key("3")
        window.see("Rien dans « En retard »")
        window.click("Effacer le filtre", "push button")
        shows(window, ["db", "api-keys"])
        window.key("Home")
        chosen(window, "db")

    with window.step("the External Secrets: filter by the word of the state, sort by store"):
        window.go("External Secrets")
        tidy(window)
        # "En échec" is what the list shows, `failing` what it reads. The keyboard of the test has no é.
        search(window, "chec")
        shows(window, ["db"])
        window.key("Escape")
        sort(window, "Store", "Tri : store ↑")
        shows(window, ["db", "api-keys"])
        sort(window, "Store", "Tri : store ↓")
        shows(window, ["api-keys", "db"])

    with window.step("a CRD, then the table of its objects, then one of them"):
        window.go("External Secrets")
        tidy(window)
        window.go("CRD")
        window.click(window.row("secretstores.external-secrets.io"))
        opened(window, "secretstores.external-secrets.io")
        window.click("Ouvrir le tableau des SecretStores", "push button")
        on_page(window, "SecretStores")
        # The store that is not ready comes first, and has its view (V2).
        shows(window, ["source", "vault"])
        window.tab("En échec")
        shows(window, ["source"])
        window.tab("Tous")
        window.click(window.row("vault"))
        opened(window, "vault")

    with window.step("a kind of the CRDs from its group in the sidebar"):
        # The group is folded until somebody opens it: `go` does.
        window.go("ClusterSecretStores")
        shows(window, ["shared"])


def the_keys(window):
    with window.step("the G keys, and Ctrl+0"):
        window.go("Nodes")
        for letter, title in (
            ("i", "Problèmes"), ("c", "Ce qui a changé"), ("p", "Pods"), ("e", "External Secrets"),
            ("o", "Vue d'ensemble"), ("a", "Tous mes clusters"),
        ):
            window.key("g", letter)
            on_page(window, title)
        window.key("ctrl+0")
        on_page(window, "Problèmes")

    with window.step("go back (Ctrl+[): the page before, the object that was open, its list"):
        window.go("Nodes")
        window.go("ConfigMaps")
        window.key("ctrl+bracketleft")
        on_page(window, "Nodes")
        pods(window)
        window.click(window.row("alpha"))
        opened(window, "alpha")
        window.go("ConfigMaps")
        window.key("ctrl+bracketleft")
        opened(window, "alpha")
        on_page(window, "Pods")
        window.key("ctrl+bracketleft")
        shows(window, FIRST)
        chosen(window, "alpha")

    with window.step("the sidebar from the keyboard (Ctrl+1): a view, then the next page"):
        pods(window)
        window.key("ctrl+1", "2")
        shows(window, ["delta"])
        window.key("1")
        shows(window, FIRST)
        window.key("j", "Return")
        on_page(window, "Deployments")

    with window.step("Tab and Ctrl+1, Ctrl+2, Ctrl+4: who has the keys"):
        pods(window)
        window.key("ctrl+1", "ctrl+2", "End")
        chosen(window, "charlie")
        # In the sidebar, Down leaves the row where it is.
        window.key("Home", "Tab", "Down", "ctrl+2", "j")
        chosen(window, "echo")
        # No detail is open: Ctrl+4 leaves the keys where they are.
        window.key("ctrl+4", "End", "k")
        chosen(window, "bravo")
        window.key("Return")
        opened(window, "bravo")
        window.key("ctrl+1", "j", "ctrl+4", "k")
        opened(window, "alpha")
        # After the detail comes the sidebar, on the entry of the page; the one before is another page.
        window.key("Tab", "k", "Return")
        on_page(window, "Dimensionnement")

    # Alone in its step: on Linux Shift+Tab goes to the next button instead of the region before.
    with window.step("Shift+Tab goes back from the sidebar to the rows"):
        pods(window)
        window.key("Home", "Tab", "shift+Tab", "j")
        chosen(window, "echo")

    with window.step("the pane of a problem (Ctrl+3) takes the keys"):
        window.go("Problèmes")
        window.key("ctrl+3")
        window.wait_for("the pane does not have the focus", lambda: (
            (pane := window.find("Problème", "landmark")) and "focused" in pane.states))
        window.key("ctrl+2")
        window.wait_for("the list did not take the focus back", lambda: (
            (pane := window.find("Problème", "landmark")) and "focused" not in pane.states))

    with window.step("the assistant (Ctrl+J), and Ctrl+5 with no terminal"):
        pods(window)
        window.key("ctrl+j")
        window.see("L'assistant est désactivé")
        window.key("ctrl+j")
        window.gone("L'assistant est désactivé")
        window.key("ctrl+2", "Home", "ctrl+5", "j")
        chosen(window, "echo")


def the_palette(window):
    with window.step("the palette opens a page, then a kind"):
        ask(window, "Dimensionnement", "Dimensionnement")
        window.key("Return")
        on_page(window, "Dimensionnement")
        ask(window, "StatefulSets", "StatefulSets")
        window.key("Return")
        on_page(window, "StatefulSets")

    with window.step("the palette finds the pages that have accents, typed without them"):
        for typed, page in (("problemes", "Problèmes"), ("evenements", "Événements")):
            ask(window, typed, page)
            window.shot(f"the answers to {typed}")
            window.key("Return")
            on_page(window, page)

    with window.step("the palette opens an object, or shows its row (Ctrl+Enter)"):
        pods(window)
        window.go("Nodes")
        ask(window, "alpha", "alpha")
        window.key("Return")
        opened(window, "alpha")
        on_page(window, "Pods")
        window.key("Escape")
        chosen(window, "alpha")
        ask(window, "bravo", "bravo")
        window.key("ctrl+Return")
        closed(window, "palette-list")
        chosen(window, "bravo")
        shows(window, FIRST)

    with window.step("the palette runs an action on an object (Tab)"):
        pods(window)
        ask(window, "charlie", "charlie")
        window.key("Tab")
        window.wait_for("Tab does not go to the first action", lambda: lit(window)[1].startswith("Ouvrir"))
        window.shot("the actions on an object in the palette")
        at, _ = lit(window)
        logs = next(row for row, node in enumerate(answers(window)) if node.words().startswith("Logs"))
        window.key(*["Down"] * (logs - at))
        window.wait_for("the arrows do not go to the logs", lambda: lit(window)[1].startswith("Logs"))
        window.key("Return")
        opened(window, "charlie")
        tab_is(window, "Logs")

    # Alone in its step, as the one of the regions.
    with window.step("Shift+Tab goes back from an action of the palette to its object"):
        pods(window)
        ask(window, "charlie", "charlie")
        window.key("Tab")
        window.wait_for("Tab does not go to the first action", lambda: lit(window)[1].startswith("Ouvrir"))
        window.key("shift+Tab")
        window.wait_for("Shift+Tab does not go back to the object", lambda: lit(window)[1].startswith("charlie"))
        window.key("Escape")
        closed(window, "palette-list")

    with window.step("the palette changes the namespace of the list"):
        pods(window)
        ask(window, "Changer de namespace", "Changer de namespace")
        window.key("Return")
        window.wait_for("the palette does not list the namespaces", lambda: any(
            node.words().startswith("Tous les namespaces") for node in answers(window)[:1]))
        window.type("it-other")
        window.wait_for("the namespace is not the first answer", lambda: any(
            node.words().startswith("kd-it-other") for node in answers(window)[:1]))
        window.key("Return")
        token(window, "kd-it-other")
        window.wait_for("the Pods are not the ones of kd-it-other",
                        lambda: sorted(names(window)) == ["image-pull", "running"])

    with window.step("a page without namespaces has none to change"):
        window.go("Vue d'ensemble")
        ask(window, "Changer de namespace", "Changer de namespace")
        window.key("Return")
        window.see("Pas de filtre de namespace sur cet écran")
        window.key("Escape")
        closed(window, "palette-list")

    with window.step("the palette with no answer, and how it closes"):
        pods(window)
        window.key("Home", "ctrl+k")
        window.type("zzqqxx")
        window.see("Rien ne correspond à « zzqqxx »")
        assert answers(window) == [], "there are answers"
        # Nothing to run: it stays open.
        window.key("Return")
        assert by_id(window, "palette-list"), "Enter closed the palette"
        window.key("Escape")
        closed(window, "palette-list")
        window.key("ctrl+k")
        window.wait_for("the palette is not open", lambda: answers(window))
        window.key("ctrl+k")
        closed(window, "palette-list")
        # The rows have the keys again, as before the palette.
        window.key("j")
        chosen(window, "echo")


def the_picker(window, cluster):
    with window.step("the context picker (Ctrl+O): its filter, then out"):
        window.go("Nodes")
        rest()
        window.key("ctrl+o")
        window.see("Ouvrir un cluster")
        row = window.wait_for("the open context is not listed", lambda: next(
            (node for node in by_id(window, "picker-row-") if cluster.context in node.words()), None))
        assert "ouvert" in row.words(), row.words()
        window.shot("the context picker")
        window.type("zzqqxx")
        window.see("Aucun contexte trouvé pour")
        assert by_id(window, "picker-row-") == [], "a context is left"
        window.key("Escape")
        closed(window, "picker-heading")
        on_page(window, "Nodes")

    with window.step("the field of the picker has the keys again after its button for a file"):
        window.go("Nodes")
        rest()
        window.key("ctrl+o")
        # The runner has nothing to choose a file with: it is as if somebody cancelled.
        window.click("Ouvrir un fichier kubeconfig…", "push button", whole=False)
        window.type("zzqqxx")
        window.see("Aucun contexte trouvé pour « zzqqxx »")
        window.shot("the picker, typed in after its button for a file")
        window.key("Escape")
        closed(window, "picker-heading")
        on_page(window, "Nodes")

    with window.step("the picker from the sidebar: the context that is open changes nothing"):
        window.go("Nodes")
        window.click(f"{cluster.context} cluster", "combo box")
        window.see("Ouvrir un cluster")
        rest()
        window.key("Return")
        closed(window, "picker-heading")
        on_page(window, "Nodes")
        window.wait_for("the list is not there", lambda: len(names(window)) == 2)

    with window.step("all my clusters, over the first context of the picker"):
        window.go("Nodes")
        rest()
        window.key("ctrl+o", "Up")
        window.wait_for("the line of all the clusters is not the current one", lambda: any(
            "selected" in node.states for node in by_id(window, "picker-wall")))
        window.key("Return")
        on_page(window, "Tous mes clusters")


def the_frame(window):
    with window.step("night with the button, day again with the palette"):
        window.go("Pods")
        day = brightness()
        try:
            window.click("Passer en mode sombre", "push button")
            window.wait_for("the button does not offer the day",
                            lambda: window.find("Passer en mode clair", "push button"))
            window.wait_for(f"the page is as light as by day ({day})", lambda: brightness() < day / 2, 5)
            window.shot("the Pods by night")
            ask(window, "Mode clair", "Mode clair")
            window.key("Return")
            window.wait_for("the button does not offer the night",
                            lambda: window.find("Passer en mode sombre", "push button"))
            window.wait_for(f"the page is not as light as before ({day})", lambda: brightness() > day * 0.9, 5)
        finally:
            window.key("Escape")
            if window.find("Passer en mode clair", "push button"):
                window.click("Passer en mode clair", "push button")

    with window.step("fold the sidebar (`b`), open a page from it, unfold it"):
        window.go("Pods")
        rest()
        try:
            window.key("ctrl+2", "b")
            window.wait_for("the sidebar is not folded",
                            lambda: window.find("Déplier la barre latérale", "push button"))
            # An icon each; what it counts is in its name (O9).
            icon = window.wait_for("Pods does not say what fails",
                                   lambda: window.find(re.compile(r"^Pods : \d+ en échec$"), "link"))
            assert icon.box[2] < 60, icon.box
            window.shot("the sidebar folded")
            window.click(entry(window, "Deployments"))
            on_page(window, "Deployments")
            window.key("b")
            window.wait_for("the sidebar is not back", lambda: window.find("Replier la barre latérale", "push button"))
            line = entry(window, "Pods")
            assert line.box[2] > 150 and "échec" not in line.name, line
        finally:
            if window.find("Déplier la barre latérale", "push button"):
                window.click("Déplier la barre latérale", "push button")

    with window.step("fold the sidebar with its button"):
        window.go("Pods")
        try:
            window.click("Replier la barre latérale", "push button")
            window.click("Déplier la barre latérale", "push button")
            window.wait_for("the sidebar is not back", lambda: window.find("Replier la barre latérale", "push button"))
        finally:
            if window.find("Déplier la barre latérale", "push button"):
                window.click("Déplier la barre latérale", "push button")

    with window.step("fold a section of the sidebar with the arrows"):
        window.go("Pods")
        try:
            # Up from Pods: Dimensionnement, then the title of the section.
            window.key("ctrl+1", "k", "k", "Left")
            window.wait_for("the section is still open", lambda: entry(window, "Deployments") is None)
            # The page shown keeps its entry (O7).
            assert entry(window, "Pods"), "the entry of the page went away"
            window.key("Right")
            window.wait_for("the section is still folded", lambda: entry(window, "Deployments"))
        finally:
            if entry(window, "Deployments") is None:
                # Folded, it counts what its entries do.
                window.click(re.compile(r"^Workloads( \d|$)"), "push button")


def the_sheet(window):
    with window.step("the shortcuts sheet (`?`): the keys of every page and of the lists, how it closes"):
        window.go("Nodes")
        window.key("question")
        window.see("Raccourcis clavier")
        for title, keys in SHEET_KEYS.items():
            said = [word for line in sheet_group(window, title) for word in line.split() if word in keys.split()]
            assert said == keys.split(), f"the keys of {title} are {said}"
        window.shot("the shortcuts sheet")
        window.key("question")
        window.gone("Raccourcis clavier")
        window.key("question")
        window.see("Raccourcis clavier")
        window.key("Escape")
        window.gone("Raccourcis clavier")

    with window.step("the shortcuts sheet says what each key does"):
        window.go("Nodes")
        window.key("question")
        window.see("Raccourcis clavier")
        for title, lines in (("Partout", ANYWHERE), ("Listes", LISTS)):
            said = flat(" ".join(sheet_group(window, title)))
            missing = [line for line in lines if line not in said]
            assert not missing, f"{title} does not say {missing}: {said}"
        window.key("Escape")

    with window.step("the shortcuts sheet says where G then A goes"):
        window.go("Nodes")
        window.key("question")
        window.see("Raccourcis clavier")
        said = flat(" ".join(sheet_group(window, "Partout")))
        assert "Aller à Tous mes clusters" in said, said
        window.key("Escape")


def foot_is_whole(window, title, button):
    """The palette `title` with its answers: `button` ends its foot, and nothing there is cut (K2)."""
    palette = window.dialog(title)
    last = window.find(button, "push button", within=palette)
    assert last, f"no {button!r} in the palette"
    x, y, width, height = last.box
    assert x + width <= palette.box[0] + palette.box[2], f"{last} goes out of {palette}"
    # A hint without room leaves whole, under the foot: those of its line end before the button.
    hints = [node for node in palette.all() if node.role == "section" and y <= node.centre()[1] < y + height]
    assert hints, "the foot has no hint"
    over = [node for node in hints if node.box[0] + node.box[2] > x]
    assert not over, f"under the button {last}: {over}"


def the_languages(window):
    button = re.compile("^(Langue|Language|Idioma|Sprache)$")
    for language, code, title, sidebar, tab, shortcuts in LANGUAGES:
        with window.step(f"read the app in {language}"):
            # The first time only: the entries have other names afterwards.
            if entry(window, "Vue d'ensemble"):
                window.go("Problèmes")
            window.click(button, "combo box")
            window.click(option(window, "kd-language-menu", language))
            on_page(window, title)
            closed(window, "kd-language-menu")
            assert window.find(sidebar, "push button", whole=False), f"no {sidebar!r}"
            assert window.find(re.compile(rf"^{tab} \d+$"), "page tab"), f"no tab {tab!r}"
            # The answers have an object: the foot of the palette then has its four hints.
            ask(window, "alpha", "alpha")
            window.shot(f"the palette in {language}")
            foot_is_whole(window, sidebar, shortcuts)
            window.key("Escape")
            closed(window, "palette-list")
    with window.step("change the language from the keyboard"):
        # The button has the focus after a choice. English is the first line, French the second one.
        try:
            window.click(button, "combo box")
            rest()
            window.key("Home", "Return")
            on_page(window, "Issues")
            window.key("Return", "Down", "Return")
            on_page(window, "Problèmes")
        finally:
            # The steps after this one read French.
            if window.heading() != "Problèmes":
                window.key("Escape")
                window.click(button, "combo box")
                window.click(option(window, "kd-language-menu", "Français"))
