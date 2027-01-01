"""KEDA: why a ScaledObject or a ScaledJob adds nothing, its fallback, its pause.

Rules A1 to A4 and A6 of docs/behaviour.md. The app only shows: nothing in it pauses or repairs a
ScaledObject, so this scenario does it with kubectl and looks at the page that is open. The triggers
are the ones of crates/shell/tests/kind/kind_keda.rs: they ask servers that nobody runs.
"""

import json
import os
import pathlib
import re
import time

from capacity import FILTER, answer, line, open_object, why
from cluster import BUSYBOX
from second import app_behind_relay
from window import Failed, clipboard

NS = "kd-win-keda"
LOGS = pathlib.Path(os.environ["XDG_STATE_HOME"], "kubetaro", "logs")
# Passwords that somebody typed in the address of a trigger: the page never shows them.
WITNESSES = ("kd-win-witness-prometheus-41d7", "kd-win-witness-rabbitmq-b380")
PODS = {
    "terminationGracePeriodSeconds": 0,
    "containers": [{"name": "main", "image": BUSYBOX, "command": ["sleep", "86400"]}],
}
NO_SERVER = {
    "type": "prometheus",
    "name": "orders",
    "metadata": {
        "serverAddress": f"http://reader:{WITNESSES[0]}@nowhere.{NS}.svc:9090",
        "query": "sum(orders_waiting)",
        "threshold": "5",
    },
}
NO_QUEUE = {
    "type": "rabbitmq",
    "metadata": {
        "host": f"amqp://reader:{WITNESSES[1]}@nowhere.{NS}.svc:5672/orders",
        "queueName": "orders",
        "mode": "QueueLength",
        "value": "5",
    },
}
# True one minute each year.
NEW_YEAR = {
    "type": "cron",
    "metadata": {"timezone": "Etc/UTC", "start": "0 0 1 1 *", "end": "1 0 1 1 *", "desiredReplicas": "3"},
}
# What tells the app that a cluster has Argo CD.
APPLICATIONS = {
    "apiVersion": "apiextensions.k8s.io/v1",
    "kind": "CustomResourceDefinition",
    "metadata": {"name": "applications.argoproj.io"},
    "spec": {
        "group": "argoproj.io",
        "names": {"kind": "Application", "plural": "applications", "singular": "application"},
        "scope": "Namespaced",
        "versions": [{
            "name": "v1alpha1",
            "served": True,
            "storage": True,
            "schema": {"openAPIV3Schema": {"type": "object", "x-kubernetes-preserve-unknown-fields": True}},
        }],
    },
}
IDLE = r"KEDA ne voit rien à faire : {name} reste à \d Pods?"
# KEDA says one or the other of a ScaledJob, by where the connection of its trigger fails.
FAILS = (r"(KEDA ne lit plus un déclencheur de {name}"
         r"|KEDA ne peut pas s'occuper de {name} : son {kind} n'est pas prêt)")


def scaled(name, trigger, **more):
    """A Deployment of one Pod, and the ScaledObject of the same name."""
    return [
        {
            "apiVersion": "apps/v1",
            "kind": "Deployment",
            "metadata": {"name": name},
            "spec": {
                "replicas": 1,
                "selector": {"matchLabels": {"app": name}},
                "template": {"metadata": {"labels": {"app": name}}, "spec": PODS},
            },
        },
        {
            "apiVersion": "keda.sh/v1alpha1",
            "kind": "ScaledObject",
            "metadata": {"name": name},
            "spec": {
                "scaleTargetRef": {"name": name},
                "pollingInterval": 5,
                "cooldownPeriod": 5,
                "maxReplicaCount": 4,
                "triggers": [trigger],
                **more,
            },
        },
    ]


JOB = {
    "apiVersion": "keda.sh/v1alpha1",
    "kind": "ScaledJob",
    "metadata": {"name": "orders"},
    "spec": {
        "pollingInterval": 5,
        "jobTargetRef": {"template": {"spec": {"restartPolicy": "Never", "containers": PODS["containers"]}}},
        "triggers": [NO_SERVER],
    },
}
OBJECTS = [
    *scaled("silent", NO_SERVER),
    *scaled("held", NO_SERVER, fallback={"failureThreshold": 2, "replicas": 2}),
    *scaled("closed", NO_QUEUE),
    *scaled("idle", NEW_YEAR),
    JOB,
]


# What an account needs to follow a ScaledObject, but for the autoscaler that KEDA makes.
READER = "kd-win-keda-reader"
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
  - {{apiGroups: [apps, keda.sh], resources: ["*"], verbs: [get, list, watch]}}
---
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRoleBinding
metadata: {{name: {READER}}}
roleRef: {{apiGroup: rbac.authorization.k8s.io, kind: ClusterRole, name: {READER}}}
subjects: [{{kind: ServiceAccount, name: {READER}, namespace: {NS}}}]
"""


def hidden(text):
    """No password of a trigger is in `text`."""
    shown = [witness for witness in WITNESSES if witness in text]
    assert not shown, f"the password of a trigger shows: {shown}"


def road(window):
    """The steps of "Le chemin", each with its mark and all it says."""
    return [node.words() for node in window.nodes() if node.role == "list item" and node.shown()]


def without_the_autoscaler(window, cluster):
    """A2: the autoscaler that KEDA made is there, and the account may not read it."""
    token = None
    try:
        with window.step("make an account that may not read the autoscalers"):
            cluster.apply(ACCOUNT)
            token = cluster.kubectl("-n", NS, "create", "token", READER).strip()
        if not token:
            return
        with app_behind_relay(window, cluster, "small-account", "open the app with that account",
                              token) as (second, _):
            with second.step("the steps of an autoscaler that is not read are not known, and not missed (A2)"):
                why(second, "ScaledObject", "idle", IDLE.format(name="idle"))
                second.see("Pas vérifié : get est refusé sur horizontalpodautoscalers.")
                steps = road(second)
                for name in ("Métrique", "Demande", "Bornes", "Rythme"):
                    [step] = [words for words in steps if name in words]
                    assert "Pas connu" in step and "Pas atteint" not in step, step
    finally:
        for kind in ("clusterrolebinding", "clusterrole"):
            cluster.kubectl("delete", kind, READER, "--ignore-not-found", check=False)


def an_add_on(window, cluster):
    """The cluster of KEDA has no Argo CD: the definition of its Applications alone is what the app looks for."""
    with window.step("an add-on that comes while the app is open: the overview waits for it a moment only (O1)"):
        window.go("Vue d'ensemble")
        window.see("Tout va bien", timeout=60)
        cluster.kubectl("create", "-f", "-", text=json.dumps(APPLICATIONS))
        try:
            cluster.wait("it does not serve the Applications",
                         lambda: "argoproj.io" in cluster.kubectl("get", "--raw", "/apis"))
            window.go("Droits d'accès")

            def found():
                """This page has a button to read again, which asks what the cluster serves too, every 30 s at most."""
                window.click("Actualiser", role="push button")
                time.sleep(2)
                return window.find(re.compile(r"^argoproj\.io\b"), role="push button")

            window.wait_for("the app does not find the add-on", found, timeout=90)
            window.go("Vue d'ensemble")
            # Its first reading comes a second after it was found: the turn of the others is 15 s long.
            window.see("Tout va bien", timeout=8)
            window.shot("the overview, a moment after an add-on came")
        finally:
            cluster.kubectl("delete", "crd", APPLICATIONS["metadata"]["name"], "--ignore-not-found", "--wait=false",
                            check=False)


def play(window, cluster):
    def replicas(name):
        return cluster.get("deployment", name, NS)["spec"]["replicas"]

    def annotate(kind, name, annotation):
        cluster.kubectl("-n", NS, "annotate", kind, name, annotation, "--overwrite")

    def paused_condition():
        """The conditions of the ScaledJob, and the one of its pause."""
        conditions = cluster.get("scaledjob", "orders", NS)["status"]["conditions"]
        return conditions, next(one for one in conditions if one["type"] == "Paused")

    def condition_is(status, reason, message):
        """Writes the condition of its pause until it holds: the next write of KEDA may put it back."""
        def written():
            conditions, paused = paused_condition()
            if paused["status"] == status:
                return True
            paused |= {"status": status, "reason": reason, "message": message}
            cluster.kubectl("-n", NS, "patch", "scaledjob", "orders", "--subresource=status", "--type=merge",
                            "-p", json.dumps({"status": {"conditions": conditions}}))
            return False

        cluster.wait(f"KEDA does not let its pause be {status}", written)

    with window.step("make ScaledObjects whose triggers fail, one with nothing to do, and a ScaledJob"):
        items = {"apiVersion": "v1", "kind": "List", "items": OBJECTS}
        cluster.apply(json.dumps(items), NS)

        def ready(name):
            found = cluster.get("scaledobject", name, NS).get("status", {}).get("conditions", [])
            return next((one["status"] for one in found if one["type"] == "Ready"), None)
        cluster.wait("KEDA does not say that the trigger fails", lambda: ready("silent") == "False")
        cluster.wait("KEDA does not take the one that has nothing to do", lambda: ready("idle") == "True")

    with window.step("find the ScaledObjects under the name of their group"):
        # The group starts folded. After this step it stays open.
        window.click(re.compile(r"^keda\.sh( [\d\s]+)?$"), role="push button")
        window.go("ScaledObject")
        window.row("silent")
        names = {row[0] for row in window.rows()}
        assert names == {"silent", "held", "closed", "idle"}, names

    with window.step("press w on a ScaledObject whose trigger fails"):
        window.go("ScaledObject")
        window.fill(FILTER, "silent", role="entry")
        window.wait_for("the list is not filtered",
                        lambda: [row[0] for row in window.rows()] == ["silent"])
        # Return leaves the field, `j` takes the row.
        window.key("Return")
        window.key("j")
        window.key("w")
        answer(window, "KEDA ne lit plus un déclencheur de silent")
        window.see("Le chemin", "Bloque ici", "1 déclencheur sur 1 échoue")
        window.see("Déclencheurs", "orders",
                   "Les réglages d'un déclencheur peuvent contenir un secret : l'app ne les montre pas.")
        hidden(window.said())
        window.shot("a trigger that fails")

    with window.step("the road does not say that the metric is read when its only trigger fails"):
        def reads_the_metric():
            found = cluster.get("hpa", "keda-hpa-silent", NS).get("status", {}).get("conditions", [])
            return next((one["status"] for one in found if one["type"] == "ScalingActive"), None)
        cluster.wait("the autoscaler does not say that it reads no metric",
                     lambda: reads_the_metric() == "False", timeout=120)
        why(window, "ScaledObject", "silent", "KEDA ne lit plus un déclencheur de silent")
        metric = window.wait_for("no step of the metric",
                                 lambda: next((words for words in road(window) if "Métrique" in words), None))
        assert not metric.startswith("Passé"), metric

    with window.step("copy that answer: the password of the trigger is not in it"):
        why(window, "ScaledObject", "silent", "KEDA ne lit plus un déclencheur de silent")
        window.click("Copier la chaîne", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        copied = clipboard()
        assert "KEDA ne lit plus un déclencheur de" in copied.replace("\u00a0", " "), copied
        hidden(copied)

    with window.step("the Deployment of that ScaledObject gives the same answer"):
        why(window, "Deployments", "silent", "KEDA ne lit plus un déclencheur de silent")
        window.see("1 déclencheur sur 1 échoue")
        hidden(window.said())

    with window.step("read a ScaledObject in its fallback"):
        cluster.wait("KEDA does not set the Pods of the fallback", lambda: replicas("held") == 2)
        why(window, "ScaledObject", "held",
            "(KEDA ne lit plus un déclencheur : held reste à 2 Pods, son nombre de secours"
            "|KEDA est en secours : held reste à 2 Pods)")
        window.see("En secours : 2 Pods, quoi que disent les déclencheurs")
        hidden(window.said())
        window.shot("a fallback")

    with window.step("read a ScaledObject that cannot open its queue"):
        why(window, "ScaledObject", "closed", "KEDA ne lit plus un déclencheur de closed")
        window.see("Bloque ici", "1 déclencheur sur 1 échoue", "rabbitmq")
        hidden(window.said())

    with window.step("read a ScaledObject that has nothing to do"):
        why(window, "ScaledObject", "idle", IDLE.format(name="idle"))
        window.see("Rien ne bloque sur le chemin vérifié. L'app montre ce que dit KEDA, "
                   "elle n'interroge pas ses déclencheurs.", "Aucun travail à faire")
        assert "Bloque ici" not in window.said(), window.said()

    with window.step("somebody pauses it, then lets it go: the page that is open follows"):
        why(window, "ScaledObject", "idle", IDLE.format(name="idle"))
        annotate("scaledobject", "idle", "autoscaling.keda.sh/paused-replicas=1")
        cluster.wait("KEDA does not hold one Pod", lambda: replicas("idle") == 1)
        answer(window, "KEDA est en pause : idle est tenu à 1 Pod", timeout=120)
        window.see("En pause", "Tenu à 1 Pod")
        window.shot("a pause")
        annotate("scaledobject", "idle", "autoscaling.keda.sh/paused-replicas-")
        answer(window, IDLE.format(name="idle"), timeout=120)

    without_the_autoscaler(window, cluster)

    with window.step("read a ScaledJob whose trigger fails: its road ends at KEDA"):
        why(window, "ScaledJob", "orders", FAILS.format(name="orders", kind="ScaledJob"))
        window.see("Le chemin", "Bloque ici", "Déclencheurs", "prometheus")
        hidden(window.said())
        # It creates Jobs: no autoscaler and no bounds after KEDA.
        steps = road(window)
        assert any("Bloque ici" in words for words in steps), steps
        assert not any("Bornes" in words or "Métrique" in words for words in steps), steps
        window.shot("a ScaledJob")

    with window.step("somebody pauses the ScaledJob, then lets it go"):
        open_object(window, "ScaledJob", "orders", "Pourquoi")
        annotate("scaledjob", "orders", "autoscaling.keda.sh/paused=true")
        answer(window, "KEDA est en pause : orders reste comme il est", timeout=120)
        annotate("scaledjob", "orders", "autoscaling.keda.sh/paused-")
        # KEDA may leave its condition as it was, or not. A page that is read beside it proves that it does not count.
        for _ in range(5):
            condition_is("True", "ScaledJobPaused", "ScaledJob is paused")
            why(window, "ScaledJob", "orders", FAILS.format(name="orders", kind="ScaledJob"))
            if paused_condition()[1]["status"] == "True":
                break
        else:
            raise Failed("KEDA takes its condition back each time")
        annotations = cluster.get("scaledjob", "orders", NS)["metadata"].get("annotations", {})
        assert "autoscaling.keda.sh/paused" not in annotations, annotations

    with window.step("a ScaledJob that is not paused any more: its conditions do not say it as a failure"):
        condition_is("False", "ScaledJobUnpaused", "ScaledJob is unpaused")
        open_object(window, "ScaledJob", "orders", "Vue d'ensemble")
        paused = window.wait_for("no condition 'Paused'", lambda: line(window, "Paused non"))
        # The message of a condition is written under it in its bad state, and in its tooltip else.
        assert "is unpaused" not in paused.words(), paused.words()

    with window.step("the page follows a trigger that somebody repairs"):
        why(window, "ScaledObject", "silent", "KEDA ne lit plus un déclencheur de silent")
        cluster.kubectl("-n", NS, "patch", "scaledobject", "silent", "--type=merge",
                        "-p", json.dumps({"spec": {"triggers": [NEW_YEAR]}}))
        answer(window, IDLE.format(name="silent"), timeout=120)

    with window.step("no password of a trigger is in the page of an object, the diagnostic report nor a log"):
        for page, name in (("ScaledObject", "closed"), ("ScaledJob", "orders")):
            open_object(window, page, name)
            window.see(NS)
            hidden(window.said())
        window.click("Plus", role="combo box")
        window.click("Rapport de diagnostic…", role="menu item")
        window.popup("Rapport de diagnostic")
        window.click("Copier le rapport", role="push button")
        window.see("Copié dans le presse-papiers")
        report = clipboard()
        assert "[objects]" in report, report[:400]
        hidden(report)
        assert NS not in report, "the report names a namespace"
        logs = [path for path in LOGS.rglob("*") if path.is_file()]
        assert logs, f"no log in {LOGS}"
        for path in logs:
            hidden(path.read_text(errors="replace"))
        window.click("Fermer", role="push button")
        window.closed("Rapport de diagnostic")

    an_add_on(window, cluster)
