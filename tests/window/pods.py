"""A Pod that lives: its logs, its shells, its files, the ports that reach it, and what it uses.

Everything is in a namespace of its own:

- `box` serves the folder /work over HTTP: the shells, the files, a port of a Pod, the usage;
- `levels` writes a known set of lines, then `tick N` every second, and `wide` long ones: the logs;
- `again` stopped once: the logs of a run before, and of a container that stops;
- `talk`, a Deployment of two Pods that say their name, and its Service.
"""

import contextlib
import http.client
import pathlib
import re
import shutil
import subprocess
import time
import urllib.request

from cluster import BUSYBOX
from window import Failed, clipboard

NS = "kd-win-pods"
# The ports of this computer: of the Service `talk`, of the Pod `box`.
LOCAL, LOCAL_POD = 18080, 18081
SERVICE = f"http://127.0.0.1:{LOCAL} vers Service talk, port 80"
DOWNLOADS = pathlib.Path.home() / "Downloads"
# How high a line of the logs is, while it is not wrapped (D7).
LINE = 22

OBJECTS = """
apiVersion: v1
kind: Pod
metadata: {name: box}
spec:
  terminationGracePeriodSeconds: 0
  containers:
    - name: main
      image: IMAGE
      command:
        - sh
        - -c
        - |
          mkdir -p /work/deep
          echo first > /work/notes.txt
          echo "it has a space" > "/work/deep/a name"
          ln -s notes.txt /work/link
          exec httpd -f -p 8080 -h /work
      ports: [{containerPort: 8080}]
      resources:
        requests: {cpu: 10m, memory: 16Mi}
        limits: {cpu: 100m, memory: 64Mi}
---
apiVersion: v1
kind: Pod
metadata: {name: levels}
spec:
  terminationGracePeriodSeconds: 0
  containers:
    - name: app
      image: IMAGE
      command:
        - sh
        - -c
        - |
          filler() { i=0; while [ $i -lt 150 ]; do echo "filler $i"; i=$((i+1)); done; }
          echo "INFO the app starts"
          echo "needle at the top"
          filler
          echo "WARN the disk fills up"
          echo "ERROR the disk is full"
          echo "    at Disk.write"
          echo "needle in the middle"
          filler
          echo "ERROR the disk is full again"
          echo "needle at the end"
          n=0; while :; do echo "tick $n"; n=$((n+1)); sleep 1; done
    - name: side
      image: IMAGE
      command: [sh, -c, 'echo "hello from the side"; exec sleep 86400']
---
apiVersion: v1
kind: Pod
metadata: {name: wide}
spec:
  terminationGracePeriodSeconds: 0
  containers:
    - name: main
      image: IMAGE
      command:
        - sh
        - -c
        - |
          long=$(seq -s . 1 200)
          i=0; while [ $i -lt 200 ]; do echo "wide $i $long"; i=$((i+1)); done
          exec sleep 86400
---
apiVersion: v1
kind: Pod
metadata: {name: again}
spec:
  terminationGracePeriodSeconds: 0
  volumes: [{name: kept, emptyDir: {}}]
  containers:
    - name: main
      image: IMAGE
      volumeMounts: [{name: kept, mountPath: /kept}]
      command:
        - sh
        - -c
        - |
          echo x >> /kept/runs
          run=$(wc -l < /kept/runs)
          echo "this is run $run"
          [ $run = 1 ] && exit 3
          while [ ! -e /kept/stop ]; do sleep 1; done
          rm /kept/stop
---
apiVersion: apps/v1
kind: Deployment
metadata: {name: talk}
spec:
  replicas: 2
  selector: {matchLabels: {app: talk}}
  template:
    metadata: {labels: {app: talk}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: main
          image: IMAGE
          command:
            - sh
            - -c
            - |
              mkdir -p /www; hostname > /www/index.html; httpd -p 8080 -h /www
              n=0; while [ ! -e /tmp/stop ]; do echo "I am $(hostname) $n"; n=$((n+1)); sleep 1; done
          readinessProbe: {httpGet: {port: 8080, path: /}, periodSeconds: 1}
          ports: [{name: http, containerPort: 8080}]
          resources:
            requests: {cpu: 5m, memory: 8Mi}
            limits: {cpu: 50m, memory: 32Mi}
---
apiVersion: v1
kind: Service
metadata: {name: talk}
spec: {selector: {app: talk}, ports: [{name: http, port: 80, targetPort: http}]}
""".replace("IMAGE", BUSYBOX)


def check(right, wrong):
    if not right:
        raise Failed(wrong)


# --- the cluster ------------------------------------------------------------------------------


def kubectl(cluster, *arguments, check=True):
    return cluster.kubectl("-n", NS, *arguments, check=check)


def inside(cluster, pod, *command):
    """What a command of the container prints, or nothing when it fails."""
    return kubectl(cluster, "exec", pod, "--", *command, check=False).strip()


def talking(cluster):
    """The names of the Pods of `talk` that are not leaving."""
    names = "{range .items[*]}{.metadata.name}={.metadata.deletionTimestamp} {end}"
    listed = kubectl(cluster, "get", "pods", "-l", "app=talk", "-o", f"jsonpath={names}")
    return [one[:-1] for one in listed.split() if one.endswith("=")]


def runs(cluster, pod):
    """How many times the first container of `pod` started, or None while it does not run."""
    states = (cluster.get("pod", pod, NS) or {}).get("status", {}).get("containerStatuses")
    if not states or "running" not in states[0]["state"]:
        return None
    return states[0]["restartCount"] + 1


def debuggers(cluster):
    """The states of the debug containers of `box`."""
    status = cluster.get("pod", "box", NS)["status"]
    return [one["state"] for one in status.get("ephemeralContainerStatuses", [])]


def answer(port, path="/"):
    """What this computer answers on `port`, or None when nothing listens there."""
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=5) as page:
            return page.read().decode().strip()
    except (OSError, http.client.HTTPException):
        return None


# --- the window -------------------------------------------------------------------------------


def leave(window):
    """Back to the list: an open object keeps the title of its list above it."""
    for _ in range(4):
        back = window.find("Retour", role="push button")
        if back is None:
            return
        window.click(back)
    raise Failed("the object stays open")


def show_list(window, page):
    """The list `page`, with our namespace only: a row that is out of view is not in the page."""
    leave(window)
    window.go(page)
    ours = f"Namespace {NS}"
    if window.find(ours, role="combo box") is None:
        window.click("Namespace", role="combo box", whole=False)
        window.type("win-pods")
        window.click(NS, role="list item")
        window.key("Escape")
        window.wait_for("the namespace is not picked", lambda: window.find(ours, role="combo box"))


def open_object(window, page, name):
    """Opens an object from its list, with a click on its name."""
    show_list(window, page)
    row = window.row(name)
    window.click(next(cell for cell in row.children if name in (cell.name, cell.tip)))
    window.wait_for(f"{name} does not open", lambda: window.find(name, role="heading"))


def confirm(window, cluster, button):
    """The popup names the cluster. Its button waits half a second: it takes no double click."""
    see(window, f"Action protégée sur {cluster.context}")
    window.wait_for(f"{button!r} stays off", lambda: is_on(window.find(button, role="push button")))
    time.sleep(0.7)
    window.click(button, role="push button")
    gone(window, "Action protégée sur")


def is_on(node):
    return node is not None and "disabled" not in node.states


def toggle(window, name):
    """A button that stays down. `name` may be a pattern: some of them count."""
    return window.wait_for(f"no button {name!r}", lambda: window.find(name, role="toggle button"))


def drawn(window):
    """The words of the whole page as one text, the sidebar first. The words of a plain `span` (a line
    of the logs, the title of a section of a Pod) have no element of their own on the bus: only the
    element around the page holds them, and `window.said()` leaves it out."""
    return max((node.name for node in window.nodes()), key=len, default="")


def everything(window):
    """The same words, with those of the buttons, of the tooltips and of the fields."""
    return " ".join(text for node in window.nodes() for text in (node.name, node.value, node.tip) if text)


def see(window, *texts, timeout=20):
    """As `window.see`, in all that the page holds."""
    for text in texts:
        window.wait_for(f"the page does not say {text!r}", lambda t=text: t in everything(window), timeout)


def gone(window, *texts):
    """As `window.gone`, in all that the page holds."""
    for text in texts:
        window.wait_for(f"the page still says {text!r}", lambda t=text: t not in everything(window))


def pick(window, name, down):
    """Takes the option `down` places under the current one. The system draws this menu out of the
    page, so only the keys reach it."""
    window.click(name, role="combo box")
    window.key(*["Down"] * down, "Return")


# --- the logs ---------------------------------------------------------------------------------


def open_logs(window, page, name):
    open_object(window, page, name)
    window.click("Logs", role="page tab")


def ticks(window):
    """The numbers of the lines `tick N` that are drawn, from the top. Only the lines in view are
    drawn, and 20 more on each side."""
    return [int(number) for number in re.findall(r"\btick (\d+)", drawn(window))]


def later(window, than):
    """Waits for a line `tick` well after `than`."""
    return window.wait_for(f"no line after tick {than}", lambda: max(ticks(window), default=-1) > than + 2)


def heard(window):
    """The Pods of `talk` whose lines are drawn, with the number of the last line of each."""
    return {pod: int(number) for pod, number in re.findall(r"\bI am (\S+) (\d+)", drawn(window))}


def wide_lines(window):
    """How many lines of the Pod `wide` are drawn."""
    return len(re.findall(r"\bwide \d+ 1\.2\.3", drawn(window)))


def lines_in_view(window):
    """Where the first line drawn starts, and where the view ends. The words of a line are on the page
    even when it is out of sight: its place is what says that somebody can read it. The first element
    of the logs is an empty room, as high as the lines before those drawn."""
    logs = next(node for node in window.nodes() if node.role == "log")
    _, top, _, height = logs.box
    _, room, _, before = logs.children[0].box
    return room + before, top + height


def see_the_end(window):
    """The last line of the Pod `wide` is over the bottom edge, and the view is not empty."""
    see(window, "wide 199 1.2.3")
    said = {}

    def look():
        first, edge = lines_in_view(window)
        said["place"] = f"the last line ends at {first + LINE * wide_lines(window)}, the view at {edge}"
        # Less than one line of play: a line cut in two is not read.
        return edge - LINE * 5 < first + LINE * wide_lines(window) < edge + LINE / 2
    try:
        window.wait_for("", look, 6)
    except Failed as error:
        raise Failed(f"the end of the logs is not in view: {said['place']}") from error


def play_logs(window, cluster):
    with window.step("Read the logs of a Pod, pause them, and go on without losing a line"):
        open_logs(window, "Pods", "levels")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        check("pressed" in toggle(window, "Suivre").states, "the logs do not follow")
        later(window, max(ticks(window)))
        window.click("En pause", role="toggle button")
        see(window, "En pause · dernière ligne à")
        held = max(ticks(window))
        time.sleep(3)  # The Pod writes three lines meanwhile.
        check(max(ticks(window)) == held, "a line came during the pause")
        window.click("En pause", role="toggle button")
        later(window, held)
        seen = ticks(window)
        check(seen == list(range(seen[0], seen[-1] + 1)), f"lines are lost or doubled: {seen}")

    with window.step("Go to the first line, see that new ones wait, and come back to the end"):
        open_logs(window, "Pods", "levels")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        window.key("Home")
        see(window, "the app starts")
        check("pressed" not in toggle(window, "Suivre").states, "it still follows, at the top")
        see(window, "nouvelles lignes · reprendre")
        check(not ticks(window), "the end is drawn at the top")
        window.key("End")
        gone(window, "nouvelles lignes · reprendre")
        window.wait_for("the last lines do not come back", lambda: ticks(window))
        check("pressed" in toggle(window, "Suivre").states, "it does not follow again")

    with window.step("Search in the logs, and go from one answer to the next"):
        open_logs(window, "Pods", "levels")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        window.key("slash")
        window.type("needle")
        see(window, "3 résultats")
        # The three answers are 150 lines apart: one is drawn only when the view is on it.
        see(window, "at the top")
        window.shot("a search in the logs")
        window.key("Return")
        see(window, "in the middle")
        gone(window, "at the top")
        window.click("Résultat suivant", role="push button")
        see(window, "at the end")
        window.key("shift+n")
        see(window, "in the middle")
        window.key("n")
        see(window, "at the end")
        gone(window, "in the middle")
        window.key("slash")
        window.key("ctrl+a")
        window.type("zzz")
        see(window, "Aucun résultat pour « zzz »")
        window.key("Escape")
        window.wait_for("the search is not cleared", lambda: not any(
            "Aucun résultat" in node.tip or "zzz" in node.value for node in window.nodes()))
        check(window.find("levels", role="heading"), "Escape closed the Pod too")

    with window.step("Show the errors only, without their time"):
        open_logs(window, "Pods", "levels")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        for level in (r"^Avert\.\s*1$", r"^Info\s*1$"):
            toggle(window, re.compile(level))
        # Two lines ERROR, and the line of the stack under the first one.
        window.click(re.compile(r"^Erreur\s*3$"), role="toggle button")
        gone(window, "filler", "needle", "tick", "the disk fills up")
        see(window, "at Disk.write", "the disk is full again")
        dated = re.compile(r"\d\d:\d\d:\d\d ERROR the disk is full")
        check(dated.search(drawn(window)), "the lines have no time")
        window.click("Horodatage", role="toggle button")
        window.wait_for("the times stay", lambda: not dated.search(drawn(window)))
        see(window, "ERROR the disk is full")
        window.key("shift+e")
        window.wait_for("the other lines do not come back", lambda: ticks(window))

    # `wide` writes nothing more: no new line comes to put the view right.
    with window.step("Read the end of the logs of a Pod that says nothing more"):
        open_logs(window, "Pods", "wide")
        see_the_end(window)
        check("pressed" in toggle(window, "Suivre").states, "the logs do not follow")

    with window.step("Show one level of a Pod that says nothing more, then every line again"):
        open_logs(window, "Pods", "wide")
        see(window, "wide 199 1.2.3")
        window.click(re.compile(r"^Erreur\s*0$"), role="toggle button")
        window.wait_for("the lines without a level stay", lambda: wide_lines(window) == 0)
        window.click("Tous", role="toggle button")
        see_the_end(window)

    with window.step("Wrap the long lines"):
        open_logs(window, "Pods", "wide")
        see(window, "wide 199 1.2.3")
        flat = wide_lines(window)
        window.click("Retour à la ligne", role="toggle button")
        # Each line takes several rows then: fewer of them fill the view.
        window.wait_for("as many lines as before", lambda: 0 < wide_lines(window) < flat * 0.7)
        see(window, "wide 199 1.2.3")
        window.shot("wrapped lines")
        first, edge = lines_in_view(window)
        check(first < edge, f"the page is empty: the first line drawn is at {first}, the view ends at {edge}")
        window.click("Retour à la ligne", role="toggle button")
        window.wait_for("the lines stay wrapped", lambda: wide_lines(window) == flat)
        see_the_end(window)

    with window.step("Read the other container of the Pod"):
        open_logs(window, "Pods", "levels")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        check(not is_on(toggle(window, "Précédente")), "a run before is offered, and there is none")
        see(window, "Pas d'exécution précédente : app n'a pas redémarré")
        pick(window, "Conteneur", 1)
        see(window, "hello from the side")
        gone(window, "tick")

    with window.step("Save the lines of a Pod in a file"):
        open_logs(window, "Pods", "levels")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        # The file holds every line, whatever the page shows.
        window.click(re.compile(r"^Erreur\s*3$"), role="toggle button")
        before = set(DOWNLOADS.glob("levels-app-*.log"))
        window.click("Télécharger les lignes (.log)", role="push button")
        see(window, "Enregistré dans")
        saved = set(DOWNLOADS.glob("levels-app-*.log")) - before
        check(len(saved) == 1, f"not one new file: {saved}")
        saved = saved.pop()
        lines = saved.read_text().splitlines()
        for wanted in ("INFO the app starts", "needle in the middle", "tick 0"):
            check(any(line.endswith(f" {wanted}") for line in lines), f"no {wanted!r} in the file")
        undated = [line for line in lines if not re.match(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\S* ", line)]
        check(not undated, f"lines without their time: {undated[:3]}")
        check(saved.stat().st_mode & 0o777 == 0o600, "the file can be read by others")
        window.click("Fermer", role="push button")
        gone(window, "Enregistré dans")

    with window.step("Read what a container said before it restarted"):
        run = cluster.wait("again does not run", lambda: runs(cluster, "again"))
        open_logs(window, "Pods", "again")
        see(window, f"this is run {run}")
        window.click("Précédente", role="toggle button")
        see(window, f"this is run {run - 1}")
        gone(window, f"this is run {run}")
        window.click("Actuelle", role="toggle button")
        see(window, f"this is run {run}")
        gone(window, f"this is run {run - 1}")

    with window.step("A container stops while it is read: say so, and read the next run"):
        run = cluster.wait("again does not run", lambda: runs(cluster, "again"))
        open_logs(window, "Pods", "again")
        see(window, f"this is run {run}")
        inside(cluster, "again", "touch", "/kept/stop")
        see(window, "Flux terminé")
        cluster.wait("again does not come back", lambda: runs(cluster, "again") == run + 1)
        window.click("Reprendre", role="push button")
        see(window, f"this is run {run + 1}")
        gone(window, "Flux terminé")

    with window.step("Read the two Pods of a Deployment together, then one of them"):
        pods = set(talking(cluster))
        open_logs(window, "Deployments", "talk")
        window.wait_for(f"not the lines of {pods}", lambda: set(heard(window)) == pods)
        window.shot("the logs of a Deployment")
        pick(window, "Pod", 1)
        alone = window.wait_for("not the lines of one Pod", lambda: len(heard(window)) == 1 and heard(window))
        pod, line = alone.popitem()
        window.wait_for(f"no new line of {pod}", lambda: heard(window).get(pod, 0) > line + 1)
        check(set(heard(window)) == {pod}, "the lines of the other Pod come back")

    with window.step("A container of the Deployment restarts while it is read"):
        open_logs(window, "Deployments", "talk")
        # Its lines count from 0 again after the restart.
        pod, line = window.wait_for("no Pod has said enough", lambda: next(
            (one for one in heard(window).items() if one[1] > 10), None))
        inside(cluster, pod, "touch", "/tmp/stop")
        cluster.wait(f"{pod} does not restart", lambda: runs(cluster, pod) == 2)
        window.wait_for(f"the new run of {pod} is not read", lambda: heard(window).get(pod, line) < line, 40)

    with window.step("A Pod of the Deployment is replaced while it is read"):
        open_logs(window, "Deployments", "talk")
        pods = talking(cluster)
        window.wait_for(f"not the lines of {pods}", lambda: set(heard(window)) == set(pods))
        kubectl(cluster, "delete", "pod", pods[0], "--wait=false")
        see(window, f"1 Pod parti : {pods[0].rsplit('-', 1)[1]}, ses lignes restent", timeout=40)
        new = cluster.wait("no new Pod", lambda: set(talking(cluster)) - set(pods)).pop()
        see(window, f"1 nouveau Pod : {new.rsplit('-', 1)[1]}", timeout=40)
        window.wait_for(f"the lines of {new} do not come", lambda: new in heard(window), 40)


# --- the shells -------------------------------------------------------------------------------


def tab(window, pod, container):
    """The tab of a shell, or None."""
    return window.find(re.compile(rf"^{pod}\s*{container}$"), role="page tab")


def ask_shell(window, pod, container):
    """The popup of a shell in `container`: nothing is open yet."""
    open_object(window, "Pods", pod)
    window.click("Shell", role="push button", whole=False)
    title = window.wait_for("no list of the containers", lambda: window.find(
        re.compile(rf"^Shell {NS}/{pod}$"), role="heading"))
    window.click(container, role="list item", within=title.parent)
    see(window, "Action protégée sur", f"dans le conteneur {container}")


def shell(window, cluster, pod, container):
    """A shell of `container` that has the keyboard: the one that is open, or a new one."""
    there = tab(window, pod, container)
    if there is None:
        ask_shell(window, pod, container)
        confirm(window, cluster, "Ouvrir le shell")
    else:
        window.click(there)

    def shown():
        now = tab(window, pod, container)
        return now is not None and "selected" in now.states
    window.wait_for(f"no tab for {pod}, {container}", shown)
    gone(window, "Connexion à")
    see(window, "/ #")


def say(window, line):
    """Types a line in the terminal. What it answers is worked out by the shell, so that the answer
    is never what was typed."""
    window.type(line)
    window.key("Return")


def size(window, tag):
    """The lines and the columns that a program of the shell in front sees."""
    say(window, f"echo {tag}$(stty size | tr ' ' x).")
    told = window.wait_for("the terminal has no size", lambda: re.search(
        rf"{tag}(\d+)x(\d+)\.", everything(window)))
    return int(told[1]), int(told[2])


def entries(window):
    """The places of the first pages of the sidebar."""
    return [node.box for node in window.nodes() if node.role == "link"][:8]


def play_shells(window, cluster):
    with window.step("Ask for a shell, and give it up"):
        ask_shell(window, "box", "main")
        see(window, f"Pod {NS}/box")
        window.key("Escape")
        gone(window, "Action protégée sur")
        check(tab(window, "box", "main") is None, "a shell is open")

    with window.step("Open a shell, type in it, and read its answer"):
        show_list(window, "Pods")
        before = entries(window)
        shell(window, cluster, "box", "main")
        check(entries(window) == before, "the sidebar moved when the shell opened")
        say(window, "echo sum=$((40+2))")
        see(window, "sum=42")
        say(window, "echo witness > /tmp/typed")
        cluster.wait("nothing was typed in the container", lambda: inside(
            cluster, "box", "cat", "/tmp/typed") == "witness")
        window.shot("a shell")

    with window.step("Work in a shell: the sidebar stays where it is"):
        shell(window, cluster, "box", "main")
        before = entries(window)
        check(len(before) == 8, f"not the pages of the sidebar: {before}")
        # The panel is drawn again at each line, for five seconds.
        say(window, "for i in 1 2 3 4 5; do echo turn$((i*11)); sleep 1; done")
        for _ in range(8):
            now = entries(window)
            check(now == before, f"the sidebar moves: {before[:2]}, then {now[:2]}")
        # The five lines did come: the panel was drawn again meanwhile.
        see(window, "turn55")

    with window.step("Open a second shell beside the first: each one keeps its text"):
        shell(window, cluster, "box", "main")
        say(window, "echo one=$((0+1))")
        see(window, "one=1")
        shell(window, cluster, "levels", "side")
        say(window, "echo two=$((1+1))")
        see(window, "two=2")
        gone(window, "one=1")
        window.click(tab(window, "box", "main"))
        see(window, "one=1")
        gone(window, "two=2")
        window.key("ctrl+5")
        see(window, "two=2")

    with window.step("Change the size of the window: the terminal follows"):
        shell(window, cluster, "box", "main")
        left, top, right, bottom = window.frame()
        before = size(window, "before")
        try:
            window.resize(1200, 760)
            after = size(window, "after")
        finally:
            window.resize(right - left, bottom - top)
        check(after[0] < before[0] and after[1] < before[1], f"{before} lines and columns, then {after}")

    with window.step("Make the shells larger, fold them away, and bring them back"):
        shell(window, cluster, "box", "main")
        say(window, "echo kept=$((3+4))")
        see(window, "kept=7")

        def height():
            return window.find("Shells ouverts").box[3]

        normal = height()
        window.click("Agrandir")
        window.wait_for("the shells are not larger", lambda: height() > normal * 1.3)
        window.click("Réduire")
        window.wait_for("the shells stay large", lambda: height() == normal)
        window.click("Replier")
        gone(window, "kept=7")
        window.click("Déplier")
        see(window, "kept=7")

    with window.step("Close a shell that runs, then end the other one"):
        shell(window, cluster, "box", "main")
        shell(window, cluster, "levels", "side")
        window.click("Fermer levels · side", role="push button")
        window.wait_for("the tab stays", lambda: tab(window, "levels", "side") is None)
        shell(window, cluster, "box", "main")
        say(window, "exit 3")
        see(window, "Le programme s'est terminé avec le code 3.", "Rouvrir…")
        window.click(re.compile(r"^Fermer( Entrée)?$"), role="push button")
        gone(window, "Shells ouverts")


def ask_debug(window):
    open_object(window, "Pods", "box")
    window.click("Shell", role="push button", whole=False)
    window.click("Conteneur de debug…", role="push button", whole=False)


def play_debug(window, cluster):
    adds = "Ajouter un conteneur de debug à côté de main"

    with window.step("Ask for a debug container, with a wrong image, and give it up"):
        ask_debug(window)
        see(window, adds, "SYS_PTRACE")
        button = "Ajouter et ouvrir"
        window.wait_for("the Pod is not read", lambda: is_on(window.find(button, role="push button")))
        window.fill("Image", "busy box", role="entry")
        see(window, "Ce n'est pas un nom d'image.")
        check(not is_on(window.find(button, role="push button")), "a wrong image can be added")
        window.click("Annuler", role="push button")
        gone(window, adds)
        check(not debuggers(cluster), "a container was added")

    with window.step("Add a debug container: it sees the processes of the Pod, and leaves with its shell"):
        ask_debug(window)
        see(window, adds)
        window.wait_for("the Pod is not read", lambda: is_on(window.find("Ajouter et ouvrir", role="push button")))
        window.fill("Image", BUSYBOX, role="entry")
        confirm(window, cluster, "Ajouter et ouvrir")
        window.wait_for("no tab for it", lambda: tab(window, "box", "main · debug"), 60)
        see(window, "/ #", timeout=60)
        say(window, "ps | grep 'htt[p]d'")
        see(window, "httpd -f -p 8080")
        states = debuggers(cluster)
        check(len(states) == 1 and "running" in states[0], f"not one container that runs: {states}")
        # Asked again, the app offers the one that is there.
        ask_debug(window)
        see(window, "tourne déjà dans ce Pod : rien n'est ajouté.")
        window.click("Annuler", role="push button")
        gone(window, "Action protégée sur")
        window.click(tab(window, "box", "main · debug"))
        say(window, "exit")
        see(window, "Le shell est fermé.")
        cluster.wait("the container goes on without its shell", lambda: [
            list(state) for state in debuggers(cluster)] == [["terminated"]])
        window.click(re.compile(r"^Fermer( Entrée)?$"), role="push button")
        gone(window, "Shells ouverts")


# --- the files --------------------------------------------------------------------------------


def open_path(window, path):
    """Types a path in the Files tab."""
    window.click("Taper un chemin", role="push button")
    window.wait_for("no field for the path", lambda: window.find("Taper un chemin", role="entry"))
    window.key("ctrl+a")
    window.type(path)
    window.key("Return")


def open_files(window, path):
    """The files of `box`, in the folder `path`."""
    open_object(window, "Pods", "box")
    window.click("Fichiers", role="page tab")
    window.row("etc")
    open_path(window, path)


def words(row):
    """What a row says, its cells one after the other."""
    return " ".join(node.name for node in row.all())


@contextlib.contextmanager
def system_panel(path):
    """The file panel of the system, which answers `path`.

    The app asks the desktop for it, and without a desktop it runs `zenity`. A runner has neither:
    this program takes the place of `zenity`, in the first folder of the PATH.
    """
    program = pathlib.Path(shutil.which("kubectl")).parent / "zenity"
    program.write_text(f"#!/bin/sh\necho '{path}'\n")
    program.chmod(0o755)
    try:
        yield
    finally:
        program.unlink()


def play_files(window, cluster):
    with window.step("Go to the Files tab with the arrows: nothing is read before it is asked"):
        open_object(window, "Pods", "box")
        window.click("Logs", role="page tab")
        window.key("Right")
        see(window, "Kubetaro lance stat dans le conteneur")
        check(window.find("Fichiers de main") is None, "the files are read already")
        window.key("f")
        window.row("etc")

    with window.step("Go through the folders of a container"):
        open_object(window, "Pods", "box")
        window.click("Fichiers", role="page tab")
        window.click(window.row("work"))
        told = words(window.row("notes.txt"))
        for wanted in ("6 o", "root:root", "rw-r--r--"):
            check(wanted in told, f"no {wanted!r} in {told!r}")
        # The target of the link is beside its name.
        see(window, "→ notes.txt", "3 éléments")
        window.shot("the files of a container")
        window.click(window.row("deep"))
        window.row("a name")
        window.click("Dossier parent", role="push button")
        window.row("notes.txt")
        window.click("/", role="push button")
        window.row("etc")

    with window.step("Type a path: a folder, nothing, a file"):
        open_files(window, "/work/deep")
        window.row("a name")
        open_path(window, "/nowhere")
        see(window, "Rien à cet endroit, ou le compte du conteneur ne le voit pas.")
        open_path(window, "/work/notes.txt")
        see(window, "Ce chemin est un fichier, pas un dossier.")
        open_path(window, "/work")
        window.row("notes.txt")

    with window.step("Download a file twice: the first copy is not replaced"):
        open_files(window, "/work")
        first, second = DOWNLOADS / "notes.txt", DOWNLOADS / "notes-1.txt"
        check(not first.exists() and not second.exists(), "a copy is there already")
        window.click("Télécharger notes.txt", role="push button")
        see(window, "notes.txt est dans")
        check(first.read_text() == "first\n", "the copy is not the file")
        check(first.stat().st_mode & 0o777 == 0o600, "the copy can be read by others")
        inside(cluster, "box", "sh", "-c", "echo second > /work/notes.txt")
        try:
            window.click("Relire le dossier", role="push button")
            window.wait_for("the new size is not read", lambda: "7 o" in words(window.row("notes.txt")))
            window.click("Télécharger notes.txt", role="push button")
            window.wait_for("no second copy", second.exists)
            window.wait_for("the second copy is not whole", lambda: second.read_text() == "second\n")
            check(first.read_text() == "first\n", "the first copy was replaced")
        finally:
            inside(cluster, "box", "sh", "-c", "echo first > /work/notes.txt")

    with window.step("Download a folder"):
        open_files(window, "/work/deep")
        window.row("a name")
        window.click("Télécharger le dossier", role="push button")
        see(window, "1 fichier de deep dans")
        check((DOWNLOADS / "deep" / "a name").read_text() == "it has a space\n", "the copy is not the folder")

    with window.step("Send a file in a container, then another one with the same name"):
        sent = pathlib.Path.home() / "sent.txt"
        sent.write_text("one from the window\n")
        with system_panel(sent):
            open_files(window, "/work")
            window.row("notes.txt")
            window.click("Envoyer un fichier…", role="push button")
            see(window, "Envoyer un fichier dans le conteneur main", "Rien ne porte ce nom : le fichier sera créé.")
            see(window, "/work/sent.txt")
            window.key("Escape")
            gone(window, "Action protégée sur")
            check("sent.txt" not in inside(cluster, "box", "ls", "/work"), "it was sent")
            window.click("Envoyer un fichier…", role="push button")
            confirm(window, cluster, "Envoyer")
            see(window, "sent.txt est écrit dans main.")
            window.row("sent.txt")
            check(inside(cluster, "box", "cat", "/work/sent.txt") == "one from the window", "not this file")
            sent.write_text("another one\n")
            window.click("Envoyer un fichier…", role="push button")
            see(window, "Un fichier porte ce nom : il sera remplacé, et l'ancien sera perdu.")
            confirm(window, cluster, "Envoyer")
            cluster.wait("the file is not replaced", lambda: inside(
                cluster, "box", "cat", "/work/sent.txt") == "another one")


# --- what it uses -----------------------------------------------------------------------------


def play_usage(window, cluster):
    def gauge(name, asked):
        """What the chart `name` says: what is used now, then what is asked for and the limit."""
        says = re.compile(rf"^{name} : Utilisé : \d.*, {asked}")
        return window.wait_for(f"no chart {says.pattern!r}", lambda: window.find(says), 100)

    with window.step("Read what each Pod uses in the list"):
        show_list(window, "Pods")
        for asked in ("Demandé : 10m, Limite : 100m", "Demandé : 16 Mi, Limite : 64 Mi"):
            says = re.compile(rf"^Utilisé : \d.*, {asked}$")
            window.wait_for(f"no cell {says.pattern!r}", lambda s=says: any(
                s.search(said) for node in window.row("box").all() for said in (node.name, node.tip)), 100)

    with window.step("Look at the curves of a Pod, then at their numbers"):
        open_object(window, "Pods", "box")
        see(window, "Consommation")
        cpu = gauge("CPU", "Demandé : 10m, Limite : 100m")
        memory = gauge("Mémoire", "Demandé : 16 Mi, Limite : 64 Mi")
        check(cpu.box[2] > 200 and memory.box[2] > 200, f"no room for the curves: {cpu.box}, {memory.box}")
        see(window, "de la limite")
        window.shot("the usage of a Pod")
        window.key("t")
        see(window, "Fermer le tableau", "Heure", "Limite", "100m", "Demandé", "16 Mi")
        check(window.find(re.compile(r"^CPU : Utilisé")) is None, "the curves stay under the table")
        window.key("t")
        gauge("CPU", "Demandé : 10m, Limite : 100m")

    with window.step("Look at what the Pods of a Deployment use together"):
        open_object(window, "Deployments", "talk")
        see(window, "Somme de 2 Pods mesurés", timeout=100)
        gauge("CPU", "Demandé : 10m, Limite : 100m")
        gauge("Mémoire", "Demandé : 16 Mi, Limite : 64 Mi")


# --- the ports --------------------------------------------------------------------------------


def ask_service(window, cluster):
    """The popup of a forward of the Service, from its page."""
    open_object(window, "Services", "talk")
    window.click("Rediriger le port 80…", role="push button")
    see(window, f"Redirection de port sur {cluster.context}")
    see(window, "Rediriger un port de cet ordinateur vers Service talk.")
    window.fill("Port local", str(LOCAL), role="entry")
    see(window, f"http://127.0.0.1:{LOCAL}")


def service_forward(window, cluster):
    """The forward of the Service: the one that runs, or a new one."""
    if answer(LOCAL) is None:
        ask_service(window, cluster)
        window.click("Démarrer", role="push button")
        window.wait_for(f"nothing answers on {LOCAL}", lambda: answer(LOCAL) in talking(cluster), 30)


def show_forwards(window):
    leave(window)
    window.go("Redirections de port")


def holds(window, field, value):
    """A field of the popup is filled already."""
    def look():
        node = window.find(field, role="entry")
        return node is not None and node.value == value
    window.wait_for(f"{field!r} does not hold {value!r}", look)


def copied():
    """What was copied last, or nothing."""
    try:
        return clipboard()
    except subprocess.CalledProcessError:
        return ""


def beside(window, name, button):
    """The button `button` on the line of the forward `name`."""
    def look():
        line = window.find(name, role="push button")
        near = [node for node in window.nodes() if line and node.name == button and node.role == "push button"
                and abs(node.centre()[1] - line.centre()[1]) < line.box[3] / 2]
        return near[0] if near else None
    return window.wait_for(f"no {button!r} beside {name!r}", look)


def play_forwards(window, cluster):
    with window.step("Reach a Service from this computer"):
        ask_service(window, cluster)
        window.click("Annuler", role="push button")
        gone(window, "Redirection de port sur")
        check(answer(LOCAL) is None, "it answers, and nothing was asked")
        service_forward(window, cluster)
        see(window, f"127.0.0.1:{LOCAL}")
        window.wait_for("it cannot be stopped from here", lambda: window.find(
            "Arrêter la redirection du port 80", role="push button"))

    with window.step("Reach a Pod with ⇧F, then stop it from its page"):
        open_object(window, "Pods", "box")
        window.key("shift+f")
        see(window, "Rediriger un port de cet ordinateur vers Pod box.")
        holds(window, "Port distant", "8080")
        window.fill("Port local", str(LOCAL_POD), role="entry")
        window.click("Démarrer", role="push button")
        window.wait_for(f"nothing answers on {LOCAL_POD}", lambda: answer(LOCAL_POD, "/notes.txt") == "first", 30)
        window.click("Arrêter la redirection du port 8080", role="push button")
        window.wait_for("it still answers", lambda: answer(LOCAL_POD, "/notes.txt") is None)

    with window.step("See the forwards on their page, and copy the address"):
        service_forward(window, cluster)
        show_forwards(window)
        window.click(f"Active : {SERVICE}", role="push button")
        window.click("Copier l'URL", role="push button")
        window.wait_for("the address is not copied", lambda: copied() == f"http://127.0.0.1:{LOCAL}")
        window.shot("the forwards")

    with window.step("The Pods of the Service are replaced: the same address answers again"):
        service_forward(window, cluster)
        show_forwards(window)
        before = talking(cluster)
        kubectl(cluster, "delete", "pod", *before)
        window.wait_for("no new Pod answers", lambda: answer(LOCAL) in set(talking(cluster)) - set(before), 90)
        window.wait_for("its line does not say so", lambda: window.find(f"Active : {SERVICE}"))

    with window.step("Stop a forward, take it off the page, and find it in the last ones"):
        service_forward(window, cluster)
        show_forwards(window)
        window.click(beside(window, f"Active : {SERVICE}", "Arrêter"))
        window.wait_for("it still answers", lambda: answer(LOCAL) is None)
        window.click(beside(window, f"Stopped : {SERVICE}", "Retirer"))
        see(window, "Utilisées récemment")
        window.wait_for("its line stays", lambda: window.find(f"Stopped : {SERVICE}") is None)
        window.click(f"Démarrer… Service {NS}/talk → 80", role="push button")
        see(window, "Rediriger un port de cet ordinateur vers Service talk.")
        holds(window, "Port local", str(LOCAL))
        window.click("Annuler", role="push button")
        gone(window, "Redirection de port sur")


def play(window, cluster):
    with window.step("Prepare the Pods"):
        DOWNLOADS.mkdir(exist_ok=True)
        cluster.apply(OBJECTS, NS)
        kubectl(cluster, "wait", "--for=condition=Ready", "pod/box", "pod/levels", "pod/wide", "--timeout=150s")
        cluster.ready("deployment", "talk", NS)
        cluster.wait("again does not come back", lambda: (runs(cluster, "again") or 0) > 1)

    play_logs(window, cluster)
    play_shells(window, cluster)
    play_debug(window, cluster)
    play_files(window, cluster)
    play_usage(window, cluster)
    # Last: the Pods of the Deployment are replaced there, and metrics-server forgets them.
    play_forwards(window, cluster)
