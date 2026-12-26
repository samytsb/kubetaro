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


class Failed(Exception):
    """What the page should say and does not."""


class Node:
    """One element of the page, as a screen reader gets it."""

    def __init__(self, role, name, box, states, depth):
        self.role, self.name, self.box, self.states, self.depth = role, name, box, states, depth

    def shown(self):
        x, y, width, height = self.box
        return width > 0 and height > 0 and x + width > 0 and y + height > 0

    def centre(self):
        x, y, width, height = self.box
        return x + width // 2, y + height // 2

    def __str__(self):
        states = " ".join(sorted(self.states))
        return f"{'  ' * self.depth}{self.role} {self.name!r} {self.box} {states}".rstrip()


def run(*command, **options):
    return subprocess.run(command, check=True, capture_output=True, text=True, **options).stdout


def flat(text):
    """`text` on one line: the page breaks its lines where it wants."""
    return re.sub(r"\s+", " ", text.replace("\ufffc", " ")).strip()


def programs():
    """The programs that the screen readers see."""
    desktop = Atspi.get_desktop(0)
    desktop.clear_cache()
    found = [desktop.get_child_at_index(at) for at in range(desktop.get_child_count())]
    return [program for program in found if program is not None]


STATES = {
    Atspi.StateType.SELECTED: "selected",
    Atspi.StateType.CHECKED: "checked",
    Atspi.StateType.FOCUSED: "focused",
    Atspi.StateType.EXPANDED: "expanded",
    Atspi.StateType.PRESSED: "pressed",
}


class Window:
    def __init__(self, app, out, log):
        self.app, self.out, self.log = app, pathlib.Path(out), log
        self.out.mkdir(parents=True, exist_ok=True)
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
                ["xdotool", "search", "--onlyvisible", "--name", f"^{TITLE}$"],
                capture_output=True, text=True, check=False,
            ).stdout.split()
            if found:
                self.id = found[0]
                run("xdotool", "windowfocus", "--sync", self.id)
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

    # --- what the page says -------------------------------------------------------------

    def nodes(self):
        """Every element that has a name or a role of its own, in the order of the page."""
        found = []
        for program in programs():
            if program.get_process_id() == self.app.pid:
                self._walk(program, 0, found)
        return found

    def _walk(self, item, depth, found):
        if item is None or depth > 80:
            return
        try:
            item.clear_cache_single()
            role, name = item.get_role_name(), item.get_name() or ""
            words = None if name else item.get_text_iface()
            if words is not None:
                name = Atspi.Text.get_text(words, 0, -1) or ""
            box = (0, 0, 0, 0)
            place = item.get_component_iface()
            if place is not None:
                at = Atspi.Component.get_extents(place, Atspi.CoordType.SCREEN)
                box = (at.x, at.y, at.width, at.height)
            held = item.get_state_set()
            states = {word for state, word in STATES.items() if held.contains(state)}
            found.append(Node(role, flat(name), box, states, depth))
            for at in range(item.get_child_count()):
                self._walk(item.get_child_at_index(at), depth + 1, found)
        except GLib.Error as error:
            # The element went away while it was read.
            self.trouble = f"{error.message} (at {depth}, after {len(found)} elements)"

    def find(self, name, role=None, whole=True, nth=0):
        """The `nth` shown element named `name`. `whole=False`: it only starts with it."""
        def is_it(node):
            named = node.name == name if whole else node.name.startswith(name)
            return named and node.shown() and (role is None or node.role == role)
        found = [node for node in self.nodes() if is_it(node)]
        return found[nth] if len(found) > nth else None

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

    def said(self):
        return flat(" ".join(node.name for node in self.nodes()))

    def see(self, *texts, timeout=WAIT):
        """Each of `texts` is somewhere on the page."""
        for text in texts:
            self.wait_for(f"the page does not say {text!r}", lambda t=text: t in self.said(), timeout)

    def gone(self, *texts, timeout=WAIT):
        """None of `texts` is on the page any more."""
        for text in texts:
            self.wait_for(f"the page still says {text!r}", lambda t=text: t not in self.said(), timeout)

    # --- the mouse and the keyboard -------------------------------------------------------

    def click(self, name, role=None, whole=True, nth=0, button=1, timeout=WAIT):
        node = self.wait_for(
            f"nothing named {name!r} to click",
            lambda: self.find(name, role, whole, nth), timeout,
        )
        x, y = node.centre()
        run("xdotool", "mousemove", "--sync", str(x), str(y))
        time.sleep(0.15)
        run("xdotool", "click", str(button))
        time.sleep(SETTLE)
        return node

    def key(self, *keys):
        """Presses each of `keys`, as xdotool names them: `ctrl+k`, `Return`, `g`."""
        for key in keys:
            run("xdotool", "key", "--clearmodifiers", key)
            time.sleep(0.12)
        time.sleep(SETTLE)

    def type(self, text):
        run("xdotool", "type", "--clearmodifiers", "--delay", "25", text)
        time.sleep(SETTLE)

    def palette(self, text):
        """Opens the first answer of the palette to `text`."""
        self.key("ctrl+k")
        self.type(text)
        time.sleep(0.5)
        self.key("Return")

    # --- what is kept ----------------------------------------------------------------------

    def shot(self, name):
        """A picture of the window and what its page says, side by side."""
        self.pictures += 1
        stem = f"{self.pictures:03d}-{re.sub(r'[^a-z0-9]+', '-', name.lower()).strip('-')}"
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
            # Back to a page with nothing over it.
            with contextlib.suppress(Exception):
                self.key("Escape", "Escape")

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
    """The app, its window open."""
    log = open(pathlib.Path(out) / "app.txt", "w")  # noqa: SIM115: it lives as long as the app
    app = subprocess.Popen([program, *arguments], stdout=log, stderr=subprocess.STDOUT, env=os.environ)
    window = Window(app, out, log)
    window.wait_open()
    window.wait_page()
    return window
