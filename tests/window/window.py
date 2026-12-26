"""Drives the real window of the app, as somebody at the keyboard would.

The app runs on a virtual screen. Its page says what is on it to the screen readers (AT-SPI):
this module reads the names, the roles and the places there, then moves the mouse and presses
the keys with xdotool. Nothing is injected in the app, and nothing is read from its memory.

A scenario is a list of steps (`with window.step("...")`). A step that fails is reported with a
picture and what the page said, and the next one starts. See tests/window/README.md.
"""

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
# The roles whose text is what somebody typed, beside their name.
FIELDS = ("entry", "text", "password text", "terminal")
# What goes over the page and takes its keys.
OVER = ("dialog", "alert", "menu")
# The buttons that close what is open and do nothing else, in the languages of the app. Whole names:
# "Abandonner la mise à jour" is an order, and it is given to the cluster.
WAYS_OUT = (
    "Annuler", "Fermer", "Abandonner", "Cancel", "Close", "Discard", "Abbrechen", "Schließen", "Verwerfen",
    "Cancelar", "Cerrar", "Fechar", "Descartar",
)


class Failed(Exception):
    """What the page should say and does not."""


class Node:
    """One element of the page, as a screen reader gets it.

    - `role`: "push button", "link", "table row", "table cell", "page tab", "entry"…
    - `name`: its `aria-label`, or its words; `tip`: its description, mostly the tooltip.
    - `value`: what a field holds.
    - `states`: "selected", "checked", "focused", "expanded" or "folded", "pressed", "disabled".
    - `id`: its id in the page. `parent` and `children`: the elements around it.
    """

    def __init__(self, item, role, name, box, states, parent):
        self.item, self.role, self.name, self.box, self.states = item, role, name, box, states
        self.parent, self.children = parent, []
        self.depth = parent.depth + 1 if parent else 0
        self.tip, self.value, self.id = "", "", ""
        if parent:
            parent.children.append(self)

    def shown(self):
        _, _, width, height = self.box
        return width > 0 and height > 0

    def centre(self):
        x, y, width, height = self.box
        return x + width // 2, y + height // 2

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

    def __str__(self):
        parts = [f"{'  ' * self.depth}{self.role} {self.name!r}"]
        if self.value:
            parts.append(f"value={self.value!r}")
        if self.tip and self.tip != self.name:
            parts.append(f"tip={self.tip!r}")
        if self.id:
            parts.append(f"#{self.id}")
        return " ".join([*parts, str(self.box), *sorted(self.states)])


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


def programs():
    """The programs that the screen readers see."""
    desktop = Atspi.get_desktop(0)
    desktop.clear_cache()
    found = [desktop.get_child_at_index(at) for at in range(desktop.get_child_count())]
    return [program for program in found if program is not None]


def clipboard():
    """What was copied last, nothing at the start."""
    held = subprocess.run(["xclip", "-o", "-selection", "clipboard"],
                          capture_output=True, text=True, check=False, timeout=5)
    return held.stdout if held.returncode == 0 else ""


STATES = {
    Atspi.StateType.SELECTED: "selected",
    Atspi.StateType.CHECKED: "checked",
    Atspi.StateType.FOCUSED: "focused",
    Atspi.StateType.EXPANDED: "expanded",
    Atspi.StateType.PRESSED: "pressed",
}


class Window:
    def __init__(self, app, out):
        self.app, self.out = app, pathlib.Path(out)
        self.steps, self.pictures = [], 0
        self.id = None
        # The last answer of the bus that was an error, for a page that cannot be read.
        self.trouble = "no error on the bus"

    # --- the start ----------------------------------------------------------------------

    def wait_open(self, timeout=60):
        end = time.time() + timeout
        while time.time() < end:
            if self.app.poll() is not None:
                raise Failed(f"the app stopped by itself: {self.app.returncode}")
            found = subprocess.run(
                ["xdotool", "search", "--all", "--onlyvisible", "--pid", str(self.app.pid),
                 "--name", f"^{TITLE}$"],
                capture_output=True, text=True, check=False,
            ).stdout.split()
            if found:
                self.id = found[0]
                self.front()
                return
            time.sleep(0.3)
        raise Failed("no window")

    def wait_page(self, timeout=60):
        """The page is on the bus of the screen readers. Without it no step can say anything."""
        try:
            self.wait_for("the page says nothing to the screen readers", lambda: len(self.nodes()) > 20, timeout)
        except Failed as error:
            self.shot("no page")
            seen = [f"{p.get_process_id()} {p.get_name()!r} {p.get_child_count()}" for p in programs()]
            raise Failed(f"{error}\nthe app is {self.app.pid}, on the bus: {seen}\n{self.trouble}") from error

    def front(self):
        """This window gets the keys (a scenario may open a second one)."""
        run("xdotool", "windowactivate", "--sync", self.id)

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
        return found

    def _walk(self, item, parent, found):
        if item is None or len(found) > 20000:
            return
        try:
            item.clear_cache_single()
            role, name = item.get_role_name(), item.get_name() or ""
            words = item.get_text_iface() if role in FIELDS or not name else None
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
        `within`: only in this element, as `find` gave it a moment ago (by its id, or its role and name).
        """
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
            return named and node.shown() and (role is None or node.role == role)

        found = [node for node in nodes if is_it(node)]
        return found[nth] if len(found) > nth else None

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
        end = time.time() + timeout
        while True:
            found = look()
            if found:
                return found
            if self.app.poll() is not None:
                raise Failed(f"the app stopped by itself: {self.app.returncode}")
            if time.time() > end:
                raise Failed(f"after {timeout:.0f} s: {what}")
            time.sleep(0.4)

    def said(self, sidebar=False):
        """Everything the page says, on one line, without the sidebar: it names every page.

        A word in a plain `span` of a flex box has no element of its own in WebKitGTK: only the
        element around the whole page has it. So this is the text of that element, then the names
        and the values, which are not in it.
        """
        nodes = self.nodes()
        bar = self._sidebar(nodes)
        whole = max((node.name for node in nodes if node.role == "section"), key=len, default="")
        # Two copies of a chain, Markdown and JSON, that nobody sees: they are there to be copied.
        whole = re.sub(r'### [^#]*?"conclusion_updated_at": \S+ \} \}', " ", whole)
        if bar is not None and not sidebar:
            foot = [node.name for node in bar.all() if node.name and node.role in ("section", "paragraph", "link")]
            _, found, after = whole.partition(foot[-1]) if foot else ("", "", "")
            whole = after if found else whole
        return flat(" ".join([whole, *(
            text for node in nodes if sidebar or bar is None or not node.inside(bar)
            for text in (node.name, node.value) if text and not (bar is not None and bar.inside(node))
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

        try:
            self.wait_for("", look, timeout)
        except Failed as error:
            if self.app.poll() is not None:
                raise
            raise Failed(f"after {timeout:.0f} s: the page {what} {left}") from error

    # --- the mouse and the keyboard -------------------------------------------------------

    def click(self, what, role=None, whole=True, nth=0, button=1, within=None, times=1, timeout=WAIT):
        """Clicks an element: its name (see `find`), or the element itself."""
        look = (lambda: what) if isinstance(what, Node) else (
            lambda: self.find(what, role, whole, nth, within))
        node = self.wait_for(f"nothing named {what!r} to click", look, timeout)
        if not node.in_sight():
            node = self._scroll_to(node)
        x, y = node.centre()
        run("xdotool", "mousemove", "--sync", str(x), str(y))
        time.sleep(0.15)
        run("xdotool", "click", "--repeat", str(times), "--delay", "80", str(button))
        time.sleep(SETTLE)
        return node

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
        run("xdotool", "mousemove", "--sync", str(x), str(y))
        time.sleep(SETTLE)

    def key(self, *keys):
        """Presses each of `keys`, as xdotool names them: `ctrl+k`, `Return`, `g`, `shift+F10`."""
        for key in keys:
            run("xdotool", "key", "--clearmodifiers", key)
            time.sleep(0.15)
        time.sleep(SETTLE)

    def type(self, text, pace=90):
        """Types `text`, one key every `pace` ms: 90 is somebody who types well, 25 is a burst.
        A line break is the key Return: `xdotool type` loses it."""
        first, *lines = text.split("\n")
        self._type_line(first, pace)
        for line in lines:
            run("xdotool", "key", "--clearmodifiers", "Return")
            time.sleep(pace / 1000)
            self._type_line(line, pace)
        time.sleep(SETTLE)

    @staticmethod
    def _type_line(line, pace):
        if line:
            run("xdotool", "type", "--clearmodifiers", "--delay", str(pace), "--", line)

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
        # The page and what holds it say that they have the keys, whatever has them inside.
        held = [node for node in nodes if "focused" in node.states and node.role not in ("scroll pane", "document web")]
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
        raise Failed(f"still over the page: {', '.join(f'{node.role} {node.name!r}' for node in over) or way}")

    def _way_out(self, nodes):
        """The button that closes the popup on top, or without a popup the editor of the open object.
        It goes before Escape, which answers "Abandonner les modifications ?" by staying."""
        over = self._over(nodes)
        around = over[-1] if over else self._detail(nodes)
        return next((node for node in (around.all() if around else ())
                     if node.role == "push button" and node.name in WAYS_OUT and "disabled" not in node.states), None)

    def _entry_shown(self, nodes):
        """The entry of the page shown, or the first one: a few pages have none."""
        links = [node for node in self._sidebar(nodes).all() if node.role == "link" and node.shown()]
        title = next((node.name for node in nodes if node.role == "heading" and node.shown()), "")
        return next((link for link in links if self._names(link, title)), links[0])

    # --- what is kept ----------------------------------------------------------------------

    def shot(self, name):
        """A picture of the window and what its page says, side by side."""
        self.pictures += 1
        stem = f"{self.pictures:03d}-{re.sub(r'[^a-z0-9]+', '-', name.lower()).strip('-')[:80]}"
        run("import", "-window", "root", str(self.out / f"{stem}.png"))
        (self.out / f"{stem}.txt").write_text("\n".join(map(str, self.nodes())) + "\n")
        return stem

    @contextlib.contextmanager
    def step(self, title):
        """One thing somebody does. Its failure is kept, and the scenario goes on."""
        started = time.time()
        problem = None
        try:
            yield
        except Exception as error:  # noqa: BLE001: a step may fail in any way
            problem = str(error) if isinstance(error, Failed) else traceback.format_exc(limit=3)
        stem = None
        with contextlib.suppress(Exception):
            stem = self.shot(title)
        self.steps.append((title, problem, stem))
        print(f"{'FAILED' if problem else 'ok    '} {time.time() - started:5.1f} s  {title}", flush=True)
        if problem:
            print("       " + problem.replace("\n", "\n       "), flush=True)
            with contextlib.suppress(Exception):
                self.clear()

    def report(self):
        """Writes `report.md`, and says how many steps failed."""
        failed = sum(1 for _, problem, _ in self.steps if problem)
        lines = [f"{len(self.steps) - failed} steps passed, {failed} failed", ""]
        for title, problem, stem in self.steps:
            lines.append(f"- {'**FAILED**' if problem else 'ok'} {title} (`{stem}`)")
            if problem:
                lines += ["", "  ```", *("  " + line for line in problem.splitlines()), "  ```", ""]
        (self.out / "report.md").write_text("\n".join(lines) + "\n")
        return failed


def open_app(program, out, *arguments):
    """The app, its window open and its page read. What it prints goes to `<out>/app.txt`."""
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    log = open(out / "app.txt", "w")  # noqa: SIM115: it lives as long as the app
    app = subprocess.Popen([program, *arguments], stdout=log, stderr=subprocess.STDOUT, env=os.environ)
    window = Window(app, out)
    window.wait_open()
    window.wait_page()
    return window
