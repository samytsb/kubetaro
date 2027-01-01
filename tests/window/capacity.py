"""What the workloads take of the cluster, and why one of them does not grow: the CPU and the memory
in the lists and over a week, "Dimensionnement", how full the volumes are, "Pourquoi" of a scale-up.

Rules M1 to M25, A1 to A5 and A8 of docs/behaviour.md. The Prometheus of tests/kind/tools/prometheus.yaml
holds an invented week for three names only: the Deployments `tight` and `roomy` of `kd-it-usage`, and
the claim `data` of `kd-it-volumes`. So this scenario makes these two namespaces beside its own.
"""

import json
import os
import pathlib
import re
import subprocess
import time

from cluster import BUSYBOX
from second import app_behind_relay
from window import clipboard, says

NS = "kd-win-capacity"
QUOTA = "kd-win-capacity-quota"
MANY = "kd-win-capacity-many"
USAGE = "kd-it-usage"
VOLUMES = "kd-it-volumes"
NODE = "kd-it-control-plane"
PROMETHEUS = "kd-it-monitoring/prometheus:9090"
PREFERENCES = pathlib.Path(os.environ["XDG_CONFIG_HOME"], "kubetaro", "preferences.toml")
FILTER = re.compile(r"^Filtrer")
PROTECTED = "Action protégée sur kind-kd-it"

# --- the pages (keda.py, network.py and upgrade.py use these too) -------------------------------


def find_row(window, page, name):
    """The row of `name` in the list `page`, in any namespace. The list is filtered: it only draws
    the rows that are in sight."""
    window.go(page)
    picked = window.find(re.compile(r"^Retirer le filtre Namespace "), role="push button")
    if picked:
        window.click(picked)
    window.fill(FILTER, name, role="entry")
    return window.row(name)


def open_object(window, page, name, tab=None):
    """Opens `name` from the list `page`, then one of its tabs."""
    window.click(find_row(window, page, name))
    window.wait_for(f"the detail of {name!r} is not open", lambda: window.object() == name)
    if tab:
        window.tab(tab)


def why(window, page, name, sentence, timeout=90):
    """Opens "Pourquoi" of an object and waits for its answer: `sentence` is the pattern of the whole
    title. The page reads again every 30 s while something blocks (A8)."""
    open_object(window, page, name, "Pourquoi")
    return answer(window, sentence, timeout)


def answer(window, sentence, timeout=90):
    return window.wait_for(f"no title {sentence!r}",
                           lambda: window.find(re.compile(rf"^{sentence}$"), role="heading"), timeout)


def line(window, start):
    """The line of a page that starts with `start`, or None."""
    return next((node for node in window.nodes()
                 if node.role == "list item" and node.shown() and node.words().startswith(start)), None)


def read_at(window):
    """The time of the answer on the page: "lu à 06:14", "Lu à 06:14", or "7 jours, lus à 06:14"."""
    found = window.wait_for("the page does not say when it was read",
                            lambda: re.search(r"\b[lL]us? à (\d\d:\d\d)", window.said()))
    return found[1]


def another_minute():
    """The time of one more reading (30 s), and the clock is in another minute: an answer that was read
    again has another time."""
    time.sleep(max(35, 61 - time.localtime().tm_sec))


def cell(window, name, pattern, timeout=20):
    """The cell of the row `name` whose words or tooltip match `pattern`."""
    wanted = re.compile(pattern)
    return window.wait_for(
        f"no cell {pattern!r} in the row {name!r}",
        lambda: next((node for node in window.row(name).all() if node.role == "table cell"
                      and (wanted.search(node.tip) or wanted.search(node.words()))), None),
        timeout,
    )


def tab_named(window, name, timeout=20):
    """A tab with its count, as "À relever 1"."""
    return window.wait_for(f"no tab {name!r}", lambda: window.find(name, role="page tab"), timeout)


# --- the objects --------------------------------------------------------------------------------


def deployment(name, resources="{}", replicas=1, command="sleep 86400"):
    return f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: {name}}}
spec:
  replicas: {replicas}
  selector: {{matchLabels: {{app: {name}}}}}
  template:
    metadata: {{labels: {{app: {name}}}}}
    spec:
      terminationGracePeriodSeconds: 0
      containers:
        - name: {name}
          image: {BUSYBOX}
          command: [sh, -c, "{command}"]
          resources: {resources}
---"""


HALF = "{type: Resource, resource: {name: cpu, target: {type: Utilization, averageUtilization: 50}}}"
NOBODY = ("{type: External, external: {metric: {name: orders_waiting}, "
          "target: {type: AverageValue, averageValue: '5'}}}")


def autoscaler(name, maximum=5, metric=HALF):
    return f"""
apiVersion: autoscaling/v2
kind: HorizontalPodAutoscaler
metadata: {{name: {name}}}
spec:
  minReplicas: 1
  maxReplicas: {maximum}
  scaleTargetRef: {{apiVersion: apps/v1, kind: Deployment, name: {name}}}
  metrics: [{metric}]
---"""


SMALL = "{requests: {cpu: 20m}, limits: {cpu: 100m}}"
LOOP = "while :; do :; done"

GROWTH = "".join([
    # Its loop takes the 100 thousandths of a core of its limit: five times what it asks for.
    deployment("busy", SMALL, command=LOOP), autoscaler("busy", maximum=2),
    deployment("queue", SMALL), autoscaler("queue", metric=NOBODY),
    deployment("silent"), autoscaler("silent"),
    deployment("asleep", SMALL, replicas=0), autoscaler("asleep"),
    autoscaler("orphan"),
    deployment("calm", SMALL), autoscaler("calm"),
    deployment("huge", "{requests: {cpu: '1000'}}", replicas=2),
    f"""
apiVersion: v1
kind: Pod
metadata: {{name: load}}
spec:
  terminationGracePeriodSeconds: 0
  containers:
    - name: main
      image: {BUSYBOX}
      command: [sh, -c, "{LOOP}"]
      resources: {{requests: {{cpu: 50m, memory: 16Mi}}, limits: {{cpu: 100m, memory: 64Mi}}}}
""",
])

# No scheduler takes it: it never has a Node.
NOWHERE = f"""
apiVersion: v1
kind: Pod
metadata: {{name: nowhere}}
spec:
  schedulerName: nobody
  containers: [{{name: main, image: "{BUSYBOX}"}}]
"""

REFUSED = """
apiVersion: v1
kind: ResourceQuota
metadata: {name: team}
spec: {hard: {pods: "1", requests.cpu: "1"}}
"""

WEEK = "".join([
    deployment("tight", "{requests: {cpu: 100m, memory: 64Mi}, limits: {memory: 512Mi}}"),
    deployment("roomy", "{requests: {cpu: 500m, memory: 512Mi}}"),
    deployment("unseen", "{requests: {cpu: 10m, memory: 16Mi}}"),
])


def claim(name, more=""):
    return f"""
apiVersion: v1
kind: PersistentVolumeClaim
metadata: {{name: {name}}}
spec:
  accessModes: [ReadWriteOnce]
  resources: {{requests: {{storage: 64Mi}}}}{more}
---"""


# The kubelet does not measure the volumes that kind gives by default (folders of the node): `data` is
# on a small disk in memory, as in crates/shell/tests/kind/kind_volumes.rs. `a-folder` comes before it by
# its name: the sort by how full they are has something to move.
DISK = "mkdir -p /var/kd-it-disk && mount -t tmpfs -o size=64m tmpfs /var/kd-it-disk"
CLAIMS = "".join([
    f"""
apiVersion: v1
kind: PersistentVolume
metadata: {{name: kd-it-disk}}
spec:
  capacity: {{storage: 64Mi}}
  accessModes: [ReadWriteOnce]
  persistentVolumeReclaimPolicy: Retain
  storageClassName: kd-it-local
  local: {{path: /var/kd-it-disk}}
  nodeAffinity:
    required:
      nodeSelectorTerms:
        - matchExpressions: [{{key: kubernetes.io/hostname, operator: In, values: [{NODE}]}}]
---""",
    claim("data", "\n  storageClassName: kd-it-local\n  volumeName: kd-it-disk"),
    claim("a-folder"),
    claim("waiting"),
    f"""
apiVersion: v1
kind: Pod
metadata: {{name: writer}}
spec:
  terminationGracePeriodSeconds: 0
  containers:
    - name: main
      image: {BUSYBOX}
      command: [sh, -c, "head -c 62914560 /dev/zero > /data/full; sleep 86400"]
      volumeMounts:
        - {{name: data, mountPath: /data}}
        - {{name: folder, mountPath: /folder}}
  volumes:
    - {{name: data, persistentVolumeClaim: {{claimName: data}}}}
    - {{name: folder, persistentVolumeClaim: {{claimName: a-folder}}}}
""",
])

# What an account needs to follow a scale-up, but for the ConfigMaps: the cluster-autoscaler writes in
# one of them what it does. The name of the account is the one of its role.
READER = "kd-win-capacity-reader"
ACCOUNT = f"""
apiVersion: v1
kind: ServiceAccount
metadata: {{name: {READER}, namespace: {NS}}}
---
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRole
metadata: {{name: {READER}}}
rules:
  - {{apiGroups: [""], resources: [pods, nodes, namespaces, events, services], verbs: [get, list, watch]}}
  # The way to the Prometheus (M8).
  - {{apiGroups: [""], resources: [services/proxy], verbs: [get]}}
  - {{apiGroups: [apps, autoscaling], resources: ["*"], verbs: [get, list, watch]}}
---
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRoleBinding
metadata: {{name: {READER}}}
roleRef: {{apiGroup: rbac.authorization.k8s.io, kind: ClusterRole, name: {READER}}}
subjects: [{{kind: ServiceAccount, name: {READER}, namespace: {NS}}}]
"""

# Paused before its first Pod: its controller makes no ReplicaSet, and says nothing.
NEVER, STILL = (deployment(name, replicas=2).replace("spec:", "spec:\n  paused: true", 1)
                for name in ("never-started", "still"))
# The mark of a Deployment that had a ReplicaSet: the pause alone does not explain this one, and the app
# reads the ReplicaSets of its namespace.
STILL = STILL.replace("{name: still}", "{name: still, annotations: {deployment.kubernetes.io/revision: '1'}}")
# The first of its two Pods waits for a Node, and the second one for the first.
TALL = deployment("tall", "{requests: {cpu: '1000'}}", replicas=2).replace("kind: Deployment", "kind: StatefulSet")


def replica_set(name):
    """A ReplicaSet of nobody, without a Pod."""
    labels = {"app": name}
    main = {"name": "main", "image": BUSYBOX}
    return {
        "apiVersion": "apps/v1",
        "kind": "ReplicaSet",
        "metadata": {"name": name},
        "spec": {
            "replicas": 0,
            "selector": {"matchLabels": labels},
            "template": {"metadata": {"labels": labels}, "spec": {"containers": [main]}},
        },
    }


def event(about, number):
    """An Event that says nothing of a scale-up, about the object `about`."""
    name, now = about["metadata"]["name"], time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    return {
        "apiVersion": "v1",
        "kind": "Event",
        "metadata": {"name": f"{name}.{number}"},
        "involvedObject": {"apiVersion": about["apiVersion"], "kind": about["kind"], "name": name,
                           "namespace": MANY, "uid": about["metadata"]["uid"]},
        "type": "Normal",
        "reason": "Counted",
        "message": "one more",
        "firstTimestamp": now,
        "lastTimestamp": now,
    }


def create(cluster, items):
    """Creates many objects of `MANY` at once: `apply` would first ask for each of them."""
    cluster.kubectl("-n", MANY, "create", "-f", "-",
                    text=json.dumps({"apiVersion": "v1", "kind": "List", "items": items}))


# --- what the steps ask more than once -----------------------------------------------------------


def kept():
    """What the app wrote of the choices of its user."""
    return PREFERENCES.read_text() if PREFERENCES.exists() else ""


def measured(cluster):
    """The Prometheus has the measure of the real volume at the last whole minute: the app asks for
    that one, then not again for 5 minutes."""
    minute = int(time.time()) // 60 * 60
    return '"persistentvolumeclaim":"data"' in cluster.kubectl(
        "get", "--raw", "/api/v1/namespaces/kd-it-monitoring/services/prometheus:9090/proxy/api/v1/"
        f"query?query=kubelet_volume_stats_available_bytes&time={minute}", check=False)


def requests(cluster):
    """What `tight` asks for in the cluster."""
    found = cluster.get("deployment", "tight", USAGE)
    return found["spec"]["template"]["spec"]["containers"][0]["resources"]


def sizing(window):
    """"Dimensionnement", narrowed to the namespace of the invented week: the Prometheus measures the
    Pods of the tools too. Every line is folded."""
    window.go("Dimensionnement")
    if not window.find(f"Namespace {USAGE}", role="combo box"):
        window.click(re.compile(r"^Namespace "), role="combo box")
        window.type(USAGE)
        window.click(re.compile(rf"^{USAGE}(\W|$)"), role="list item")
        window.key("Escape")
        window.wait_for("the namespace is not picked",
                        lambda: window.find(f"Namespace {USAGE}", role="combo box"))
    window.see("7 jours, lus à", timeout=90)
    window.key("2", "1")


def pick_prometheus(window):
    """From "Dimensionnement", the Prometheus that the app finds by itself."""
    window.go("Dimensionnement")
    window.click("Choisir le Prometheus…", role="push button")
    window.click(PROMETHEUS, role="radio button")
    window.wait_for("the choice is not checked", lambda: "checked" in window.find(
        PROMETHEUS, role="radio button").states)
    window.click("Utiliser", role="push button")
    window.gone("Il faut le Prometheus du cluster")


def unfold(window, name):
    window.click(window.wait_for(f"no line {name!r}", lambda: line(window, name)))
    window.see("Copier le YAML")


def draft(window):
    """What the editor of the YAML holds."""
    return next((node.value for node in window.nodes() if node.name == "YAML" and node.value), "")


def propose(window):
    """From the line of `tight` to the popup that asks before the proposed values are written. The step
    before may have left this popup, or the editor under it, which holds a draft."""
    window.clear()
    sizing(window)
    unfold(window, "tight")
    window.click("Éditer…", role="push button")
    window.wait_for("the editor does not hold the proposed values",
                    lambda: "384Mi" in draft(window) and "200m" in draft(window), 60)
    window.click("Vérifier…", role="push button")
    window.popup(PROTECTED, "Modifier Deployment tight", timeout=60)


def play(window, cluster):
    with window.step("make workloads that do not grow, volumes, and the names of the invented week"):
        for namespace in (NS, QUOTA, USAGE, VOLUMES):
            cluster.kubectl("create", "namespace", namespace)
        cluster.apply(GROWTH, NS)
        # The quota counts before the first Pod comes.
        cluster.apply(REFUSED, QUOTA)
        cluster.wait("the quota counts nothing yet", lambda: "used" in
                     cluster.get("resourcequota", "team", QUOTA).get("status", {}))
        cluster.apply(deployment("api", "{requests: {cpu: 10m}}", replicas=3), QUOTA)
        cluster.apply(WEEK, USAGE)
        subprocess.run(["docker", "exec", NODE, "sh", "-c", DISK], check=True, capture_output=True, timeout=60)
        cluster.apply(CLAIMS, VOLUMES)
        for name in ("tight", "roomy", "unseen"):
            cluster.ready("deployment", name, USAGE)

    usage(window, cluster)
    setting(window, cluster)
    right_sizing(window, cluster)
    week(window)
    volumes(window)
    growth(window, cluster)
    paused(window, cluster)
    in_part(window, cluster)
    unread(window, cluster)

    with window.step("turn the Prometheus off again"):
        window.go("Dimensionnement")
        window.click("Prometheus", role="push button")
        window.popup("Historique Prometheus")
        window.click("Désactiver", role="push button")
        window.see("Il faut le Prometheus du cluster")
        window.wait_for("the choice is still written", lambda: PROMETHEUS not in kept())


def asks_for(cluster, request, limit):
    """Another CPU for `load`, without a new Pod."""
    resources = {"requests": {"cpu": request}, "limits": {"cpu": limit}}
    cluster.kubectl("-n", NS, "patch", "pod", "load", "--subresource", "resize", "--patch",
                    json.dumps({"spec": {"containers": [{"name": "main", "resources": resources}]}}))


def dot(window, line):
    """The colour of the dot that a line starts with: "red", "amber", or "" for another one. The tree has
    none. It is the strongest colour there: the edge of the dot and its halo are paler."""
    x, y, _, _ = line.box
    colours = [[int(colour[at:at + 2], 16) for at in (1, 3, 5)] for colour in window.colours(x + 2, y + 11, 9, 9)]
    red, green, _ = max(colours, key=lambda colour: max(colour) - min(colour))
    return "red" if red > 2 * green else "amber" if red > 1.2 * green else ""


def waits(window, reason, tone):
    """The new size waits for this reason, and the dot of its line has this colour."""
    line = re.compile(rf"^PodResizePending oui {reason}\b")
    # The click brings the line in sight.
    window.click(line, timeout=90)
    window.wait_for(f"the dot of {reason} is not {tone}",
                    lambda: (there := window.find(line)) and dot(window, there) == tone)
    window.shot(f"a new size that is {reason}")


def usage(window, cluster):
    """M1 to M5: what metrics-server gives, before anybody picks a Prometheus."""
    with window.step("read the CPU and the memory of a busy Pod in the list"):
        find_row(window, "Pods", "load")
        # 100m is its limit: the measure turns around it.
        cell(window, "load", r"^Utilisé : ([5-9]\d|1[0-4]\d)m, Demandé : 50m, Limite : 100m$", timeout=150)
        cell(window, "load", r"^Utilisé : \d+ Mi, Demandé : 16 Mi, Limite : 64 Mi$")
        said = cluster.kubectl("-n", NS, "top", "pod", "load", "--no-headers").split()
        assert int(said[1].removesuffix("m")) >= 50, said

    with window.step("read the curves of that Pod, then their table"):
        open_object(window, "Pods", "load")
        window.see("Consommation", "% de la limite")
        window.wait_for("no curve of the CPU", lambda: window.find(
            re.compile(r"^CPU : Utilisé : \d+m, Demandé : 50m, Limite : 100m\. Le plus haut : \d+m à ")))
        assert not window.find("7 j", role="radio button"), "a period, and nothing keeps the past"
        window.key("t")
        window.wait_for("the table is not open", lambda: window.find("Fermer le tableau", whole=False))
        # Its first two lines are the limit and the request, then the readings.
        table = [row[-2:] for row in window.rows()]
        assert ["100m", "64 Mi"] in table and ["50m", "16 Mi"] in table, table
        assert len(table) > 2, table
        window.key("t")
        window.wait_for("the table stays", lambda: window.find("En tableau", whole=False))

    with window.step("until its Node applies a new size, a Pod is measured against the limit it runs with (M1)"):
        offered = cluster.get("node", NODE)["status"]["allocatable"]["cpu"]
        open_object(window, "Pods", "load", "Vue d'ensemble")
        try:
            asks_for(cluster, offered, offered)
            window.wait_for("the new size does not wait", lambda: window.find(
                re.compile(r"^PodResizePending oui Deferred\b")), timeout=90)
            # What it asks for is the new size. It is still at its limit, the one of before.
            window.wait_for("the curve does not have both", lambda: window.find(
                re.compile(r"^CPU : Utilisé : \d+m, Demandé : (?!50m,).+?, Limite : 100m\. ")))
            window.see(re.compile(r"\b([5-9]\d|1[0-4]\d) % de la limite"))
            window.shot("a new size that waits, and the limit in place")
        finally:
            asks_for(cluster, "50m", "100m")
        window.gone("PodResizePending", timeout=120)
        # At once: the next reading of metrics-server puts it right, and comes 30 s later at the most.
        window.wait_for("the curve keeps the size that was taken back", lambda: window.find(
            re.compile(r"^CPU : Utilisé : \d+m, Demandé : 50m, Limite : 100m\. ")), timeout=10)

    with window.step("a new size that its Node puts off is in amber, one that never fits in red"):
        # All the CPU that the Node offers fits an empty Node: its other Pods are what is in the way.
        offered = cluster.get("node", NODE)["status"]["allocatable"]["cpu"]
        open_object(window, "Pods", "load", "Vue d'ensemble")
        try:
            asks_for(cluster, offered, offered)
            waits(window, "Deferred", "amber")
        finally:
            asks_for(cluster, "50m", "100m")
        # The API server refuses a size over the whole Node before a kubelet reads it: what a kubelet says
        # of one is written by hand, in a Pod that none has, so that it stays.
        try:
            cluster.apply(NOWHERE, NS)
            cluster.kubectl("-n", NS, "patch", "pod", "nowhere", "--subresource=status", "--type=merge", "-p",
                            json.dumps({"status": {"conditions": [{
                                "type": "PodResizePending", "status": "True", "reason": "Infeasible",
                                "lastTransitionTime": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                                "message": "Node didn't have enough capacity: cpu, requested: 1000000, capacity: 4000",
                            }]}}))
            open_object(window, "Pods", "nowhere", "Vue d'ensemble")
            waits(window, "Infeasible", "red")
        finally:
            cluster.kubectl("-n", NS, "delete", "pod", "nowhere", "--ignore-not-found")

    with window.step("read what the Node uses of what it offers"):
        offered = cluster.get("node", NODE)["status"]["allocatable"]["cpu"]
        find_row(window, "Nodes", NODE)
        cell(window, NODE, rf"^Utilisé : .+, Demandé : .+, Allouable : {offered} cœurs?$", timeout=60)
        cell(window, NODE, r"^Utilisé : .+ [MGT]i, Demandé : .+ [MGT]i, Allouable : .+ [MGT]i$")
        open_object(window, "Nodes", NODE)
        window.see("Consommation", "% de l'allouable")
        window.wait_for("no curve of the memory", lambda: window.find(
            re.compile(r"^Mémoire : Utilisé : .+ Allouable : .+ Le plus haut : ")))


def setting(window, cluster):
    """M6 to M10, M19: what the pages say without a Prometheus, and how one is picked."""
    with window.step("without a Prometheus, the volumes say who knows"):
        window.go("PersistentVolumeClaims")
        window.see("Occupation des volumes :", "choisir un Prometheus…")
        open_object(window, "PersistentVolumeClaims", "data")
        window.see("Seul un Prometheus sait à quel point ce volume est plein :")

    with window.step("without a Prometheus, the right-sizing asks for one; a Service written wrong is refused"):
        window.go("Dimensionnement")
        window.see("Il faut le Prometheus du cluster", "Il faut une semaine de mesures")
        window.click("Choisir le Prometheus…", role="push button")
        window.popup("Historique Prometheus")
        window.wait_for("it is not found", lambda: window.find(PROMETHEUS, role="radio button"))
        window.fill("Service", "prometheus", role="entry")
        window.click("Utiliser", role="push button")
        window.see("À écrire comme monitoring/prometheus-operated:9090")
        window.shot("the setting refuses a Service")
        window.key("Escape")
        window.closed("Historique Prometheus")
        window.see("Il faut le Prometheus du cluster")
        assert "monitoring/prometheus" not in kept(), kept()

    with window.step("the Prometheus measures the new volume"):
        cluster.wait("no measure of the volume of `data`", lambda: measured(cluster), timeout=240)

    with window.step("pick the Prometheus that the app found"):
        pick_prometheus(window)
        window.wait_for("no tabs", lambda: window.find("À relever", role="page tab", whole=False), 60)
        window.wait_for("the choice is not written", lambda: PROMETHEUS in kept())


def right_sizing(window, cluster):
    """M11 to M18."""
    with window.step("compare what the workloads ask for with their week"):
        sizing(window)
        window.see("480m et 384 Mi sont réservés pour rien, et 1 workload risque de manquer")
        window.see("de la mémoire que les Nodes offrent.")
        for name in ("Tout 3", "À relever 1", "À baisser 1"):
            tab_named(window, name)
        lines = [node.words() for node in window.nodes() if node.role == "list item" and node.shown()]
        tight = next(at for at, words in enumerate(lines) if words.startswith("tight"))
        roomy = next(at for at, words in enumerate(lines) if words.startswith("roomy"))
        assert tight < roomy, "what lacks something comes first"
        assert "Pic au-dessus du demandé" in lines[tight], lines[tight]
        assert "480m" in lines[roomy] and "384 Mi" in lines[roomy], lines[roomy]
        # Nothing is proposed on a few minutes of measures.
        window.click("Pas assez de mesures", role="push button", whole=False)
        window.wait_for("the line does not unfold", lambda: line(window, "unseen"))

    with window.step("open each tab of the right-sizing"):
        sizing(window)
        window.click("À relever", role="page tab", whole=False)
        window.wait_for("roomy stays", lambda: not line(window, "roomy"))
        assert line(window, "tight"), window.said()
        window.click("À baisser", role="page tab", whole=False)
        window.wait_for("tight stays", lambda: not line(window, "tight"))
        assert line(window, "roomy"), window.said()

    with window.step("unfold a workload with the keyboard, and fold it"):
        sizing(window)
        window.key("3")
        window.key("Right")
        window.see("Copier le YAML")
        wanted = ["Mémoire", "100 Mi", "512 Mi", "128 Mi", "sans limite"]
        assert wanted in [row[-5:] for row in window.rows()], window.rows()
        window.key("Left")
        window.gone("Copier le YAML")

    with window.step("read the proposal of a workload, and copy its YAML"):
        sizing(window)
        unfold(window, "tight")
        wanted = ["Mémoire", "300 Mi", "64 Mi", "384 Mi", "512 Mi"]
        assert wanted in [row[-5:] for row in window.rows()], window.rows()
        window.see("CPU : ce que son Pod le plus chargé ne dépasse que 5 % du temps. Mémoire : son pic, plus 20 %.")
        window.click("Copier le YAML", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        assert "200m" in copied and "384Mi" in copied, copied
        window.shot("a proposal")

    with window.step("edit from the proposal: the popup says each value before and after"):
        propose(window)
        window.shot("the popup of the proposal")
        window.see("64Mi", "384Mi", "100m", "200m")

    with window.step("edit from the proposal: Escape in the popup writes nothing"):
        propose(window)
        window.key("Escape")
        window.closed(PROTECTED)
        assert requests(cluster)["requests"] == {"cpu": "100m", "memory": "64Mi"}, requests(cluster)

    with window.step("edit from the proposal: Apply writes it"):
        propose(window)
        window.press("Appliquer")
        window.see("Modification appliquée : Deployment tight")
        wanted = {"requests": {"cpu": "200m", "memory": "384Mi"}, "limits": {"memory": "512Mi"}}
        cluster.wait("the proposal is not written", lambda: requests(cluster) == wanted)

    with window.step("read the 7 days again: the workload lacks nothing any more"):
        sizing(window)
        window.key("r")
        tab_named(window, "À relever 0", timeout=90)
        tab_named(window, "À baisser 1")
        window.click("Rien à changer", role="push button", whole=False)
        window.wait_for("tight is not there", lambda: line(window, "tight"))

    with window.step("the button that reads the 7 days again keeps the keyboard"):
        sizing(window)
        window.click("Relire", role="push button")
        window.gone("Lecture de 7 jours")

        def on_it():
            return (at := window.focused()) and at.name == "Relire"
        window.wait_for("the button lost the focus", on_it)
        # A click alone draws no ring, a key does. This one reads again too, and a digit would go to the lines.
        window.key("r")
        window.gone("Lecture de 7 jours")
        window.wait_for("the key took the focus away", on_it)


def week(window):
    """M6: the curves go back in time."""
    with window.step("read a week of a Deployment, as curves then as a table"):
        open_object(window, "Deployments", "tight")
        window.click("7 j", role="radio button", timeout=60)
        window.wait_for("the peak of the week is not there", lambda: window.find(
            re.compile(r"^Mémoire : .+ Le plus haut : 300 Mi à ")), 60)
        source = window.find("Prometheus")
        assert source and PROMETHEUS in source.tip, source
        window.shot("a week of a Deployment")
        window.key("t")
        window.wait_for("the table is not open", lambda: window.find("Fermer le tableau", whole=False))
        full = [row for row in window.rows() if row[-1:] == ["300 Mi"]]
        # A point an hour, over seven days.
        assert len(full) > 100, f"{len(full)} readings at 300 Mi"
        window.key("t")

    with window.step("change the period with the keyboard"):
        open_object(window, "Deployments", "tight")
        for key, period in (("1", "1 h"), ("2", "24 h"), ("3", "7 j")):
            window.key(key)
            window.wait_for(f"the period is not {period}", lambda p=period: "checked" in window.find(
                p, role="radio button").states)

    with window.step("walk on a curve with the keyboard"):
        open_object(window, "Deployments", "tight")
        window.click("7 j", role="radio button", timeout=60)
        chart = window.wait_for("no curve", lambda: window.find(
            re.compile(r"^Mémoire : .+ Le plus haut : 300 Mi à ")), 60)
        window.click(chart)
        window.key("Home")
        # The reading under the mark, as a screen reader hears it.
        reading = re.compile(r", CPU : [^,]+, Mémoire : 300 Mi")
        window.wait_for("the first reading is not marked", lambda: reading.search(window.said()))
        window.key("Escape")
        window.wait_for("the mark stays", lambda: not reading.search(window.said()))
        assert window.object() == "tight", "Escape left the detail too"


def volumes(window):
    """M19 to M25."""
    with window.step("see how full the volumes are, and sort by it"):
        window.go("PersistentVolumeClaims")
        # Without a filter: the three claims of the cluster.
        window.click(FILTER, role="entry")
        window.key("ctrl+a", "BackSpace")
        # 1 MiB more an hour, 4 left.
        cell(window, "data", r"^94 %, 60 Mi utilisés sur 64 Mi, reste 4 Mi\. "
             r"Plein dans [2-6] heures environ, au rythme des dernières 24 h$", timeout=90)
        # The cell of "Plein dans" shows "≈ 4 heures": its name is the whole sentence.
        cell(window, "data", r"^Plein dans [2-6] heures environ, au rythme des dernières 24 h$")
        cell(window, "a-folder", r"^Non mesuré : son stockage ne donne pas ce chiffre")
        cell(window, "waiting", r"^Non mesuré : ce claim n'a pas encore de volume$")
        names = [row[0] for row in window.rows()]
        assert names[0] != "data", f"nothing for the sort to move: {names}"
        window.click(next(node for node in window.nodes() if node.role == "column header"
                          and "Occupation" in [part.name for part in node.all()]))
        window.wait_for("the fullest is not the first", lambda: [
            row[0] for row in window.rows()][:1] == ["data"])

    with window.step("open a volume that is nearly full: its amounts, its curve, its table"):
        open_object(window, "PersistentVolumeClaims", "data")
        window.see("Occupation", "60 Mi utilisés sur 64 Mi, reste 4 Mi", "au rythme des dernières 24 h")
        window.click("7 j", role="radio button")
        window.wait_for("no curve of a week", lambda: window.find(
            re.compile(r"^Occupation : 94 %, 60 Mi utilisés sur 64 Mi")), 60)
        window.shot("a volume nearly full")
        window.key("t")
        window.wait_for("the table is not open", lambda: window.find("Fermer le tableau", whole=False))
        table = [row for row in window.rows() if len(row) >= 2]
        # The size, then what is used now, then a point an hour down to the 4 MiB of a week ago.
        assert ["60 Mi", "94 %"] in [row[-2:] for row in table], table[:4]
        assert len(table) > 100 and table[-1][-2] == "4 Mi", (len(table), table[-1])
        window.key("t")

    with window.step("open a volume that nobody measures, and one that does not exist yet"):
        open_object(window, "PersistentVolumeClaims", "a-folder")
        window.see("Non mesuré : son stockage ne donne pas ce chiffre, ou son Pod vient de démarrer", timeout=60)
        open_object(window, "PersistentVolumeClaims", "waiting")
        window.see("Non mesuré : ce claim n'a pas encore de volume", timeout=60)

    with window.step("find the volume in the problems: it only needs attention, its cause is in amber (I3, R9)"):
        window.go("Problèmes")
        window.click(window.wait_for("no problem of the volume",
                                     lambda: line(window, "data est plein à 94 %"), timeout=60))
        # It has no chain: the pane draws the volume alone. The words cannot say the colour of its tag.
        window.wait_for("the volume is not tagged as the cause", lambda: any(
            node.role == "list item" and node.shown() and "Cause racine" in node.words()
            and f"{VOLUMES}/data" in node.words() for node in window.nodes()))
        window.shot("the problem of a volume nearly full")


def growth(window, cluster):
    """A1 to A5: "Pourquoi" follows a scale-up up to the step that stops it."""
    with window.step("why an autoscaler at its maximum adds nothing, then after somebody raises it"):
        why(window, "HPA", "busy", r"busy est à son maximum de 2 Pods, et sa métrique en demande \d+", timeout=150)
        window.see("Le chemin", "Bloque ici", "Maximum de 2 atteint", "Entre 1 et 2 Pods")
        window.shot("an autoscaler at its maximum")
        cluster.kubectl("-n", NS, "patch", "hpa", "busy", "--type=merge", "-p", '{"spec":{"maxReplicas":3}}')
        cluster.wait("the third Pod", lambda: cluster.get("deployment", "busy", NS)["spec"]["replicas"] == 3, 150)
        answer(window, r"busy est à son maximum de 3 Pods, et sa métrique en demande \d+", timeout=120)

    with window.step("an autoscaler that may have one Pod only: each of its sentences is in the singular"):
        cluster.kubectl("-n", NS, "patch", "hpa", "busy", "--type=merge", "-p", '{"spec":{"maxReplicas":1}}')
        cluster.wait("its Pods stay", lambda: cluster.get("deployment", "busy", NS)["spec"]["replicas"] == 1, 150)
        why(window, "HPA", "busy", r"busy est à son maximum de 1 Pod, et sa métrique en demande \d+", timeout=150)
        # Patterns: a text is found in its plural too.
        window.see("Maximum de 1 atteint", re.compile(r"\b1/1 Pod\b"), re.compile(r"\bEntre 1 et 1 Pod\b"),
                   re.compile(r"\b1 Pod demandé, 1 prêt\b"), timeout=90)
        window.shot("an autoscaler whose maximum is one Pod")
        window.tab("Vue d'ensemble")
        window.see(re.compile(r"\b1 actuel, 1 voulu \(entre 1 et 1\)"), timeout=60)
        # To run is no failure: the message of a condition is under it in its bad state, and in its tooltip else.
        runs = window.wait_for("no condition 'ScaledToZero'", lambda: line(window, "ScaledToZero non"))
        assert "did not scale the workload to zero" not in runs.words(), runs.words()

    nobody = r"queue n'a pas de métrique : v1beta1\.external\.metrics\.k8s\.io n'est pas installée"
    with window.step("why a metric that nobody serves adds nothing, and copy the answer"):
        why(window, "HPA", "queue", nobody)
        window.click("Copier la chaîne", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        assert "v1beta1.external.metrics.k8s.io" in copied and "queue" in copied, copied

    with window.step("the Deployment of that autoscaler gives the same answer"):
        why(window, "Deployments", "queue", nobody)

    for name, sentence in (
        ("silent", r"silent ne peut pas compter sa métrique cpu : le conteneur silent n'a pas de request"),
        ("asleep", r"asleep est réglé sur 0 : son autoscaler est éteint"),
        ("orphan", r"Deployment orphan n'existe pas : orphan n'a rien à faire monter"),
    ):
        with window.step(f"why the autoscaler {name} adds nothing"):
            why(window, "HPA", name, sentence)
            window.see("Bloque ici")

    with window.step("an autoscaler that nothing stops says its numbers"):
        why(window, "HPA", "calm", r"1 Pod suffit : [\d,]+ % pour une cible de 50 %")
        window.see("Rien ne bloque sur le chemin vérifié.")
        assert "Bloque ici" not in window.said(), window.said()

    with window.step("why a quota stops a Deployment, then after somebody raises it"):
        why(window, "Deployments", "api", r"api ne peut pas créer ses Pods : le quota team est épuisé")
        window.see("Refusés par ResourceQuota team", "2 Pods manquent sur 3", "1 pris sur 1", "+1 par Pod")
        window.shot("a quota that is used up")
        cluster.kubectl("-n", QUOTA, "patch", "resourcequota", "team", "--type=merge",
                        "-p", '{"spec":{"hard":{"pods":"5"}}}')
        # A new ReplicaSet does not wait for the next try of the old one, minutes later.
        cluster.kubectl("-n", QUOTA, "rollout", "restart", "deployment/api")
        cluster.ready("deployment", "api", QUOTA)
        window.gone("le quota team est épuisé", timeout=60)

    with window.step("why no Node has room for the Pods of a Deployment"):
        why(window, "Deployments", "huge", r"2 Pods de huge attendent : aucun Node n'a la place")
        # It has no Pod that is ready: critical, as in "Problèmes" (I3).
        window.see("Critique", "Place sur les Nodes", "1 Node sur 1", "Pas assez de CPU libre",
                   "L'app ne voit rien qui ajoute des Nodes.")
        window.shot("no room on the Nodes")

    with window.step("one of these Pods says the same"):
        pods = json.loads(cluster.kubectl("-n", NS, "get", "pods", "-l", "app=huge", "-o", "json"))["items"]
        # A long name may be cut in the title.
        why(window, "Pods", pods[0]["metadata"]["name"], r"huge-.+ attend : aucun Node n'a la place")
        window.see("Pas assez de CPU libre")


def paused(window, cluster):
    """A3: what somebody chose is a cause too."""
    try:
        with window.step("a Deployment that was created in pause: the pause is why it has no Pod"):
            cluster.apply(NEVER, NS)
            open_object(window, "Deployments", "never-started", "Pourquoi")
            window.see(re.compile("[Ee]n pause depuis sa création"),
                       re.compile("[Aa]ucun Pod n'est créé avant sa reprise"), timeout=90)
            said = window.said()
            for wrong in ("rien de ce qui a été lu ne l'explique", "il reçoit quand même de nouveaux Pods"):
                assert not says(said, wrong), f"it says {wrong!r}"
    finally:
        cluster.kubectl("-n", NS, "delete", "deployment", "never-started", "--ignore-not-found", check=False)


def in_part(window, cluster):
    """A8: what the app says of a list that the cluster has more of than one reading."""
    def cut(count, kinds):
        """The lines that say that the list was read in part."""
        said = f"Seuls les {count} premiers {kinds} ont été lus : la raison est peut-être dans un autre."
        return [node for node in window.nodes()
                if node.role == "paragraph" and node.shown() and says(node.words(), said)]

    with window.step("why a paused Deployment has no Pod, in a namespace of 501 ReplicaSets"):
        cluster.apply(STILL, MANY)
        create(cluster, [replica_set(f"other-{number:03}") for number in range(501)])
        why(window, "Deployments", "still", "Il manque des Pods à still, et rien de ce qui a été lu ne l'explique")
        window.see("Une liste n'a été lue qu'en partie : cette réponse n'est pas complète.",
                   "Le déploiement de still est en pause")
        assert len(cut(500, "ReplicaSets")) == 1, window.said()
        window.shot("a list read in part")

    with window.step("why a StatefulSet does not grow, with more Events than one reading: said once"):
        cluster.apply(TALL, MANY)
        pod = cluster.wait("no Pod of tall", lambda: cluster.get("pod", "tall-0", MANY))
        both = cluster.get("statefulset", "tall", MANY), pod
        create(cluster, [event(about, number) for about in both for number in range(101)])
        why(window, "StatefulSets", "tall", "1 Pod de tall attend : aucun Node n'a la place")
        # The Events of the StatefulSet and the ones of its Pod are two lists, both cut.
        window.see("Impossible de lire si quelque chose ajoute un Node", timeout=60)
        assert len(cut(100, "Events")) == 1, window.said()
        window.shot("the Events read in part")

    # Its objects are in no other step.
    cluster.kubectl("delete", "namespace", MANY, "--wait=false", check=False)


def unread(window, cluster):
    """A5, A8: what an account may not read, then what stays without a network."""
    title, away = r"2 Pods de huge attendent : aucun Node n'a la place", "Hors ligne · cache local"
    token = None
    try:
        with window.step("make an account that may not read whether something adds a Node"):
            cluster.apply(ACCOUNT)
            token = cluster.kubectl("-n", NS, "create", "token", READER).strip()
        if not token:
            return
        with app_behind_relay(window, cluster, "small-account", "open the app with that account",
                              token) as (second, relay):
            with second.step("an account that may not read whether something adds a Node (A5)"):
                why(second, "Deployments", "huge", title)
                second.see("Impossible de lire si quelque chose ajoute un Node", "Pas assez de CPU libre",
                           "Pas vérifié : get est refusé sur configmaps.",
                           "kubectl auth can-i get configmaps --namespace kube-system --context=kind-kd-it")
                assert "L'app ne voit rien qui ajoute des Nodes" not in second.said(), second.said()

            week = {}
            with second.step("the right-sizing with that account, before the network goes (M11)"):
                pick_prometheus(second)
                sizing(second)
                second.wait_for("no line of roomy", lambda: line(second, "roomy"))
                week["read"] = read_at(second)

            with second.step("without a network, what was read of a scale-up stays (A8)"):
                why(second, "Deployments", "huge", title)
                second.see("Critique")
                before = read_at(second)
                relay.cut()
                second.see(away, timeout=90)
                # One more read fails: it must not take the place of the answer, nor of its time.
                another_minute()
                answer(second, title)
                second.see("Le chemin", "Pas assez de CPU libre")
                # An old list of Pods is less sure, not less serious.
                second.see("Critique", "Cause probable")
                assert read_at(second) == before, f"read at {before}, and offline at {read_at(second)}"

            with second.step("without a network, the right-sizing keeps the week it read (M11, L3)"):
                relay.cut()
                sizing(second)
                second.see(away, timeout=90)
                second.wait_for("no line of roomy", lambda: line(second, "roomy"))
                assert read_at(second) == week.get("read"), f"read at {week}, and offline at {read_at(second)}"
    finally:
        for kind in ("clusterrolebinding", "clusterrole"):
            cluster.kubectl("delete", kind, READER, "--ignore-not-found", check=False)
