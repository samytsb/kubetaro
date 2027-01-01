"""A Pod that lives: its logs, its shells, its files, the ports that reach it, and what it uses.

Everything is in a namespace of its own:

- `box` serves the folder /work over HTTP: the shells, the files, a port of a Pod, the usage;
- `levels` writes a known set of lines, then `tick N` every second, and `wide` long ones: the logs;
- `again` stopped once: the logs of a run before, and of a container that stops;
- `too-big` asks for more than its Node has: the Node turns it away, and there is no log to read;
- `talk`, a Deployment of two Pods that say their name, and its Service.

The app is opened once more on them, for what it only does when it starts.
"""

import contextlib
import http.client
import json
import pathlib
import re
import shutil
import tempfile
import time
import urllib.request

from cluster import BUSYBOX
from second import app_behind_relay, connected_again
from window import clipboard, put_clipboard, run

NS = "kd-win-pods"
NODE = "kd-it-control-plane"
# On the title bar of the window: nothing of the page is pointed at.
AWAY = ("720", "10")
# The titles of the popups of an action and of a forward.
PROTECTED = "Action protégée sur kind-kd-it"
FORWARD = "Redirection de port sur kind-kd-it"
# The ports of this computer: of the Service `talk`, of the Pod `box`.
LOCAL, LOCAL_POD = 18080, 18081
SERVICE = f"http://127.0.0.1:{LOCAL} vers Service talk, port 80"
POD = f"http://127.0.0.1:{LOCAL_POD} vers Pod box, port 8080"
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
apiVersion: v1
kind: Pod
metadata: {name: too-big}
spec:
  nodeName: NODE
  containers:
    - name: main
      image: IMAGE
      resources: {requests: {cpu: "1000"}}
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
""".replace("IMAGE", BUSYBOX).replace("NODE", NODE)

# What `box` asks for and its limits, as the app writes them. The two Pods of `talk` come to the same.
ASKED = {"CPU": "Demandé : 10m, Limite : 100m", "Mémoire": "Demandé : 16 Mi, Limite : 64 Mi"}

# A rule of the cluster that refuses the forwards. Nobody can try one without opening it: the same rule
# refuses to delete a Service, which can be asked without doing it. Without a `reason` the API server
# answers 422, and not the 403 that looks like a missing right.
WHY_NOT = "the witness closed the forwards"
RULE = f"""
apiVersion: admissionregistration.k8s.io/v1
kind: ValidatingAdmissionPolicy
metadata: {{name: {NS}}}
spec:
  failurePolicy: Fail
  matchConstraints:
    resourceRules:
    - {{apiGroups: [""], apiVersions: [v1], operations: [CONNECT], resources: [pods/portforward]}}
    - {{apiGroups: [""], apiVersions: [v1], operations: [DELETE], resources: [services]}}
  validations:
  - {{expression: "false", reason: Forbidden, message: {WHY_NOT}}}
---
apiVersion: admissionregistration.k8s.io/v1
kind: ValidatingAdmissionPolicyBinding
metadata: {{name: {NS}}}
spec:
  policyName: {NS}
  validationActions: [Deny]
  matchResources:
    namespaceSelector: {{matchLabels: {{kubernetes.io/metadata.name: {NS}}}}}
"""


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


def turned_away(cluster):
    """The Node has said no to `too-big`, once and for all."""
    cluster.wait("too-big is not turned away",
                 lambda: cluster.get("pod", "too-big", NS)["status"].get("phase") == "Failed")


def answer(port, path="/"):
    """What this computer answers on `port`, or None when nothing listens there."""
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=5) as page:
            return page.read().decode().strip()
    except (OSError, http.client.HTTPException):
        return None


# --- the window -------------------------------------------------------------------------------


def show_list(window, page):
    """The list `page`, with our namespace only: a row that is out of view is not in the page."""
    window.go(page)
    ours = f"Namespace {NS}"
    if window.find(ours, role="combo box") is None:
        window.click("Namespace", role="combo box", whole=False)
        window.type("win-pods")
        window.click(NS, role="list item")
        window.key("Escape")
        window.wait_for("the namespace is not picked", lambda: window.find(ours, role="combo box"))


def aside():
    """Takes the mouse away before a click where it may be already: `window.click` waits until the mouse
    moves, and gives up after 15 s."""
    run("xdotool", "mousemove", *AWAY)


def confirm(window, button):
    """The popup names the cluster, and goes once its button is pressed."""
    window.press(button, within=window.popup(PROTECTED))
    window.closed(PROTECTED)


def is_on(node):
    return node is not None and "disabled" not in node.states


def toggle(window, name):
    """A button that stays down. `name` may be a pattern: some of them count."""
    return window.wait_for(f"no button {name!r}", lambda: window.find(name, role="toggle button"))


def drawn(window):
    """The text of the page. `window.said()` says each line of the logs twice, and they are counted here."""
    return max((node.name for node in window.nodes()), key=len, default="")


def pick(window, name, down):
    """Takes the option `down` places under the current one. The system draws this menu out of the
    page, so only the keys reach it."""
    window.click(name, role="combo box")
    window.key(*["Down"] * down, "Return")


# --- the logs ---------------------------------------------------------------------------------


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
    window.see("wide 199 1.2.3")

    def places():
        """Where the last line ends, and where the view does."""
        first, edge = lines_in_view(window)
        return first + LINE * wide_lines(window), edge

    def look():
        last, edge = places()
        # Less than one line of play: a line cut in two is not read.
        return edge - LINE * 5 < last < edge + LINE / 2
    wrong = "the end of the logs is not in view: the last line ends at {}, the view at {}"
    window.wait_for(lambda: wrong.format(*places()), look, 6)


def play_logs(window, cluster):
    with window.step("Read the logs of a Pod, pause them, and go on without losing a line"):
        window.open_object("Pods", "levels", "Logs")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        assert "pressed" in toggle(window, "Suivre").states, "the logs do not follow"
        later(window, max(ticks(window)))
        window.click("En pause", role="toggle button")
        window.see("En pause · dernière ligne à")
        held = max(ticks(window))
        time.sleep(3)  # The Pod writes three lines meanwhile.
        assert max(ticks(window)) == held, "a line came during the pause"
        aside()
        window.click("En pause", role="toggle button")
        later(window, held)
        seen = ticks(window)
        assert seen == list(range(seen[0], seen[-1] + 1)), f"lines are lost or doubled: {seen}"

    with window.step("Go to the first line, see that new ones wait, and come back to the end"):
        window.open_object("Pods", "levels", "Logs")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        window.key("Home")
        window.see("the app starts")
        assert "pressed" not in toggle(window, "Suivre").states, "it still follows, at the top"
        window.see("nouvelles lignes · reprendre")
        assert not ticks(window), "the end is drawn at the top"
        window.key("End")
        window.gone("nouvelles lignes · reprendre")
        window.wait_for("the last lines do not come back", lambda: ticks(window))
        assert "pressed" in toggle(window, "Suivre").states, "it does not follow again"

    with window.step("Search in the logs, and go from one answer to the next"):
        window.open_object("Pods", "levels", "Logs")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        window.key("slash")
        window.type("needle")
        window.see("3 résultats")
        # The three answers are 150 lines apart: one is drawn only when the view is on it.
        window.see("at the top")
        window.shot("a search in the logs")
        window.key("Return")
        window.see("in the middle")
        window.gone("at the top")
        window.click("Résultat suivant", role="push button")
        window.see("at the end")
        window.key("shift+n")
        window.see("in the middle")
        window.key("n")
        window.see("at the end")
        window.gone("in the middle")
        window.key("slash")
        window.key("ctrl+a")
        window.type("zzz")
        window.see("Aucun résultat pour « zzz »")
        window.key("Escape")
        window.gone("Aucun résultat", "zzz")
        assert window.object() == "levels", "Escape closed the Pod too"

    with window.step("Show the errors only, without their time"):
        window.open_object("Pods", "levels", "Logs")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        for level in (r"^Avert\.\s*1$", r"^Info\s*1$"):
            toggle(window, re.compile(level))
        # Two lines ERROR, and the line of the stack under the first one.
        window.click(re.compile(r"^Erreur\s*3$"), role="toggle button")
        window.gone("filler", "needle", "tick", "the disk fills up")
        window.see("at Disk.write", "the disk is full again")
        dated = re.compile(r"\d\d:\d\d:\d\d ERROR the disk is full")
        window.see(dated)
        window.click("Horodatage", role="toggle button")
        window.gone(dated)
        window.see("ERROR the disk is full")
        window.key("shift+e")
        window.wait_for("the other lines do not come back", lambda: ticks(window))

    # `wide` writes nothing more: no new line comes to put the view right.
    with window.step("Read the end of the logs of a Pod that says nothing more"):
        window.open_object("Pods", "wide", "Logs")
        see_the_end(window)
        assert "pressed" in toggle(window, "Suivre").states, "the logs do not follow"

    with window.step("Show one level of a Pod that says nothing more, then every line again"):
        window.open_object("Pods", "wide", "Logs")
        window.see("wide 199 1.2.3")
        window.click(re.compile(r"^Erreur\s*0$"), role="toggle button")
        window.wait_for("the lines without a level stay", lambda: wide_lines(window) == 0)
        window.click("Tous", role="toggle button")
        see_the_end(window)

    with window.step("Wrap the long lines"):
        window.open_object("Pods", "wide", "Logs")
        window.see("wide 199 1.2.3")
        flat = wide_lines(window)
        window.click("Retour à la ligne", role="toggle button")
        # Each line takes several rows then: fewer of them fill the view.
        window.wait_for("as many lines as before", lambda: 0 < wide_lines(window) < flat * 0.7)
        window.see("wide 199 1.2.3")
        window.shot("wrapped lines")
        first, edge = lines_in_view(window)
        assert first < edge, f"the page is empty: the first line drawn is at {first}, the view ends at {edge}"
        aside()
        window.click("Retour à la ligne", role="toggle button")
        window.wait_for("the lines stay wrapped", lambda: wide_lines(window) == flat)
        see_the_end(window)

    with window.step("Read the other container of the Pod"):
        window.open_object("Pods", "levels", "Logs")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        assert not is_on(toggle(window, "Précédente")), "a run before is offered, and there is none"
        window.wait_for("nothing says why there is none", lambda: toggle(
            window, "Précédente").tip == "Pas d'exécution précédente : app n'a pas redémarré")
        pick(window, "Conteneur", 1)
        window.see("hello from the side")
        window.gone("tick")

    with window.step("Save the lines of a Pod in a file"):
        window.open_object("Pods", "levels", "Logs")
        window.wait_for("no line of the Pod", lambda: ticks(window))
        # The file holds every line, whatever the page shows.
        window.click(re.compile(r"^Erreur\s*3$"), role="toggle button")
        before = set(DOWNLOADS.glob("levels-app-*.log"))
        window.click("Télécharger les lignes (.log)", role="push button")
        window.see("Enregistré dans")
        saved = set(DOWNLOADS.glob("levels-app-*.log")) - before
        assert len(saved) == 1, f"not one new file: {saved}"
        saved = saved.pop()
        lines = saved.read_text().splitlines()
        for wanted in ("INFO the app starts", "needle in the middle", "tick 0"):
            assert any(line.endswith(f" {wanted}") for line in lines), f"no {wanted!r} in the file"
        undated = [line for line in lines if not re.match(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\S* ", line)]
        assert not undated, f"lines without their time: {undated[:3]}"
        assert saved.stat().st_mode & 0o777 == 0o600, "the file can be read by others"
        window.click("Fermer", role="push button")
        window.gone("Enregistré dans")

    with window.step("Read what a container said before it restarted"):
        run = cluster.wait("again does not run", lambda: runs(cluster, "again"))
        window.open_object("Pods", "again", "Logs")
        window.see(f"this is run {run}")
        window.click("Précédente", role="toggle button")
        window.see(f"this is run {run - 1}")
        window.gone(f"this is run {run}")
        window.click("Actuelle", role="toggle button")
        window.see(f"this is run {run}")
        window.gone(f"this is run {run - 1}")

    with window.step("A container stops while it is read: say so, and read the next run"):
        run = cluster.wait("again does not run", lambda: runs(cluster, "again"))
        window.open_object("Pods", "again", "Logs")
        window.see(f"this is run {run}")
        inside(cluster, "again", "touch", "/kept/stop")
        window.see("Flux terminé")
        cluster.wait("again does not come back", lambda: runs(cluster, "again") == run + 1)
        window.click("Reprendre", role="push button")
        window.see(f"this is run {run + 1}")
        window.gone("Flux terminé")

    # The kubelet answers 400: this container is not one that it has.
    with window.step("Logs that cannot be read, and not for a missing right: no command to check one"):
        turned_away(cluster)
        window.open_object("Pods", "too-big", "Logs")
        window.see("Échec de la lecture (HTTP 400)", 'container "main" in pod "too-big" is not available',
                   "read.failed", "Réessayer")
        assert window.find("Nouvelle tentative automatique") is None, "nothing asks again by itself"
        assert window.find("Copier la commande") is None, "it is said as a missing right"

    with window.step("Read the two Pods of a Deployment together, then one of them"):
        pods = set(talking(cluster))
        window.open_object("Deployments", "talk", "Logs")
        window.wait_for(f"not the lines of {pods}", lambda: set(heard(window)) == pods)
        window.shot("the logs of a Deployment")
        pick(window, "Pod", 1)
        alone = window.wait_for("not the lines of one Pod", lambda: len(heard(window)) == 1 and heard(window))
        pod, line = alone.popitem()
        window.wait_for(f"no new line of {pod}", lambda: heard(window).get(pod, 0) > line + 1)
        assert set(heard(window)) == {pod}, "the lines of the other Pod come back"

    with window.step("A container of the Deployment restarts while it is read"):
        window.open_object("Deployments", "talk", "Logs")
        # Its lines count from 0 again after the restart.
        pod, line = window.wait_for("no Pod has said enough", lambda: next(
            (one for one in heard(window).items() if one[1] > 10), None))
        inside(cluster, pod, "touch", "/tmp/stop")
        cluster.wait(f"{pod} does not restart", lambda: runs(cluster, pod) == 2)
        window.wait_for(f"the new run of {pod} is not read", lambda: heard(window).get(pod, line) < line, 40)

    with window.step("A Pod of the Deployment is replaced while it is read"):
        window.open_object("Deployments", "talk", "Logs")
        pods = talking(cluster)
        window.wait_for(f"not the lines of {pods}", lambda: set(heard(window)) == set(pods))
        kubectl(cluster, "delete", "pod", pods[0], "--wait=false")
        window.see(f"1 Pod parti : {pods[0].rsplit('-', 1)[1]}, ses lignes restent", timeout=40)
        new = cluster.wait("no new Pod", lambda: set(talking(cluster)) - set(pods)).pop()
        window.see(f"1 nouveau Pod : {new.rsplit('-', 1)[1]}", timeout=40)
        window.wait_for(f"the lines of {new} do not come", lambda: new in heard(window), 40)


# --- the shells -------------------------------------------------------------------------------


def tab(window, pod, container):
    """The tab of a shell, or None."""
    return window.find(re.compile(rf"^{pod}\s*{container}$"), role="page tab")


def ask_shell(window, pod, container):
    """The popup of a shell in `container`: nothing is open yet."""
    window.open_object("Pods", pod)
    window.click("Shell", role="push button", whole=False)
    window.click(container, role="list item", within=window.popup(f"Shell {NS}/{pod}"))
    window.popup(PROTECTED, f"Ouvrir un shell sh dans le conteneur {container}")


def shell(window, pod, container):
    """A shell of `container` that has the keyboard: the one that is open, or a new one."""
    there = tab(window, pod, container)
    if there is None:
        ask_shell(window, pod, container)
        confirm(window, "Ouvrir le shell")
    else:
        aside()
        window.click(there)

    def shown():
        now = tab(window, pod, container)
        return now is not None and "selected" in now.states
    window.wait_for(f"no tab for {pod}, {container}", shown)
    window.gone("Connexion à")
    window.see("/ #")


def say(window, line):
    """Types a line in the terminal. What it answers is worked out by the shell, so that the answer
    is never what was typed."""
    window.type(line)
    window.key("Return")


def compose(*keys):
    """Keys that the keyboard of this screen does not have, such as a dead accent. xdotool lends them to
    a free key, and takes them back at once: the app needs a moment to read which one it was."""
    run("xdotool", "key", "--clearmodifiers", "--delay", "300", *keys)


def size(window, tag):
    """The lines and the columns that a program of the shell in front sees."""
    say(window, f"echo {tag}$(stty size | tr ' ' x).")
    told = window.wait_for("the terminal has no size", lambda: re.search(
        rf"{tag}(\d+)x(\d+)\.", window.said()))
    return int(told[1]), int(told[2])


def entries(window):
    """The places of the first pages of the sidebar."""
    return [node.box for node in window.nodes() if node.role == "link"][:8]


def play_shells(window, cluster):
    with window.step("Ask for a shell, and give it up"):
        ask_shell(window, "box", "main")
        window.popup(PROTECTED, f"Pod {NS}/box")
        window.shot("the popup of a shell")
        window.key("Escape")
        window.closed(PROTECTED)
        assert tab(window, "box", "main") is None, "a shell is open"

    with window.step("Open a shell, type in it, and read its answer"):
        before = entries(window)
        shell(window, "box", "main")
        assert entries(window) == before, "the sidebar moved when the shell opened"
        say(window, "echo sum=$((40+2))")
        window.see("sum=42")
        say(window, "echo witness > /tmp/typed")
        cluster.wait("nothing was typed in the container", lambda: inside(
            cluster, "box", "cat", "/tmp/typed") == "witness")
        window.shot("a shell")

    with window.step("Work in a shell: the sidebar stays where it is"):
        shell(window, "box", "main")
        before = entries(window)
        assert len(before) == 8, f"not the pages of the sidebar: {before}"
        # The panel is drawn again at each line, for five seconds.
        say(window, "for i in 1 2 3 4 5; do echo turn$((i*11)); sleep 1; done")
        for _ in range(8):
            now = entries(window)
            assert now == before, f"the sidebar moves: {before[:2]}, then {now[:2]}"
        # The five lines did come: the panel was drawn again meanwhile.
        window.see("turn55")

    with window.step("Open a second shell beside the first: each one keeps its text"):
        shell(window, "box", "main")
        say(window, "echo one=$((0+1))")
        window.see("one=1")
        shell(window, "levels", "side")
        say(window, "echo two=$((1+1))")
        window.see("two=2")
        window.gone("one=1")
        window.click(tab(window, "box", "main"))
        window.see("one=1")
        window.gone("two=2")
        window.key("ctrl+5")
        window.see("two=2")

    with window.step("Press Shift+Tab, compose an accent and paste two lines in a program of the shell"):
        shell(window, "box", "main")
        # It writes what it gets: Shift+Tab is ESC [ Z, and a line of a paste ends as Return does.
        say(window, "cat > /tmp/keys")
        wanted = "\x1b[Zê\nfirst pasted line\nsecond pasted line"
        try:
            window.key("shift+Tab")
            compose("dead_circumflex", "e")
            window.key("Return")
            put_clipboard("first pasted line\nsecond pasted line\n")
            window.key("ctrl+shift+v")
            window.key("ctrl+d")
            window.wait_for(lambda: f"the program got {inside(cluster, 'box', 'cat', '/tmp/keys')!r}",
                            lambda: inside(cluster, "box", "cat", "/tmp/keys") == wanted)
        finally:
            # A program that still waits would take what the next steps type.
            aside()
            window.click(tab(window, "box", "main"))
            window.key("ctrl+c")

    with window.step("Change the size of the window: the terminal follows"):
        shell(window, "box", "main")
        left, top, right, bottom = window.frame()
        before = size(window, "before")
        try:
            window.resize(1200, 760)
            after = size(window, "after")
        finally:
            window.resize(right - left, bottom - top)
        assert after[0] < before[0] and after[1] < before[1], f"{before} lines and columns, then {after}"

    with window.step("Make the shells larger, fold them away, and bring them back"):
        shell(window, "box", "main")
        say(window, "echo kept=$((3+4))")
        window.see("kept=7")

        def height():
            return window.find("Shells ouverts").box[3]

        normal = height()
        window.click("Agrandir")
        window.wait_for("the shells are not larger", lambda: height() > normal * 1.3)
        window.click("Réduire")
        window.wait_for("the shells stay large", lambda: height() == normal)
        window.click("Replier")
        window.gone("kept=7")
        window.click("Déplier")
        window.see("kept=7")

    # The logs of `wide` get another height each time, and no new line comes to put the view right.
    with window.step("Fold and enlarge the shells under the logs of a Pod that says nothing more"):
        shell(window, "box", "main")
        window.open_object("Pods", "wide", "Logs")
        see_the_end(window)
        window.click("Replier")
        see_the_end(window)
        window.click("Déplier")
        see_the_end(window)
        window.shot("the end of the logs over the shells")
        # Enlarged, the shells take the place of the logs.
        window.click("Agrandir")
        window.click("Réduire")
        see_the_end(window)
        assert "pressed" in toggle(window, "Suivre").states, "the logs do not follow any more"

    with window.step("Close a shell that runs, then end the other one"):
        shell(window, "box", "main")
        shell(window, "levels", "side")
        window.click("Fermer levels · side", role="push button")
        window.wait_for("the tab stays", lambda: tab(window, "levels", "side") is None)
        shell(window, "box", "main")
        say(window, "exit 3")
        window.see("Le programme s'est terminé avec le code 3.", "Rouvrir…")
        window.click(re.compile(r"^Fermer( Entrée)?$"), role="push button")
        window.gone("Shells ouverts")


def ask_debug(window, *facts):
    """The popup of a debug container for `box`, which says `facts`."""
    window.open_object("Pods", "box")
    window.click("Shell", role="push button", whole=False)
    window.click("Conteneur de debug…", role="push button", whole=False)
    window.popup(PROTECTED, *facts)


def play_debug(window, cluster):
    adds = "Ajouter un conteneur de debug à côté de main"

    with window.step("Ask for a debug container, with a wrong image, and give it up"):
        ask_debug(window, adds, "SYS_PTRACE")
        button = "Ajouter et ouvrir"
        window.wait_for("the Pod is not read", lambda: is_on(window.find(button, role="push button")))
        window.fill("Image", "busy box", role="entry")
        window.see("Ce n'est pas un nom d'image.")
        assert not is_on(window.find(button, role="push button")), "a wrong image can be added"
        window.press("Annuler")
        window.closed(PROTECTED)
        assert not debuggers(cluster), "a container was added"

    with window.step("Add a debug container: it sees the processes of the Pod, and leaves with its shell"):
        ask_debug(window, adds)
        window.wait_for("the Pod is not read", lambda: is_on(window.find("Ajouter et ouvrir", role="push button")))
        window.fill("Image", BUSYBOX, role="entry")
        confirm(window, "Ajouter et ouvrir")
        window.wait_for("no tab for it", lambda: tab(window, "box", "main · debug"), 60)
        window.see("/ #", timeout=60)
        say(window, "ps | grep 'htt[p]d'")
        window.see("httpd -f -p 8080")
        states = debuggers(cluster)
        assert len(states) == 1 and "running" in states[0], f"not one container that runs: {states}"
        # Asked again, the app offers the one that is there.
        ask_debug(window, "tourne déjà dans ce Pod : rien n'est ajouté.")
        window.press("Annuler")
        window.closed(PROTECTED)
        window.click(tab(window, "box", "main · debug"))
        say(window, "exit")
        window.see("Le shell est fermé.")
        cluster.wait("the container goes on without its shell", lambda: [
            list(state) for state in debuggers(cluster)] == [["terminated"]])
        window.click(re.compile(r"^Fermer( Entrée)?$"), role="push button")
        window.gone("Shells ouverts")


# --- the files --------------------------------------------------------------------------------


def open_path(window, path):
    """Types a path in the Files tab."""
    aside()
    window.click("Taper un chemin", role="push button")
    window.wait_for("no field for the path", lambda: window.find("Taper un chemin", role="entry"))
    window.key("ctrl+a")
    window.type(path)
    window.key("Return")


def open_files(window, path):
    """The files of `box`, in the folder `path`."""
    window.open_object("Pods", "box", "Fichiers")
    window.row("etc")
    open_path(window, path)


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
        window.open_object("Pods", "box", "Logs")
        window.key("Right")
        window.see("Kubetaro lance stat dans le conteneur")
        assert window.find("Fichiers de main") is None, "the files are read already"
        window.key("f")
        window.row("etc")

    with window.step("Go through the folders of a container"):
        window.open_object("Pods", "box", "Fichiers")
        window.click(window.row("work"))
        told = window.row("notes.txt").words()
        for wanted in ("6 o", "root:root", "rw-r--r--"):
            assert wanted in told, f"no {wanted!r} in {told!r}"
        # The target of the link is beside its name.
        window.see("→ notes.txt", "3 éléments")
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
        window.see("Rien à cet endroit, ou le compte du conteneur ne le voit pas.")
        open_path(window, "/work/notes.txt")
        window.see("Ce chemin est un fichier, pas un dossier.")
        open_path(window, "/work")
        window.row("notes.txt")

    with window.step("Download a file twice: the first copy is not replaced"):
        open_files(window, "/work")
        first, second = DOWNLOADS / "notes.txt", DOWNLOADS / "notes-1.txt"
        assert not first.exists() and not second.exists(), "a copy is there already"
        window.click("Télécharger notes.txt", role="push button")
        window.see("notes.txt est dans")
        assert first.read_text() == "first\n", "the copy is not the file"
        assert first.stat().st_mode & 0o777 == 0o600, "the copy can be read by others"
        inside(cluster, "box", "sh", "-c", "echo second > /work/notes.txt")
        try:
            window.click("Relire le dossier", role="push button")
            window.wait_for("the new size is not read", lambda: "7 o" in window.row("notes.txt").words())
            window.click("Télécharger notes.txt", role="push button")
            window.wait_for("no second copy", second.exists)
            window.wait_for("the second copy is not whole", lambda: second.read_text() == "second\n")
            assert first.read_text() == "first\n", "the first copy was replaced"
        finally:
            inside(cluster, "box", "sh", "-c", "echo first > /work/notes.txt")

    with window.step("Download a folder"):
        open_files(window, "/work/deep")
        window.row("a name")
        window.click("Télécharger le dossier", role="push button")
        window.see("1 fichier de deep dans")
        assert (DOWNLOADS / "deep" / "a name").read_text() == "it has a space\n", "the copy is not the folder"

    with window.step("Send a file in a container, then another one with the same name"):
        sent = pathlib.Path.home() / "sent.txt"
        sent.write_text("one from the window\n")
        with system_panel(sent):
            open_files(window, "/work")
            window.row("notes.txt")
            window.click("Envoyer un fichier…", role="push button")
            window.popup(PROTECTED, "Envoyer un fichier dans le conteneur main", "/work/sent.txt",
                         "Rien ne porte ce nom : le fichier sera créé.")
            window.key("Escape")
            window.closed(PROTECTED)
            assert "sent.txt" not in inside(cluster, "box", "ls", "/work"), "it was sent"
            aside()
            window.click("Envoyer un fichier…", role="push button")
            confirm(window, "Envoyer")
            window.see("sent.txt est écrit dans main.")
            window.row("sent.txt")
            assert inside(cluster, "box", "cat", "/work/sent.txt") == "one from the window", "not this file"
            sent.write_text("another one\n")
            window.click("Envoyer un fichier…", role="push button")
            window.popup(PROTECTED, "Un fichier porte ce nom : il sera remplacé, et l'ancien sera perdu.")
            confirm(window, "Envoyer")
            cluster.wait("the file is not replaced", lambda: inside(
                cluster, "box", "cat", "/work/sent.txt") == "another one")


# --- what it uses -----------------------------------------------------------------------------


def gauge(window, name):
    """The chart `name` of the usage: what is used now, then what is asked for and the limit."""
    says = re.compile(rf"^{name} : Utilisé : \d.*, {ASKED[name]}")
    return window.wait_for(f"no chart {says.pattern!r}", lambda: window.find(says), 100)


def cells_of_box(window):
    """What the row of `box` says, the tooltips too."""
    return [said for node in window.row("box").all() for said in (node.name, node.tip)]


def is_measured(said):
    """These cells have the CPU and the memory: what is used, what is asked for, and the limit."""
    return all(any(re.search(rf"^Utilisé : \d.*, {asked}$", one) for one in said) for asked in ASKED.values())


def play_usage(window, cluster):
    with window.step("Read what each Pod uses in the list"):
        show_list(window, "Pods")
        window.wait_for(lambda: f"the row of box says {cells_of_box(window)}",
                        lambda: is_measured(cells_of_box(window)), 100)

    with window.step("Look at what the Pods of a Deployment use together"):
        window.open_object("Deployments", "talk")
        window.see("Somme de 2 Pods mesurés", timeout=100)
        gauge(window, "CPU")
        gauge(window, "Mémoire")

    with window.step("Look at the curves of a Pod, then at their numbers"):
        window.open_object("Pods", "box")
        window.see("Consommation")
        cpu, memory = gauge(window, "CPU"), gauge(window, "Mémoire")
        assert cpu.box[2] > 200 and memory.box[2] > 200, f"no room for the curves: {cpu.box}, {memory.box}"
        window.see("de la limite")
        window.shot("the usage of a Pod")
        window.key("t")
        window.see("Fermer le tableau", "Heure", "Limite", "100m", "Demandé", "16 Mi")
        assert window.find(re.compile(r"^CPU : Utilisé")) is None, "the curves stay under the table"
        window.key("t")
        gauge(window, "CPU")


# --- the app once more ------------------------------------------------------------------------


def play_again(window, cluster):
    """What the app only does when it starts: its first reading of metrics-server, which a cut of the network
    keeps alone, and the folder of the downloads, which has another name on a desktop in French."""
    folder = pathlib.Path(tempfile.mkdtemp(prefix="kd-win-pods-"))
    own = folder / "Téléchargements"
    own.mkdir()
    try:
        with app_behind_relay(window, cluster, "pods-again",
                              "Open the app again, for somebody whose downloads go to another folder",
                              more={"XDG_DOWNLOAD_DIR": str(own)}) as (again, relay):
            first_seconds(again, relay)
            other_folder(again, own, relay)
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def first_seconds(again, relay):
    with again.step("Read what a Pod asks for and its limits in the first seconds of the app"):
        # metrics-server is read every 30 s, and what the first reading gets wrong stays until the next one.
        # Without a network there is none: the pages keep the numbers of the first for five turns.
        again.wait_for("nothing says what is used",
                       lambda: any(node.tip.startswith("Utilisé : ") for node in again.nodes()), 60)
        again.see(re.compile(r"\b1 Node, \d+ Pods\b"), timeout=60)
        relay.cut()
        again.go("Pods")

        def look():
            said = cells_of_box(again)
            assert not any("sans limite" in one for one in said), said
            return is_measured(said)
        again.wait_for(lambda: f"the row of box says {cells_of_box(again)}", look)
        again.shot("the usage in the first seconds")
        again.open_object("Pods", "box")
        gauge(again, "CPU")
        gauge(again, "Mémoire")
        assert "sans limite" not in again.said(), "a limit is missing on the page of the Pod"
        again.key("t")
        again.see("Fermer le tableau")
        # A line for each reading, by its time.
        readings = [node.name for node in again.nodes()
                    if node.role == "row header" and re.fullmatch(r"\d\d:\d\d:\d\d", node.name)]
        assert len(readings) == 1, f"not one reading, this proves nothing: {readings}"
        again.key("t")


def other_folder(again, own, relay):
    with again.step("Download a log, a file and a folder: they go to the folder of this user"):
        connected_again(again, relay)
        usual = set(DOWNLOADS.rglob("*"))
        again.open_object("Pods", "again", "Logs")
        again.see("this is run")
        again.click("Télécharger les lignes (.log)", role="push button")
        again.see(f"Enregistré dans {own}/again-main-")
        logs = list(own.glob("again-main-*.log"))
        assert len(logs) == 1 and "this is run" in logs[0].read_text(), f"not the log: {logs}"
        open_files(again, "/work")
        again.click("Télécharger notes.txt", role="push button")
        again.see("notes.txt est dans")
        assert (own / "notes.txt").read_text() == "first\n", "the copy is not the file"
        open_path(again, "/work/deep")
        again.row("a name")
        again.click("Télécharger le dossier", role="push button")
        again.see("1 fichier de deep dans")
        assert (own / "deep" / "a name").read_text() == "it has a space\n", "the copy is not the folder"
        assert set(DOWNLOADS.rglob("*")) == usual, "something went to ~/Downloads"


# --- the ports --------------------------------------------------------------------------------


def ask_service(window):
    """The popup of a forward of the Service, from its page."""
    window.open_object("Services", "talk")
    window.click("Rediriger le port 80…", role="push button")
    window.popup(FORWARD, "Rediriger un port de cet ordinateur vers Service talk.")
    window.fill("Port local", str(LOCAL), role="entry")
    window.see(f"http://127.0.0.1:{LOCAL}")


def service_forward(window, cluster):
    """The forward of the Service: the one that runs, or a new one."""
    if answer(LOCAL) is None:
        ask_service(window)
        window.press("Démarrer")
        window.wait_for(f"nothing answers on {LOCAL}", lambda: answer(LOCAL) in talking(cluster), 30)


def holds(window, field, value):
    """A field of the popup is filled already."""
    def look():
        node = window.find(field, role="entry")
        return node is not None and node.value == value
    window.wait_for(f"{field!r} does not hold {value!r}", look)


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
        ask_service(window)
        window.press("Annuler")
        window.closed(FORWARD)
        assert answer(LOCAL) is None, "it answers, and nothing was asked"
        service_forward(window, cluster)
        window.see(f"127.0.0.1:{LOCAL}")
        window.wait_for("it cannot be stopped from here", lambda: window.find(
            "Arrêter la redirection du port 80", role="push button"))

    with window.step("Reach a Pod with ⇧F, then stop it from its page"):
        window.open_object("Pods", "box")
        window.key("shift+f")
        window.popup(FORWARD, "Rediriger un port de cet ordinateur vers Pod box.")
        holds(window, "Port distant", "8080")
        window.fill("Port local", str(LOCAL_POD), role="entry")
        window.press("Démarrer")
        window.wait_for(f"nothing answers on {LOCAL_POD}", lambda: answer(LOCAL_POD, "/notes.txt") == "first", 30)
        window.click("Arrêter la redirection du port 8080", role="push button")
        window.wait_for("it still answers", lambda: answer(LOCAL_POD, "/notes.txt") is None)

    with window.step("See the forwards on their page, and copy the address"):
        service_forward(window, cluster)
        window.go("Redirections de port")
        window.click(f"Active : {SERVICE}", role="push button")
        window.click("Copier l'URL", role="push button")
        window.wait_for("the address is not copied", lambda: clipboard() == f"http://127.0.0.1:{LOCAL}")
        window.shot("the forwards")

    with window.step("The Pods of the Service are replaced: the same address answers again"):
        service_forward(window, cluster)
        window.go("Redirections de port")
        before = talking(cluster)
        kubectl(cluster, "delete", "pod", *before)
        window.wait_for("no new Pod answers", lambda: answer(LOCAL) in set(talking(cluster)) - set(before), 90)
        window.wait_for("its line does not say so", lambda: window.find(f"Active : {SERVICE}"))

    with window.step("Stop a forward, take it off the page, and find it in the last ones"):
        service_forward(window, cluster)
        aside()
        window.go("Redirections de port")
        window.click(beside(window, f"Active : {SERVICE}", "Arrêter"))
        window.wait_for("it still answers", lambda: answer(LOCAL) is None)
        aside()
        window.click(beside(window, f"Stopped : {SERVICE}", "Retirer"))
        window.see("Utilisées récemment")
        window.wait_for("its line stays", lambda: window.find(f"Stopped : {SERVICE}") is None)
        window.click(f"Démarrer… Service {NS}/talk → 80", role="push button")
        window.popup(FORWARD, "Rediriger un port de cet ordinateur vers Service talk.")
        holds(window, "Port local", str(LOCAL))
        window.press("Annuler")
        window.closed(FORWARD)

    # Last: the API server may go on with a rule for a moment after it is gone.
    with window.step("A rule of the cluster refuses a forward: said as such, and not as a missing right"):
        try:
            cluster.apply(RULE)
            cluster.wait("the rule is not there yet", lambda: "deleted" not in kubectl(
                cluster, "delete", "service", "talk", "--dry-run=server", check=False))
            window.open_object("Pods", "box")
            window.key("shift+f")
            window.popup(FORWARD, "Rediriger un port de cet ordinateur vers Pod box.")
            holds(window, "Port distant", "8080")
            window.fill("Port local", str(LOCAL_POD), role="entry")
            window.press("Démarrer")
            window.closed(FORWARD)
            window.go("Redirections de port")
            # A line that failed says why once it is unfolded.
            window.click(f"Failed : {POD}", role="push button", timeout=40)
            window.see("Une règle du cluster refuse cette redirection de port", "Sortie de kubectl", WHY_NOT)
            assert "vous n'avez pas le droit" not in window.said(), "it is said as a missing right"
            window.shot("a forward that a rule refuses")
            window.click(beside(window, f"Failed : {POD}", "Retirer"))
            window.wait_for("its line stays", lambda: window.find(f"Failed : {POD}") is None)
        finally:
            for kind in ("validatingadmissionpolicybinding", "validatingadmissionpolicy"):
                cluster.kubectl("delete", kind, NS, "--ignore-not-found")


def play(window, cluster):
    with window.step("Prepare the Pods"):
        cluster.apply(OBJECTS, NS)
        kubectl(cluster, "wait", "--for=condition=Ready", "pod/box", "pod/levels", "pod/wide", "--timeout=150s")
        cluster.ready("deployment", "talk", NS)
        cluster.wait("again does not come back", lambda: (runs(cluster, "again") or 0) > 1)

    with window.step("A Pod that its Node turned away takes no place there, and its title says one failure"):
        turned_away(cluster)
        items = json.loads(cluster.kubectl("get", "pods", "-A", "-o", "json"))["items"]
        there = [pod for pod in items if pod["spec"].get("nodeName") == NODE
                 and pod["status"].get("phase") not in ("Succeeded", "Failed")]
        places = int(cluster.get("node", NODE)["status"]["allocatable"]["pods"]) - len(there)
        window.go("Vue d'ensemble")
        window.see(f"Pods {places} libres", "too-big est en échec : OutOfcpu", timeout=60)
        window.shot("the places left with a Pod that has ended")

    # Once: the namespace holds for every list. Its own step: a Pod that is late does not take it away.
    with window.step("Show the Pods of one namespace"):
        show_list(window, "Pods")

    play_logs(window, cluster)
    play_shells(window, cluster)
    play_debug(window, cluster)
    play_files(window, cluster)
    play_usage(window, cluster)
    play_again(window, cluster)
    # Last: the Pods of the Deployment are replaced there, and metrics-server forgets them.
    play_forwards(window, cluster)
