# The real window

The other tests draw the pages without a window. The scenarios of this folder open the app itself,
on a virtual screen, connected to a throwaway cluster, and use it as somebody would: they click,
type, scroll and read. After each action they ask the cluster, with `kubectl`, whether it really
happened.

## How it reads the page

Nothing is added to the app, and nothing is read from its memory. The page says what is on it to
the screen readers (AT-SPI on Linux): the role, the name, the place and the state of each element.
[window.py](window.py) reads that, then moves the mouse and presses the keys with `xdotool`. So a
button without a name, or a row that a screen reader cannot read, fails here too.

Only Linux has this: the webview of macOS and the one of Windows are not played.

### What it cannot read

`see` and `gone` know the text of the page, the names of its elements, the words under a name, and
what the fields hold. Some things are on the screen and not in there, or the other way round. Look at
the picture before you trust a step that depends on one of them.

Drawn, but not read:

- In a popup, a word in a plain `span` of a flex row has no element, and a popup does not give its whole
  text as a page does: the words of the sheet of the shortcuts, for example. `see` fails on such a word,
  and `gone` proves nothing.
- A tooltip is not in `see`, except the one of a paragraph, which is its name there. It is the `tip` of
  its element: `popup` and `Node.said` read it. The tooltip of the `span` around a dimmed button is
  nowhere.
- The tone of a dot, and an icon. `window.colours(x, y)` reads one on the screen, under a popup too.
- The place of a line of a log: its words are in the page, but it has no element.

Read, but not drawn:

- What some pages hide for the clipboard. `said` takes away the Markdown of a page (in French only), the
  one of a chain with its JSON, and the command of a deletion, by the way they begin and end. The names
  that a group copies, and a reason written for the screen readers alone, look like any other text and
  stay.
- An element that is transparent, or under a toast. A button that shows when the mouse is over its row
  is there without the mouse.
- The choices of a native list that is closed.

The picture is taken just before the text file: on a page that moves, the two may differ by a moment.

## Where it runs

On GitHub, by [window.yml](../../.github/workflows/window.yml): push a branch named
`real-cluster/<something>`, or run the workflow by hand. The app is built once, and built again only
when `crates/` changes. Each scenario has its own job and its own cluster, made by the scripts of
[tests/kind](../kind/README.md).

Each job keeps, for seven days, the artifact `window-<scenario>`: `report.md`, one picture and one
text file per step (what the page said, with the place of each element), and what the app printed.

`report.md` gives the seconds of each step and of the whole, and for a step that failed:

- a wait: the dialog in the way, the toasts that came and went, and the first lines of the page. The
  picture is the one of that moment;
- an `assert`: its line, then its message, or the values in it when it has none.

The picture and the text of a step are those of its window: `second.step(…)` is about the second one,
which comes in front for them. A window that is closed by then leaves the last page it said, and the
step fails.

[run.sh](run.sh) refuses to run elsewhere: it is not made for the screen of a person.

## Writing a scenario

A file `<name>.py` with `play(window, cluster)`, and a line in the matrix of the workflow:

```python
def play(window, cluster):
    with window.step("scale web to 3"):
        window.go("Deployments")
        window.click("Actions sur web")
        ...
        cluster.wait("web has 3 replicas", lambda: cluster.get("deploy", "web", "play")["spec"]["replicas"] == 3)
```

- One `step` is one thing somebody does. When it fails, the report keeps the reason and the picture,
  `clear` closes the popup and the menu and drops the text that was not kept, and the next step starts:
  a step brings itself where it needs to be.
- The picture of a step that passed is taken at its end. `window.shot("…")` takes one in the middle, for
  what the step opens and closes.
- Look for the words of the page, not for places: `click`, `row`, `rows`, `see`, `go`.
- Wait for what should come (`see`, `wait_for`, `cluster.wait`), never for a time.
- What most scenarios need is in [window.py](window.py), so that each does not write its own:
  - an object: `open_object("Pods", "web", "Logs")`, `tab`, `header` (its status, apart from the rest of
    its page);
  - a popup: `popup(title, "what it says")`, then `press("Supprimer", within=it)`, which waits until the
    button takes a click, then `closed(title)`;
  - the mouse: `with held("ctrl"):` around a click, `click(…, side="right")` for a button that is part
    of its line, `in_sight` for what a list may cut;
  - the keys: `focused()`, which is `None` when the page lost them;
  - the clipboard: `put_clipboard(text)`, `put_clipboard("")` before a copy, `clipboard()`.
- `see` leaves the sidebar out, since it names every page.
- Check the cluster after each action, not only the page.
- The text files of an earlier run are the best way to know the names and the roles of a page.

A second window comes from [second.py](second.py), with folders of its own. Its opening is a step, its steps go
in the same report, and it closes with its block:

```python
with second_app(window, "small-account", "open the app with a small account", kubeconfig, context) as small:
    with small.step("it may not read the Secrets"):
        ...
with app_behind_relay(window, cluster, "offline", "open the app on a network that goes down") as (second, relay):
    with second.step("the network goes down, then it is back"):
        relay.cut()
        second.see("Hors ligne")
        relay.open()
```
