"""KEDA: why a ScaledObject or a ScaledJob adds nothing, its fallback, its pause.

Rules A1 to A4 and A6 of docs/behaviour.md. The app only shows: nothing in it pauses or repairs a
ScaledObject, so this scenario does it with kubectl and looks at the page that is open. The triggers
are the ones of crates/shell/tests/kind_keda.rs: they ask servers that nobody runs.
"""

import json
import os
import pathlib
import re

from capacity import answer, clear, line, open_object, why
from cluster import BUSYBOX
from window import clipboard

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


def group(window):
    """The kinds of KEDA are under the name of their group, which starts folded."""
    clear(window)
    if not window.find(re.compile(r"^ScaledObject( [\d\s]+)?$"), role="link"):
        window.click(re.compile(r"^keda\.sh( [\d\s]+)?$"), role="push button")


def hidden(text):
    """No password of a trigger is in `text`."""
    shown = [witness for witness in WITNESSES if witness in text]
    assert not shown, f"the password of a trigger shows: {shown}"


def road(window):
    """The steps of "Le chemin", each with its mark and all it says."""
    return [node.words() for node in window.nodes() if node.role == "list item" and node.shown()]


def play(window, cluster):
    def replicas(name):
        return cluster.get("deployment", name, NS)["spec"]["replicas"]

    def annotate(kind, name, annotation):
        cluster.kubectl("-n", NS, "annotate", kind, name, annotation, "--overwrite")

    with window.step("make ScaledObjects whose triggers fail, one with nothing to do, and a ScaledJob"):
        items = {"apiVersion": "v1", "kind": "List", "items": OBJECTS}
        cluster.apply(json.dumps(items), NS)

        def ready(name):
            found = cluster.get("scaledobject", name, NS).get("status", {}).get("conditions", [])
            return next((one["status"] for one in found if one["type"] == "Ready"), None)
        cluster.wait("KEDA does not say that the trigger fails", lambda: ready("silent") == "False")
        cluster.wait("KEDA does not take the one that has nothing to do", lambda: ready("idle") == "True")

    with window.step("find the ScaledObjects under the name of their group"):
        group(window)
        window.go("ScaledObject")
        window.row("silent")
        names = {row[0] for row in window.rows() if row}
        assert names == {"silent", "held", "closed", "idle"}, names

    with window.step("press w on a ScaledObject whose trigger fails"):
        group(window)
        window.go("ScaledObject")
        window.fill(re.compile(r"^Filtrer"), "silent", role="entry")
        window.wait_for("the list is not filtered",
                        lambda: [row[0] for row in window.rows() if row] == ["silent"])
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
        group(window)
        why(window, "ScaledObject", "silent", "KEDA ne lit plus un déclencheur de silent")
        metric = window.wait_for("no step of the metric",
                                 lambda: next((words for words in road(window) if "Métrique" in words), None))
        assert not metric.startswith("Passé"), metric

    with window.step("copy that answer: the password of the trigger is not in it"):
        group(window)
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
        group(window)
        why(window, "ScaledObject", "held",
            "(KEDA ne lit plus un déclencheur : held reste à 2 Pods, son nombre de secours"
            "|KEDA est en secours : held reste à 2 Pods)")
        window.see("En secours : 2 Pods, quoi que disent les déclencheurs")
        hidden(window.said())
        window.shot("a fallback")

    with window.step("read a ScaledObject that cannot open its queue"):
        group(window)
        why(window, "ScaledObject", "closed", "KEDA ne lit plus un déclencheur de closed")
        window.see("Bloque ici", "1 déclencheur sur 1 échoue", "rabbitmq")
        hidden(window.said())

    with window.step("read a ScaledObject that has nothing to do"):
        group(window)
        why(window, "ScaledObject", "idle", IDLE.format(name="idle"))
        window.see("Rien ne bloque sur le chemin vérifié. L'app montre ce que dit KEDA, "
                   "elle n'interroge pas ses déclencheurs.", "Aucun travail à faire")
        assert "Bloque ici" not in window.said(), window.said()

    with window.step("somebody pauses it, then lets it go: the page that is open follows"):
        group(window)
        why(window, "ScaledObject", "idle", IDLE.format(name="idle"))
        annotate("scaledobject", "idle", "autoscaling.keda.sh/paused-replicas=1")
        cluster.wait("KEDA does not hold one Pod", lambda: replicas("idle") == 1)
        answer(window, "KEDA est en pause : idle est tenu à 1 Pod", timeout=120)
        window.see("En pause", "Tenu à 1 Pod")
        window.shot("a pause")
        annotate("scaledobject", "idle", "autoscaling.keda.sh/paused-replicas-")
        answer(window, IDLE.format(name="idle"), timeout=120)

    with window.step("read a ScaledJob whose trigger fails: its road ends at KEDA"):
        group(window)
        why(window, "ScaledJob", "orders", FAILS.format(name="orders", kind="ScaledJob"))
        window.see("Le chemin", "Bloque ici", "Déclencheurs", "prometheus")
        hidden(window.said())
        # It creates Jobs: no autoscaler and no bounds after KEDA.
        steps = road(window)
        assert any("Bloque ici" in words for words in steps), steps
        assert not any("Bornes" in words or "Métrique" in words for words in steps), steps
        window.shot("a ScaledJob")

    with window.step("somebody pauses the ScaledJob, then lets it go"):
        group(window)
        open_object(window, "ScaledJob", "orders", "Pourquoi")
        annotate("scaledjob", "orders", "autoscaling.keda.sh/paused=true")
        answer(window, "KEDA est en pause : orders reste comme il est", timeout=120)
        annotate("scaledjob", "orders", "autoscaling.keda.sh/paused-")
        answer(window, FAILS.format(name="orders", kind="ScaledJob"), timeout=120)

    with window.step("a ScaledJob that is not paused any more: its conditions do not say it as a failure"):
        group(window)
        open_object(window, "ScaledJob", "orders", "Vue d'ensemble")
        paused = window.wait_for("no condition 'Paused'", lambda: line(window, "Paused non"))
        # The message of a condition is written under it in its bad state, and in its tooltip else.
        assert "is unpaused" not in paused.words(), paused.words()

    with window.step("the page follows a trigger that somebody repairs"):
        group(window)
        why(window, "ScaledObject", "silent", "KEDA ne lit plus un déclencheur de silent")
        cluster.kubectl("-n", NS, "patch", "scaledobject", "silent", "--type=merge",
                        "-p", json.dumps({"spec": {"triggers": [NEW_YEAR]}}))
        answer(window, IDLE.format(name="silent"), timeout=120)

    with window.step("no password of a trigger is in the page of an object, the diagnostic report nor a log"):
        group(window)
        for page, name in (("ScaledObject", "closed"), ("ScaledJob", "orders")):
            open_object(window, page, name)
            window.see(NS)
            hidden(window.said())
        window.click("Plus", role="combo box")
        window.click("Rapport de diagnostic…", role="menu item")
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
        window.gone("Rapport de diagnostic")
