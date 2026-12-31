"""Drives the real window of the app, as somebody at the keyboard would.

The app runs on a virtual screen. Its page says what is on it to the screen readers (AT-SPI):
this module reads the names, the roles and the places there, then moves the mouse and presses
the keys with xdotool. Nothing is injected in the app, and nothing is read from its memory.

A scenario is a list of steps (`with window.step("...")`). A step that fails is reported with a
picture and what the page said, and the next one starts. See tests/window/README.md.
"""

import ast
import contextlib
import os
import pathlib
import re
import subprocess
import time
import traceback

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib  # noqa: E402

TITLE = "Kubetaro"
WAIT = 20.0
# What the page draws after a key: two frames, and the time the tree takes to follow.
SETTLE = 0.6
# The button of an action ignores the mouse for 500 ms after its popup, or its page, opened.
GUARD = 0.7
# The roles of what comes by itself and may leave again: a toast, a banner, "Lu à 21:50".
TOASTS = ("status bar", "notification")
# The roles that hold the lines of a page. The others are its controls.
LINES = ("heading", "paragraph", "section", "table cell", "list item", "description value", *TOASTS)
# The roles whose text is what somebody typed, beside their name.
FIELDS = ("entry", "text", "password text", "terminal")
# What is around the whole page: it has the focus with every element, and the sidebar in its text.
AROUND = ("scroll pane", "document web")
# The copies that the page keeps for the clipboard and that nobody sees, as its text has them: the
# Markdown of a page, up to "Lu à 21:50" or "Essayé à 21:50" that comes after it, the Markdown and the
# JSON of a chain, which end the text of the page, and the command of a deletion that waits.
HIDDEN = (
    re.compile(r"(?<!\S)# [^#]*?(?:[Ll]u|[Ee]ssayé) le \d.*?(?=(?:Lu|Essayé) à \d|Lecture d)"),
    re.compile(r'### [^#]*? ?: `.*?(?:"conclusion_updated_at": \S+ \} \}|$)'),
    re.compile(r"kubectl patch .*? -p '\[.*?\]'"),
)
# What goes over the page and takes its keys.
OVER = ("dialog", "alert", "menu")
# The buttons that close what is open and do nothing else, in the languages of the app. Whole names:
# "Abandonner la mise à jour" is an order, and it is given to the cluster.
WAYS_OUT = (
    "Annuler", "Fermer", "Abandonner", "Cancel", "Close", "Discard", "Abbrechen", "Schließen", "Verwerfen",
    "Cancelar", "Cerrar", "Fechar", "Descartar",
)


class Failed(Exception):
    """What the page should say and does not. A wait that ends for nothing adds what was there instead."""

    instead = ""


class Node:
    """One element of the page, as a screen reader gets it.

    - `role`: "push button", "link", "table row", "table cell", "page tab", "entry"…
    - `name`: its `aria-label`, or its words; `tip`: its description, mostly the tooltip.
    - `text`: its words, when `name` does not say them: an `aria-label` or a tooltip hides them.
    - `value`: what a field holds.
    - `states`: "selected", "checked", "focused", "expanded" or "folded", "pressed", "disabled".
    - `id`: its id in the page. `parent` and `children`: the elements around it.
    """

    def __init__(self, item, role, name, box, states, parent):
        self.item, self.role, self.name, self.box, self.states = item, role, name, box, states
        self.parent, self.children = parent, []
        self.depth = parent.depth + 1 if parent else 0
        self.tip, self.text, self.value, self.id = "", "", "", ""
        if parent:
            parent.children.append(self)

    def shown(self):
        _, _, width, height = self.box
        return width > 0 and height > 0

    def centre(self):
        x, y, width, height = self.box
        return x + width // 2, y + height // 2

    def end(self, side):
        """A place at its "left" or "right" end, where a line holds a box or a button."""
        x, y, width, height = self.box
        margin = min(30, width // 2)
        return x + (margin if side == "left" else width - margin), y + height // 2

    def inside(self, other):
        """`other` is around this element, or is this element."""
        at = self
        while at is not None and at is not other:
            at = at.parent
        return at is other

    def in_sight(self):
        """Its centre is not cut by what is around it (a list that scrolls)."""
        x, y = self.centre()
        around = self.parent
        while around is not None:
            left, top, width, height = around.box
            if width > 0 and height > 0 and not (left <= x < left + width and top <= y < top + height):
                return False
            around = around.parent
        return True

    def all(self):
        """This element and everything in it, in the order of the page."""
        yield self
        for child in self.children:
            yield from child.all()

    def words(self):
        """Everything it says, on one line."""
        if self.name:
            return self.name
        return flat(" ".join(child.words() for child in self.children))

    def said(self):
        """Everything it says with what is in it, the fields and the tooltips too, on one line."""
        return flat(" ".join(
            text for node in self.all() for text in (node.name, node.text, node.value, node.tip) if text))

    def __str__(self):
        parts = [f"{'  ' * self.depth}{self.role} {self.name!r}"]
        if self.text:
            parts.append(f"text={self.text!r}")
        if self.value:
            parts.append(f"value={self.value!r}")
        if self.tip and self.tip != self.name:
            parts.append(f"tip={self.tip!r}")
        if self.id:
            parts.append(f"#{self.id}")
        return " ".join([*parts, str(self.box), *sorted(self.states)])

    def __repr__(self):
        return str(self).strip()


def run(*command, **options):
    return subprocess.run(command, check=True, capture_output=True, text=True, **options).stdout


def flat(text):
    """`text` on one line: the page breaks its lines where it wants."""
    return re.sub(r"\s+", " ", text.replace("\ufffc", " ")).strip()


def says(said, text):
    """`text` is in `said`. The bus puts spaces around some words of a sentence: they do not count."""
    if isinstance(text, re.Pattern):
        return text.search(said) is not None
    return re.sub(r"\s+", "", text) in re.sub(r"\s+", "", said)


def drawn(text):
    """The text of a part of the page, without the copies that nobody sees."""
    for copy in HIDDEN:
        text = copy.sub(" ", text)
    return text


def programs():
    """The programs that the screen readers see."""
    desktop = Atspi.get_desktop(0)
    desktop.clear_cache()
    found = [desktop.get_child_at_index(at) for at in range(desktop.get_child_count())]
    return [program for program in found if program is not None]


def clipboard():
    """What was copied last, nothing at the start."""
    try:
        return run("xclip", "-o", "-selection", "clipboard", timeout=5)
    except subprocess.SubprocessError:
        # Nothing was ever copied, or the program that had it is gone.
        return ""


def put_clipboard(text):
    """Copies `text`, as somebody did elsewhere. An empty text empties the clipboard."""
    # xclip stays behind to give the text: with a pipe on its output, this would wait for it for ever.
    subprocess.run(["xclip", "-i", "-selection", "clipboard"], input=text, text=True, check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


@contextlib.contextmanager
def held(key):
    """The key `key` stays down for what the mouse does: `with held("ctrl"): window.click(…)`."""
    run("xdotool", "keydown", key)
    try:
        yield
    finally:
        run("xdotool", "keyup", key)


def pictured(error):
    """The error whose picture was taken when it came, among `error` and those it comes from, or None."""
    while error is not None and not hasattr(error, "picture"):
        error = error.__cause__ or error.__context__
    return error


def told(error):
    """What the report says of a step that failed: the reason, then what was on the page instead."""
    # The last lines of a trace are where it broke; the first ones are this file.
    reason = "".join(traceback.format_exception(error, limit=-3)).rstrip()
    if isinstance(error, AssertionError):
        with contextlib.suppress(Exception):
            reason = checked(error)
    elif isinstance(error, Failed):
        reason = str(error) or reason
    return "\n".join(filter(None, [reason, getattr(pictured(error), "instead", "")]))


def checked(error):
    """An `assert` that does not hold: where, the line, and its message or else the values in it."""
    calls = [(frame, line) for frame, line in traceback.walk_tb(error.__traceback__)
             if frame.f_code.co_filename != __file__]
    places = [f"{pathlib.Path(frame.f_code.co_filename).name}:{line}" for frame, line in reversed(calls)]
    frame, line = calls[-1]
    source = pathlib.Path(frame.f_code.co_filename).read_text()
    test = next(node.test for node in ast.walk(ast.parse(source))
                if isinstance(node, ast.Assert) and node.lineno <= line <= node.end_lineno)
    why = [str(error)] if str(error) else [f"{name} = {value}" for name, value in dict(values(frame, test)).items()]
    return "\n".join([f"{', from '.join(places)}: assert {ast.unparse(test)}", *why])


def values(frame, test):
    """The names, the attributes and the items of a check, with their values. Nothing is called again."""
    parts = [test]
    while parts:
        part = parts.pop(0)
        plain = isinstance(part, (ast.Name, ast.Attribute, ast.Subscript))
        if plain and not any(isinstance(inner, ast.Call) for inner in ast.walk(part)):
            with contextlib.suppress(Exception):
                value = repr(eval(ast.unparse(part), frame.f_globals, frame.f_locals))  # noqa: S307
                # A function, a module or a window says nothing here.
                if not value.startswith("<"):
                    yield ast.unparse(part), value if len(value) < 500 else f"{value[:500]}…"
        else:
            parts += ast.iter_child_nodes(part)


STATES = {
    Atspi.StateType.SELECTED: "selected",
    Atspi.StateType.CHECKED: "checked",
    Atspi.StateType.FOCUSED: "focused",
    Atspi.StateType.EXPANDED: "expanded",
    Atspi.StateType.PRESSED: "pressed",
}


class Window:
    # Every window that `start_app` opened, and the title of the step under way: they share both.
    opened, doing = [], ""

    def __init__(self, app, out):
        self.app, self.out = app, pathlib.Path(out)
        # Its screen: xdotool and import only see the one of this process.
        self.screen = os.environ.get("DISPLAY")
        self.steps, self.pictures, self.began = [], 0, time.time()
        self.id = None
        # The last answer of the bus that was an error, for a page that cannot be read.
        self.trouble = "no error on the bus"
        # The page as it was read last, and when each toast was there.
        self.last, self.toasts = [], {}

    def __enter__(self):
        return self

    def __exit__(self, _kind, error, _trace):
        """A second window closes with its block (`with second_app(...) as other:`), after its picture if
        the block failed, and the window before it gets the keys."""
        if error is not None and pictured(error) is None:
            with contextlib.suppress(Exception):
                error.picture, error.window = self.shot(self.doing or "second window"), self
        self.close()
        before = self._beside()
        if before:
            before[-1].front()

    def close(self):
        self.app.terminate()
        with contextlib.suppress(subprocess.TimeoutExpired):
            self.app.wait(10)

    def _running(self):
        if self.app.poll() is not None:
            raise Failed(f"the app does not run any more: {self.app.returncode}")

    # --- the start ----------------------------------------------------------------------

    def ready(self):
        """The window is open, in front, and its page is there."""
        self.wait_open()
        self.wait_page()

    def wait_open(self, timeout=60):
        def look():
            return subprocess.run(
                ["xdotool", "search", "--all", "--onlyvisible", "--pid", str(self.app.pid),
                 "--name", f"^{TITLE}$"],
                capture_output=True, text=True, check=False,
            ).stdout.split()
        self.id = self.wait_for("no window", look, timeout)[0]
        self.front()

    def wait_page(self, timeout=60):
        """The page is on the bus of the screen readers, then its words are drawn: they come later. Without
        the first no step can say anything, without the second its picture shows nothing."""
        try:
            self.wait_for("the page says nothing to the screen readers", lambda: len(self.nodes()) > 20, timeout)
        except Failed as error:
            seen = [f"{p.get_process_id()} {p.get_name()!r} {p.get_child_count()}" for p in programs()]
            raise Failed(f"{error}\nthe app is {self.app.pid}, on the bus: {seen}\n{self.trouble}") from error
        self.wait_for("the words of the page are not drawn", self._drawn, timeout)

    def _drawn(self):
        """The button at the top of the sidebar has the colours of its words. A page whose fonts are not
        read yet has its grounds only: one colour there."""
        first = next((node for node in self.nodes()
                      if node.role in ("combo box", "push button") and node.shown() and node.id != "skip"), None)
        if first is None:
            return False
        x, y, width, height = first.box
        # Without its arrow, at the right end, which is not a word.
        return len(self.colours(x, y, width * 3 // 4, height)) > 10

    @staticmethod
    def colours(x, y, width=1, height=1):
        """The colours of a part of the screen, as "#12A3FF". The tree has none of them."""
        dots = run("import", "-window", "root", "-crop", f"{width}x{height}+{x}+{y}", "-depth", "8", "txt:-")
        return set(re.findall(r"#[0-9A-F]{6}", dots))

    def front(self):
        """This window gets the keys (a scenario may open a second one). The window manager may know it a
        moment after it shows. Not with `wait_for`, whose failure takes a picture, which comes back here."""
        order, end = ["xdotool", "windowactivate", "--sync", self.id], time.time() + 10
        while True:
            try:
                done = subprocess.run(order, capture_output=True, text=True, check=False,
                                      timeout=max(1, end - time.time()))
                if done.returncode == 0:
                    return
                trouble = done.stderr.strip() or f"exit code {done.returncode}"
            except subprocess.TimeoutExpired:
                trouble = "xdotool does not end"
            if time.time() > end:
                raise Failed(f"the window does not come in front, after 10 s: {trouble}")
            time.sleep(0.4)

    def _beside(self):
        """The other windows that are open on this screen."""
        return [other for other in self.opened
                if other is not self and other.id and other.screen == self.screen and other.app.poll() is None]

    @contextlib.contextmanager
    def _on_top(self):
        """This window is in front for a picture, when another one has the keys. They go back to it."""
        active = subprocess.run(["xdotool", "getactivewindow"], capture_output=True, text=True, check=False)
        over = [other for other in self._beside() if self.id and other.id == active.stdout.strip()]
        if over:
            self.front()
            time.sleep(SETTLE)
        try:
            yield
        finally:
            for other in over:
                other.front()

    def resize(self, width, height):
        run("xdotool", "windowsize", "--sync", self.id, str(width), str(height))
        time.sleep(1)

    # --- what the page says -------------------------------------------------------------

    def nodes(self):
        """Every element, in the order of the page."""
        found = []
        for program in programs():
            if program.get_process_id() == self.app.pid:
                self._walk(program, None, found)
        self._hear(found)
        return found

    def _hear(self, nodes):
        """Keeps the page, and the time of its toasts: a toast lasts 5 s, and a wait 20 s."""
        self.last = nodes
        for text in self._toasts(nodes):
            self.toasts.pop(text, None)
            self.toasts[text] = time.time()

    @staticmethod
    def _toasts(nodes):
        return [node.words() for node in nodes if node.role in TOASTS and len(node.words()) > 2]

    def _walk(self, item, parent, found):
        if item is None or len(found) > 20000:
            return
        try:
            item.clear_cache_single()
            role, name = item.get_role_name(), item.get_name() or ""
            words = item.get_text_iface() if role not in AROUND or not name else None
            text = flat(Atspi.Text.get_text(words, 0, -1) or "") if words is not None else ""
            box = (0, 0, 0, 0)
            place = item.get_component_iface()
            if place is not None:
                at = Atspi.Component.get_extents(place, Atspi.CoordType.SCREEN)
                box = (at.x, at.y, at.width, at.height)
            held = item.get_state_set()
            states = {word for state, word in STATES.items() if held.contains(state)}
            if not held.contains(Atspi.StateType.ENABLED):
                states.add("disabled")
            if held.contains(Atspi.StateType.EXPANDABLE) and "expanded" not in states:
                states.add("folded")
            node = Node(item, role, flat(name) or text, box, states, parent)
            node.tip = flat(item.get_description() or "")
            node.value = text if role in FIELDS else ""
            node.text = "" if role in FIELDS or says(node.name, text) else text
            attributes = item.get_attributes() or {}
            node.id = attributes.get("html-id") or attributes.get("id") or ""
            node.attributes = attributes
            found.append(node)
            for at in range(item.get_child_count()):
                self._walk(item.get_child_at_index(at), node, found)
        except GLib.Error as error:
            # The element went away while it was read.
            self.trouble = f"{error.message} (after {len(found)} elements)"

    def find(self, name, role=None, whole=True, nth=0, within=None):
        """The `nth` element named `name` that has a place on the page.

        `name` is a text, or a pattern (`re.compile`). `whole=False`: the name only starts with it.
        `role`: its role, or several: `FIELDS` tells the field "YAML" from the tab "YAML".
        `within`: only in this element, as `find` gave it a moment ago (by its id, or its role and name).
        """
        found = self._named(name, role, whole, within)
        return found[nth] if len(found) > nth else None

    def _named(self, name, role=None, whole=True, within=None):
        nodes = self.nodes()
        if within is not None:
            same = [node for node in nodes
                    if (node.id and node.id == within.id)
                    or (not within.id and (node.role, node.name) == (within.role, within.name))]
            nodes = list(same[0].all()) if same else []

        def is_it(node):
            if isinstance(name, re.Pattern):
                named = name.search(node.name) is not None
            else:
                named = node.name == name if whole else node.name.startswith(name)
            return named and node.shown() and (role is None or node.role in ([role] if isinstance(role, str) else role))

        return [node for node in nodes if is_it(node)]

    def in_sight(self, name, **where):
        """An element named `name` (see `find`) is really in sight: no list and no edge of the window cuts
        it. A line of a log has no element, and what is transparent or under a toast says nothing of it."""
        left, top, right, bottom = self.frame()
        places = [node.centre() for node in self._named(name, **where) if node.in_sight()]
        return any(left <= x < right and top <= y < bottom for x, y in places)

    def rows(self):
        """The rows of the table, as lists of the words of their cells: the first is the name.
        The row of the titles is not one of them."""
        rows = [[cell.words() or cell.tip for cell in row.children if cell.role == "table cell"]
                for row in self.nodes() if row.role == "table row" and row.shown()]
        return [row for row in rows if row]

    def row(self, name, timeout=WAIT):
        """The row of the object `name`, as an element: it has the box to check it and its menu."""
        def look():
            for node in self.nodes():
                if node.role == "table cell" and name in (node.name, node.tip):
                    return node.parent
            return None
        return self.wait_for(f"no row {name!r}", look, timeout)

    def heading(self):
        """The title of the page shown. An object that is open over its list has its own heading, after it."""
        found = [node.name for node in self.nodes() if node.role == "heading" and node.shown()]
        return found[0] if found else ""

    def wait_for(self, what, look, timeout=WAIT):
        """What `look` gives, once it gives something. `what`: the words of the failure, or a function
        that says them at the end."""
        began = time.time()
        while True:
            found = look()
            if found:
                return found
            self._running()
            if time.time() > began + timeout:
                raise self._late(f"after {timeout:.0f} s: {what() if callable(what) else what}", began)
            time.sleep(0.4)

    def _late(self, what, began):
        """The failure of a wait, with a picture and what the page says instead, before anything changes."""
        error = Failed(what)
        with contextlib.suppress(Exception):
            nodes = self.nodes()
            error.instead = self._instead(nodes, began)
            error.picture, error.window = self.shot(self.doing or what, nodes), self
        return error

    def _instead(self, nodes, began):
        """The popup in the way, the last toasts that came and went, and the first lines of the page."""
        over = self._over(nodes)
        lines = list(dict.fromkeys(self._lines(nodes, over)))[:12]
        there = self._toasts(nodes)
        went = [text for text, last in self.toasts.items() if last >= began and text not in there]
        lines += [text for text in there[-3:] if not says(" ".join(lines), text)]
        return "\n".join([
            *(f"in the way: {node.role} {node.name!r}" for node in over),
            *(f"it said for a moment: {text!r}" for text in went[-3:]),
            "it says: " + " / ".join(line[:100] for line in lines),
        ])

    def _lines(self, nodes, over):
        """The lines of the popup on top, or of the page: its title, then the open object or the list."""
        def line(node):
            return node.role in LINES and len(node.name) > 2
        bar, detail = self._sidebar(nodes), self._detail(nodes)
        page = [node for node in nodes if bar is None or not node.inside(bar)]
        shown = over[-1].all() if over else [
            *[node for node in page if node.role == "heading"][:1], *(detail.all() if detail else page)]
        # An element says again the lines that are in it.
        return [node.name for node in shown
                if line(node) and not any(line(part) for part in node.all() if part is not node)]

    def said(self, sidebar=False):
        """Everything the page says, on one line, without the sidebar: it names every page.

        A word in a plain `span` of a flex box has no element of its own in WebKitGTK: only the
        element around the whole page has it. So this is the text of that element without its hidden
        copies, then the names, the words under them and the values, which are not in it. The README
        says what nobody can read there.
        """
        nodes = self.nodes()
        bar = self._sidebar(nodes)
        whole = drawn(max((node.name for node in nodes if node.role == "section"), key=len, default=""))
        if bar is not None and not sidebar:
            foot = [node.name for node in bar.all() if node.name and node.role in ("section", "paragraph", "link")]
            _, found, after = whole.partition(foot[-1]) if foot else ("", "", "")
            whole = after if found else whole
        return flat(" ".join([whole, *(
            text for node in nodes if sidebar or bar is None or not node.inside(bar)
            for text in (drawn(node.name), drawn(node.text), node.value)
            if text and not (bar is not None and bar.inside(node))
        )]))

    @staticmethod
    def _sidebar(nodes):
        """The element that holds the entries of the pages."""
        links = [node for node in nodes if node.role == "link"]
        return links[0].parent.parent if links and links[0].parent else None

    def see(self, *texts, timeout=WAIT):
        """All of `texts` (texts, or patterns) are on the page at once, the sidebar left out."""
        self._until(texts, timeout, "does not say", lambda said, text: not says(said, text))

    def gone(self, *texts, timeout=WAIT):
        """None of `texts` is on the page any more."""
        self._until(texts, timeout, "still says", says)

    def _until(self, texts, timeout, what, wrong):
        left = []

        def look():
            said = self.said()
            left[:] = [text for text in texts if wrong(said, text)]
            return not left

        self.wait_for(lambda: f"the page {what} {left}", look, timeout)

    # --- the mouse and the keyboard -------------------------------------------------------

    def click(self, what, role=None, whole=True, nth=0, button=1, within=None, times=1, timeout=WAIT, side=None):
        """Clicks an element: its name (see `find`), or the element itself. `side`: at its "left" or its
        "right" end, for a button inside a line that has no element of its own."""
        look = (lambda: what) if isinstance(what, Node) else (
            lambda: self.find(what, role, whole, nth, within))
        node = self.wait_for(f"nothing named {what!r} to click", look, timeout)
        if not node.in_sight():
            node = self._scroll_to(node)
        x, y = node.end(side) if side else node.centre()
        self._mouse(x, y)
        time.sleep(0.15)
        run("xdotool", "click", "--repeat", str(times), "--delay", "80", str(button))
        time.sleep(SETTLE)
        return node

    @staticmethod
    def _mouse(x, y):
        """The mouse is there once xdotool ends. Its `--sync` waits for a move, 15 s when there is none to make."""
        run("xdotool", "mousemove", str(x), str(y))

    def _scroll_to(self, node):
        """The element, once the list around it shows it."""
        place = node.item.get_component_iface()
        with contextlib.suppress(GLib.Error):
            Atspi.Component.scroll_to(place, Atspi.ScrollType.ANYWHERE)
        time.sleep(0.4)
        at = Atspi.Component.get_extents(place, Atspi.CoordType.SCREEN)
        node.box = (at.x, at.y, at.width, at.height)
        x, y = node.centre()
        _, _, width, height = self.frame()
        if not (0 <= x < width and 0 <= y < height):
            raise Failed(f"{node.name!r} stays out of sight, at {node.box}")
        return node

    def frame(self):
        """The place of the window on the screen."""
        told = dict(line.split("=") for line in
                    run("xdotool", "getwindowgeometry", "--shell", self.id).split() if "=" in line)
        return int(told["X"]), int(told["Y"]), int(told["X"]) + int(told["WIDTH"]), int(told["Y"]) + int(told["HEIGHT"])

    def point(self, node):
        """The mouse rests on `node`."""
        x, y = node.centre()
        self._mouse(x, y)
        time.sleep(SETTLE)

    def key(self, *keys):
        """Presses each of `keys`, as xdotool names them: `ctrl+k`, `Return`, `g`, `shift+F10`."""
        for key in keys:
            self._keyboard("key", "--clearmodifiers", key)
            time.sleep(0.15)
        time.sleep(SETTLE)

    def type(self, text, pace=90):
        """Types `text`, one key every `pace` ms: 90 is somebody who types well, 25 is a burst.
        A line break is the key Return: `xdotool type` loses it."""
        first, *lines = text.split("\n")
        self._type_line(first, pace)
        for line in lines:
            self._keyboard("key", "--clearmodifiers", "Return")
            time.sleep(pace / 1000)
            self._type_line(line, pace)
        time.sleep(SETTLE)

    def _type_line(self, line, pace):
        if line:
            self._keyboard("type", "--clearmodifiers", "--delay", str(pace), "--", line)

    def _keyboard(self, *command):
        """The keys go to the window in front, whichever it is: an app that is closed gets none."""
        if self.app.poll() is None:
            run("xdotool", *command)

    def fill(self, name, text, **where):
        """Puts `text` in the field named `name`, in the place of what it holds."""
        self.click(name, **where)
        self.key("ctrl+a")
        self.type(text)

    def go(self, page, title=None):
        """Opens a page from its entry in the sidebar: its list, with no object open over it."""
        self.click(self.entry(page))
        title = title or page
        self.wait_for(f"the title is not {title!r}", lambda: self.heading() == title)
        self.wait_for("an object stays open over the list", lambda: not self.object())

    def entry(self, page, timeout=WAIT):
        """The entry of a page in the sidebar. It may have a count after its name, and it may be in a
        group that is folded: its caption is opened then."""
        def look():
            nodes = self.nodes()
            for node in nodes:
                if node.role == "link" and self._names(node, page) and node.shown():
                    return node
            bar = self._sidebar(nodes)
            for node in bar.all() if bar is not None else ():
                if node.role == "push button" and node.parent.parent is bar and "folded" in node.states:
                    self.click(node)
                    break
            return None

        return self.wait_for(f"no entry {page!r} in the sidebar", look, timeout)

    @staticmethod
    def _names(link, page):
        return re.search(rf"^{re.escape(page)}( [\d\s]+| ?: .+)?$", link.name) is not None

    def object(self):
        """The name of the object that is open, or nothing."""
        found = next((node for node in self.nodes() if node.id == "detail-name"), None)
        return (found.tip or found.name) if found else ""

    def header(self):
        """What the open object says between its name and its tabs: its status, its age, its buttons. The
        rest of its page may have the same words. Nothing when no object is open."""
        nodes = self.nodes()
        start = next((at for at, node in enumerate(nodes) if node.id == "detail-name"), len(nodes))
        end = next((at for at, node in enumerate(nodes) if at > start and node.role == "page tab list"), len(nodes))
        return [node.name for node in nodes[start + 1:end] if node.name]

    def open_object(self, page, name, tab=None):
        """Opens the object `name` from the list `page`, then its tab `tab`."""
        self.go(page)
        self.click(next(cell for cell in self.row(name).children if name in (cell.name, cell.tip)))
        self.wait_for(f"the page of {name!r} does not open", lambda: self.object() == name)
        time.sleep(GUARD)
        if tab:
            self.tab(tab)

    def tab(self, name):
        """Shows the tab `name`: a count, or "En échec", may come after it. "Pourquoi" comes late, once
        the app knows that there is something to say."""
        def look():
            found = self.find(name, role="page tab", whole=False)
            return found and "selected" in found.states
        self.click(name, role="page tab", whole=False, timeout=60)
        self.wait_for(f"the tab {name!r} is not the one shown", look)

    def dialog(self, title):
        """The dialog that is open under this title, or None: its own name or its heading."""
        return next((node for node in self._over(self.nodes()) if title == node.name or any(
            part.role == "heading" and part.name == title for part in node.all())), None)

    def popup(self, title, *facts, timeout=WAIT):
        """The dialog `title`, once it says each of `facts` (tooltips too) and its buttons answer."""
        def look():
            found = self.dialog(title)
            return found if found and all(says(found.said(), fact) for fact in facts) else None
        found = self.wait_for(f"no dialog {title!r} that says {facts}", look, timeout)
        time.sleep(GUARD)
        return found

    def closed(self, title):
        """The dialog `title` is not there any more."""
        self.wait_for(f"the dialog {title!r} stays open", lambda: self.dialog(title) is None)

    def press(self, name, timeout=WAIT, **where):
        """Presses the button `name` (see `find`) once it is not dimmed, and once it takes a click."""
        def look():
            button = self.find(name, role="push button", **where)
            return button if button and "disabled" not in button.states else None
        self.wait_for(f"no button {name!r}, or it stays dimmed", look, timeout)
        time.sleep(GUARD)
        self.click(name, role="push button", **where)

    def palette(self, text):
        """Opens the first answer of the palette to `text`."""
        self.key("ctrl+k")
        self.type(text)
        time.sleep(0.5)
        self.key("Return")

    def focused(self):
        """The element that has the keys, or None when it is the page itself: then no shortcut works."""
        return self._focus(self.nodes())

    @staticmethod
    def _focus(nodes):
        held = [node for node in nodes if "focused" in node.states and node.role not in AROUND]
        return held[-1] if held else None

    @staticmethod
    def _over(nodes):
        """What is open over the page, the last one on top. A closed list of choices is a menu without a place."""
        return [node for node in nodes if node.role in OVER and node.shown()]

    @staticmethod
    def _detail(nodes):
        """The part of the page that shows the open object, or None."""
        around = next((node for node in nodes if node.id == "detail-name"), None)
        while around is not None and around.role != "landmark":
            around = around.parent
        return around

    def clear(self):
        """Back to a page with nothing over it, whatever a step left: no popup, no menu, no form, no
        text that was not kept. One thing at a time, since each answer may ask the next question."""
        clicked = escaped = False
        for _ in range(12):
            nodes = self.nodes()
            over, way = self._over(nodes), self._way_out(nodes)
            if not (over or way) and escaped:
                return
            # What is about to be clicked may close by itself: the next turn looks again.
            with contextlib.suppress(Failed, GLib.Error):
                if way:
                    self.click(way)
                elif not (over or clicked or self._focus(nodes)) and self._sidebar(nodes):
                    clicked = True
                    self.click(self._entry_shown(nodes))
                else:
                    escaped = True
                    self.key("Escape")
        raise Failed(f"still over the page: {', '.join(f'{node.role} {node.name!r}' for node in over) or repr(way)}")

    def _way_out(self, nodes):
        """The button that closes the popup on top, or without a popup the editor of the open object.
        It goes before Escape, which answers "Abandonner les modifications ?" by staying."""
        over = self._over(nodes)
        around = over[-1] if over else self._detail(nodes)
        return next((node for node in (around.all() if around else ())
                     if node.role == "push button" and node.name in WAYS_OUT and "disabled" not in node.states), None)

    def _entry_shown(self, nodes):
        """The entry of the page shown, or the first one: a few pages have none."""
        links = [node for node in self._sidebar(nodes).all() if node.role == "link"]
        title = next((node.name for node in nodes if node.role == "heading" and node.shown()), "")
        return next((link for link in links if self._names(link, title)), links[0])

    # --- what is kept ----------------------------------------------------------------------

    def shot(self, name, nodes=None):
        """A picture of this window and what its page says (`nodes`, if they were just read), side by side."""
        stem = self._stem(name)
        with self._on_top():
            run("import", "-window", "root", str(self.out / f"{stem}.png"))
        self._keep(stem, self.nodes() if nodes is None else nodes)
        return stem

    def _stem(self, name):
        """The next number, then `name`. Two windows may count in one folder: no number comes twice."""
        self.pictures += 1
        while any(self.out.glob(f"{self.pictures:03d}-*")):
            self.pictures += 1
        return f"{self.pictures:03d}-{re.sub(r'[^a-z0-9]+', '-', name.lower()).strip('-')[:80]}"

    def _keep(self, stem, nodes):
        (self.out / f"{stem}.txt").write_text("\n".join(map(str, nodes)) + "\n")

    def _pictures(self, title, error):
        """The picture of a step: this window at its end, or the moment a wait failed, in the window that
        waited."""
        kept = pictured(error)
        if kept:
            return [os.path.relpath(kept.window.out / kept.picture, self.out)]
        with contextlib.suppress(Exception):
            return [self._picture(title)]
        return []

    def _picture(self, title):
        """A picture, or the last page that the window said when it is closed by now."""
        if self.app.poll() is None:
            return self.shot(title)
        stem = self._stem(f"closed {title}")
        self._keep(stem, self.last)
        return stem

    @contextlib.contextmanager
    def step(self, title):
        """One thing somebody does in this window. Its failure is kept, and the scenario goes on."""
        around, started, failure = Window.doing, time.time(), None
        Window.doing = title
        self.opened[:] = [window for window in self.opened if window is self or window.app.poll() is None]
        try:
            yield
            # On a page that is no more, `gone` finds nothing and is content.
            self._running()
        except Exception as error:  # noqa: BLE001: a step may fail in any way
            failure = error
        seconds, Window.doing = time.time() - started, around
        stems = self._pictures(title, failure)
        problem = self._tidy(told(failure)) if failure else None
        self.steps.append((title, problem, stems, seconds))
        print(f"{'FAILED' if problem else 'ok    '} {seconds:5.1f} s  {title}", flush=True)
        if problem:
            print("       " + problem.replace("\n", "\n       "), flush=True)

    def _tidy(self, problem):
        """`problem`, and what stays over the page for the next steps when `clear` cannot close it."""
        try:
            self.clear()
        except Exception as error:  # noqa: BLE001: the step has failed already, for its own reason
            problem += f"\n{error}"
        return problem

    def report(self):
        """Writes `report.md`, and says how many steps failed."""
        failed = sum(1 for _, problem, _, _ in self.steps if problem)
        minutes, seconds = divmod(round(time.time() - self.began), 60)
        lines = [f"{len(self.steps) - failed} steps passed, {failed} failed, in {minutes} min {seconds:02d} s", ""]
        for title, problem, stems, took in self.steps:
            kept = ", ".join(f"`{stem}`" for stem in stems)
            lines.append(f"- {'**FAILED**' if problem else 'ok'} {title} ({took:.1f} s, {kept or 'no picture'})")
            if problem:
                lines += ["", "  ```", *("  " + line for line in problem.splitlines()), "  ```", ""]
        (self.out / "report.md").write_text("\n".join(lines) + "\n")
        return failed


def start_app(program, out, *arguments):
    """The app, just started: `ready` waits for its window. What it prints goes to `<out>/app.txt`."""
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    with open(out / "app.txt", "w") as log:
        app = subprocess.Popen([program, *arguments], stdout=log, stderr=subprocess.STDOUT, env=os.environ)
    window = Window(app, out)
    Window.opened.append(window)
    return window
