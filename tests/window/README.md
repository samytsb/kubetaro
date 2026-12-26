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

## Where it runs

On GitHub, by [window.yml](../../.github/workflows/window.yml): push a branch named
`real-cluster/<something>`, or run the workflow by hand. The app is built once, and built again only
when `crates/` changes. Each scenario has its own job and its own cluster, made by the scripts of
[tests/kind](../kind/README.md).

Each job keeps, for seven days, the artifact `window-<scenario>`: `report.md`, one picture and one
text file per step (what the page said, with the place of each element), and what the app printed.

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
  Escape closes what is open, and the next step starts: a step brings itself where it needs to be.
- Look for the words of the page, not for places: `click`, `row`, `rows`, `see`, `go`.
- Wait for what should come (`see`, `wait_for`, `cluster.wait`), never for a time.
- `see` leaves the sidebar out, since it names every page.
- Check the cluster after each action, not only the page.
- The text files of an earlier run are the best way to know the names and the roles of a page.
