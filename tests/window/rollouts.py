"""Argo Rollouts: a canary that takes each order (G11), one that its analyses stop (G10), a
blue-green, a Rollout whose Pods come from a Deployment, and one whose Pods take their time.

The Rollouts are the ones of crates/shell/tests/kind/kind_rollouts.rs, all in one namespace. The app
has no order to pause: a pause is in the steps, or in the manifest (`spec.paused`).
"""

import collections
import json
import time

# The two scenarios of Argo read the page in the same way.
from argo import above, cells, give_up, in_row, pair, popup, tab_by_key
from cluster import BUSYBOX
from second import app_behind_relay

NS = "kd-win-rollouts"
KIND = "rollouts.argoproj.io"
CANARY, CHECKED, BLUE, BORROWED = "canary", "checked", "blue-green", "borrowed"
SLOW, TURNS, HELD = "slow", "ping-pong", "held"
# What somebody typed as an argument of an analysis: the app never shows it.
WITNESS = "kd-win-witness-argument-2f6b"

# An order of G11: its button, the title of its popup, the button of the popup, the toast.
PROMOTE = ("Promouvoir…", "Promouvoir d'une étape", "Promouvoir", "Promotion demandée")
FULL = ("Promouvoir jusqu'au bout…", "Promouvoir jusqu'au bout", "Promouvoir jusqu'au bout", "Promotion demandée")
ABORT = ("Abandonner…", "Abandonner la mise à jour", "Abandonner la mise à jour", "Abandon demandé")
RETRY = ("Réessayer…", "Réessayer la mise à jour", "Réessayer", "Nouvel essai demandé")


# --- what the cluster gets ----------------------------------------------------------------------

def container(script, **more):
    return {"name": "main", "image": BUSYBOX, "command": ["sh", "-c", script], **more}


def template(name, version):
    """The Pods of `name`. Their version is in their environment, and in their logs."""
    script = "echo hello from $VERSION; exec sleep 86400"
    return {"metadata": {"labels": {"app": name}}, "spec": {
        "terminationGracePeriodSeconds": 0,
        "containers": [container(script, env=[{"name": "VERSION", "value": version}])]}}


def thing(api, kind, name, spec):
    return {"apiVersion": api, "kind": kind, "metadata": {"name": name, "namespace": NS}, "spec": spec}


def argo(kind, name, spec):
    return thing("argoproj.io/v1alpha1", kind, name, spec)


def rollout(name, replicas, strategy):
    return argo("Rollout", name, {
        "replicas": replicas, "strategy": strategy,
        "selector": {"matchLabels": {"app": name}}, "template": template(name, "one")})


def service(name, app, **port):
    return thing("v1", "Service", name, {"selector": {"app": app}, "ports": [{"port": 80, **port}]})


def checks(code, seconds=8):
    """An analysis with two metrics: a Job that ends with `code` after `seconds`, and an address that nobody
    answers.

    The second one decides nothing (`dryRun`), and its error quotes the argument.
    """
    job = {"backoffLimit": 0, "template": {"spec": {
        "restartPolicy": "Never", "containers": [container(f"sleep {seconds}; exit {code}")]}}}
    web = {"url": "http://127.0.0.1:1/value?token={{args.token}}", "jsonPath": "{$.value}"}
    return argo("AnalysisTemplate", "checks", {
        "args": [{"name": "token"}], "dryRun": [{"metricName": "closed"}], "metrics": [
            {"name": "answers", "provider": {"job": {"spec": job}}},
            {"name": "closed", "consecutiveErrorLimit": 0, "successCondition": "result > 0",
             "provider": {"web": web}}]})


def number():
    """An analysis that reads 5, which is neither good (over 10) nor bad (under 1)."""
    script = ("mkdir /tmp/www && echo '{\"value\": 5}' > /tmp/www/value.json && "
              "exec httpd -f -p 8080 -h /tmp/www")
    ready = {"httpGet": {"path": "/value.json", "port": 8080}}
    pod = thing("v1", "Pod", "number", {
        "terminationGracePeriodSeconds": 0, "containers": [container(script, readinessProbe=ready)]})
    pod["metadata"]["labels"] = {"app": "number"}
    web = {"url": f"http://number.{NS}.svc.cluster.local/value.json", "jsonPath": "{$.value}"}
    metric = {"name": "value", "successCondition": "result > 10", "failureCondition": "result < 1",
              "provider": {"web": web}}
    return [pod, service("number", "number", targetPort=8080),
            argo("AnalysisTemplate", "number", {"metrics": [metric]})]


def analysis(name, *args):
    return {"analysis": {"templates": [{"templateName": name}], "args": list(args)}}


def apply(cluster, *objects):
    cluster.apply(json.dumps({"apiVersion": "v1", "kind": "List", "items": objects}), NS)


def change(cluster, name, spec, kind=KIND):
    cluster.kubectl("-n", NS, "patch", kind, name, "--type=merge", "-p", json.dumps({"spec": spec}))


def read(cluster, name):
    return cluster.get(KIND, name, NS)


def healthy(cluster, name):
    """Every step is over, and the version asked for is the stable one."""
    def look():
        status = read(cluster, name).get("status", {})
        return status.get("phase") == "Healthy" and status.get("stableRS") == status.get("currentPodHash")
    cluster.wait(f"{name} is not healthy", look, 180)


def waits(cluster, name):
    """It is still in its pause: nobody promoted nor aborted it. An order writes that at once."""
    status = read(cluster, name)["status"]
    return bool(status.get("pauseConditions")) and not status.get("abort") and not status.get("promoteFull")


def pods(cluster, name):
    text = cluster.kubectl("-n", NS, "get", "pods", "-l", f"app={name}", "-o", "json")
    return {pod["metadata"]["name"]: pod["spec"]["containers"][0]["env"][0]["value"]
            for pod in json.loads(text)["items"]}


def wait_pods(cluster, name, **wanted):
    """Waits until the cluster runs this many Pods of each version, and no other."""
    cluster.wait(f"the Pods of {name} are not {wanted}",
                 lambda: collections.Counter(pods(cluster, name).values()) == wanted, 120)


def let_in(cluster, name, count):
    """Makes the `count` Pods of `name` ready: their probe looks for a file, which nobody else writes."""
    wait_pods(cluster, name, one=count)
    cluster.kubectl("-n", NS, "wait", "pod", "-l", f"app={name}", "--for=jsonpath={.status.phase}=Running",
                    "--timeout=60s")
    for pod in pods(cluster, name):
        cluster.kubectl("-n", NS, "exec", pod, "--", "touch", "/tmp/ready")


def sends_to(cluster, name):
    """The version that a Service sends to."""
    return cluster.get("service", name, NS)["spec"]["selector"].get("rollouts-pod-template-hash")


# --- what the window says -----------------------------------------------------------------------

def ask(window, cluster, name, order, folded=False):
    """Opens the popup of an order, from the line of the detail or from its "⋯"."""
    action, title, submit, _ = order
    if folded:
        window.click("Plus d'actions")
        window.click(action)
    else:
        window.click(action, role="push button", whole=False)
    popup(window, cluster, f"{title} : Rollout {name}", submit)


def send(window, name, order):
    """The button of the popup, and the toast that says that the cluster took it."""
    window.press(order[2])
    window.see(f"{order[3]} : Rollout {name}")


def share(before, after):
    """A weight before and after, in the line of a popup: each is an element of its own."""
    return rf"(^| ){before} % (→ )?{after} %"


def steps(window):
    """What each column of "Étapes" says, with its tooltip. The end is the last one."""
    return [node.said() for node in window.nodes()
            if node.role == "list item" and node.parent.name == "Étapes"]


# What the app says of an analysis.
ENDS = ("Échouée", "Réussie", "Ni oui ni non", "En erreur", "En cours")


def runs(window):
    """The analyses at the left of their tab, the newest first."""
    found = [node.words() for node in window.nodes() if node.role == "list item"]
    return [run for run in found if any(end in run for end in ENDS)]


def wait_runs(window, *wanted):
    """The tab "Analyses" has these analyses, in this order: the name and the end of each."""
    def look():
        found = runs(window)
        return len(found) == len(wanted) and all(
            name in run and end in run for run, (name, end) in zip(found, wanted))
    window.wait_for(f"the analyses are not {wanted}", look)


def settled(window):
    """The page has caught up with a Rollout that is healthy: no sentence is left at its top (G9)."""
    window.gone("En pause à l'étape", "est prête en preview", "la nouvelle version arrivent",
                "Ses Pods arrivent", timeout=60)


# --- the scenario -------------------------------------------------------------------------------

def play(window, cluster):
    with window.step("the Rollouts of the scenario run their first version"):
        pause, forever = {"pause": {"duration": "1h"}}, {"pause": {}}
        checked = [
            {"setWeight": 25}, analysis("checks", {"name": "token", "value": WITNESS}),
            {"setWeight": 50}, analysis("number"), {"setWeight": 75}, forever]
        apply(
            cluster, *number(), checks(1), service("active", BLUE), service("preview", BLUE),
            rollout(CANARY, 4, {"canary": {"steps": [
                {"setWeight": 25}, forever, {"setWeight": 50}, forever, {"setWeight": 75}, pause]}}),
            rollout(CHECKED, 4, {"canary": {"steps": checked}}),
            rollout(BLUE, 2, {"blueGreen": {
                "activeService": "active", "previewService": "preview", "autoPromotionEnabled": False}}),
            thing("apps/v1", "Deployment", "source", {
                "replicas": 0, "selector": {"matchLabels": {"app": BORROWED}},
                "template": template(BORROWED, "one")}),
            argo("Rollout", BORROWED, {
                "replicas": 2, "strategy": {"canary": {"steps": [{"setWeight": 50}, forever]}},
                "workloadRef": {"apiVersion": "apps/v1", "kind": "Deployment", "name": "source"}}),
        )
        for name in (CANARY, CHECKED, BLUE, BORROWED):
            healthy(cluster, name)
        # The kinds of Argo are in the sidebar once the app knows what the cluster serves.
        window.entry("Rollouts", timeout=60)
        window.go("Rollouts")
        for name in (CANARY, CHECKED, BLUE, BORROWED):
            in_row(window, name, "Healthy")

    canary(window, cluster)
    analyses(window, cluster)
    blue_green(window, cluster)
    borrowed(window, cluster)
    slow(window, cluster)
    takes_turns(window, cluster)
    held(window, cluster)
    cut_off(window, cluster)


def canary(window, cluster):
    with window.step("a healthy Rollout: its strategy, its version, and only a restart to ask"):
        window.open_object("Rollouts", CANARY)
        window.see("Healthy", "Étapes", "Versions", "Stable", "4 Pods prêts sur 4")
        pair(window, "Stratégie", "^Canary$")
        pair(window, "Trafic réparti par", "^le nombre de Pods$")
        assert window.find("Redémarrer…", role="push button", whole=False)
        for action, *_ in (PROMOTE, ABORT, RETRY):
            assert not window.find(action, whole=False), f"« {action} » while no version comes"
        window.tab("Analyses")
        window.see("Ce Rollout n'a pas d'analyse.")

    with window.step("the header says how the Rollout goes"):
        window.open_object("Rollouts", CANARY)
        # D2: the status comes first in the line of facts, as for every kind that has one.
        window.wait_for("the header has no phase", lambda: "Healthy" in window.header())

    with window.step("a new version stops at the first pause"):
        change(cluster, CANARY, {"template": template(CANARY, "two")})
        wait_pods(cluster, CANARY, one=3, two=1)
        window.go("Rollouts")
        in_row(window, CANARY, "Paused", "2/6", "25")
        window.open_object("Rollouts", CANARY)
        window.see("En pause à l'étape 2 sur 6 depuis", "le Rollout n'avancera pas sans une promotion.",
                   # G9: without a traffic router a weight is a share of the Pods, never of the traffic.
                   "La version 2 a 25 % des Pods. Sans routeur de trafic",
                   "version 2", "1 Pod prêt sur 1", "version 1", "3 Pods prêts sur 3")
        found = steps(window)
        assert len(found) == 7, found
        for step, state in zip(found, ["faite", "en cours", "à venir", "à venir", "à venir", "à venir"]):
            assert state in step, found
        window.shot("the steps of a canary")

    with window.step("the logs of both versions together"):
        window.open_object("Rollouts", CANARY)
        tab_by_key(window, "l", "Logs")
        window.see("hello from one", "hello from two")

    with window.step("open the popup of a promotion, and give up"):
        window.open_object("Rollouts", CANARY)
        # The number of the version to go back to comes with the versions.
        window.see("version 1")
        for escape in (True, False):
            ask(window, cluster, CANARY, PROMOTE)
            pair(window, "Objet", f"{NS}/{CANARY}")
            pair(window, "Version", "(^| )1 (→ )?2( |$)")
            pair(window, "Étape", "(^| )2 (→ )?3( |$)")
            pair(window, "Part des Pods", share(25, 50))
            window.see("La nouvelle version aura 50 % des Pods.",
                       "Le Rollout s'arrêtera de nouveau à l'étape 4, jusqu'à la prochaine promotion.")
            if escape:
                window.shot("the popup of a promotion")
            give_up(window, cluster, escape)
        assert waits(cluster, CANARY) and read(cluster, CANARY)["status"]["currentStepIndex"] == 1
        assert sorted(pods(cluster, CANARY).values()) == ["one", "one", "one", "two"]

    with window.step("a third version comes while the popup is open: the one on screen is not promoted"):
        window.open_object("Rollouts", CANARY)
        ask(window, cluster, CANARY, PROMOTE)
        change(cluster, CANARY, {"template": template(CANARY, "three")})
        wait_pods(cluster, CANARY, one=3, three=1)
        window.click(PROMOTE[2], role="push button")
        conflict = f"Rollout {NS}/{CANARY} a changé depuis l'affichage : rien n'a été modifié"
        window.see(conflict)
        assert read(cluster, CANARY)["status"]["currentStepIndex"] < 2, "the third version was promoted"
        window.click("Fermer", role="push button")
        window.gone(conflict)
        window.see("La version 3 a 25 % des Pods.")

    with window.step("promote it one step"):
        window.open_object("Rollouts", CANARY)
        window.see("En pause à l'étape 2 sur 6")
        ask(window, cluster, CANARY, PROMOTE)
        send(window, CANARY, PROMOTE)
        wait_pods(cluster, CANARY, one=2, three=2)
        window.see("En pause à l'étape 4 sur 6", "La version 3 a 50 % des Pods.", timeout=60)

    with window.step("promote it from the menu of its row, to a pause that ends by itself"):
        window.go("Rollouts")
        in_row(window, CANARY, "Paused", "4/6", "50")
        window.click(f"Actions sur {CANARY}")
        window.click(PROMOTE[0])
        popup(window, cluster, f"{PROMOTE[1]} : Rollout {CANARY}", PROMOTE[2])
        pair(window, "Part des Pods", share(50, 75))
        window.see("Le Rollout ira ensuite jusqu'au bout sans attendre d'autre promotion.")
        send(window, CANARY, PROMOTE)
        wait_pods(cluster, CANARY, one=1, three=3)
        window.open_object("Rollouts", CANARY)
        window.see("En pause à l'étape 6 sur 6 : le Rollout reprendra tout seul", timeout=60)

    with window.step("abort it: the stable version takes everything back"):
        window.open_object("Rollouts", CANARY)
        window.see("version 1")
        ask(window, cluster, CANARY, ABORT)
        pair(window, "Version", "(^| )3 (→ )?1( |$)")
        pair(window, "Part des Pods", share(75, 0))
        window.see(
            "Les Pods de la nouvelle version sont remplacés par des Pods de la version stable.",
            "Le manifeste ne change pas : il demande toujours la nouvelle version.")
        give_up(window, cluster)
        assert waits(cluster, CANARY), "aborted by « Annuler »"
        ask(window, cluster, CANARY, ABORT)
        send(window, CANARY, ABORT)
        wait_pods(cluster, CANARY, one=4)
        assert read(cluster, CANARY)["status"]["abort"] is True
        window.see("Mise à jour abandonnée il y a", "Tout le trafic est revenu sur la version stable.")
        window.shot("an aborted Rollout")
        window.go("Rollouts")
        in_row(window, CANARY, "Degraded", "0")

    with window.step("try the same version again, from the sentence of the abort"):
        window.open_object("Rollouts", CANARY)
        # G9: the button is on the line of the actions, and under the sentence.
        window.click(RETRY[0], role="push button", nth=1)
        popup(window, cluster, f"{RETRY[1]} : Rollout {CANARY}", RETRY[2])
        pair(window, "Part des Pods", share(0, 25))
        window.see("La mise à jour recommence depuis le début, avec la même version.")
        send(window, CANARY, RETRY)
        wait_pods(cluster, CANARY, one=3, three=1)
        window.see("En pause à l'étape 2 sur 6", timeout=60)

    with window.step("held by its manifest: not to the end, but one step"):
        change(cluster, CANARY, {"paused": True})
        window.open_object("Rollouts", CANARY)
        window.click("Plus d'actions")
        window.click(FULL[0])
        window.see(f"spec.paused retient Rollout {NS}/{CANARY} : rien n'a été envoyé")
        assert "Action protégée" not in window.said()
        assert waits(cluster, CANARY), "promoted although the app refused"
        ask(window, cluster, CANARY, PROMOTE)
        send(window, CANARY, PROMOTE)
        wait_pods(cluster, CANARY, one=2, three=2)
        assert not read(cluster, CANARY)["spec"].get("paused"), "a promotion takes the pause away (G11)"
        window.see("En pause à l'étape 4 sur 6", timeout=60)

    with window.step("promote it to the end, without the steps left"):
        window.open_object("Rollouts", CANARY)
        window.see("En pause à l'étape 4 sur 6", timeout=60)
        ask(window, cluster, CANARY, FULL, folded=True)
        pair(window, "Étape", "(^| )4 (→ )?fin( |$)")
        pair(window, "Part des Pods", share(50, 100))
        window.see("La nouvelle version prendra tout le trafic dès que ses Pods seront prêts.",
                   "Les étapes et les pauses qui restent ne sont pas jouées.")
        send(window, CANARY, FULL)
        wait_pods(cluster, CANARY, three=4)
        healthy(cluster, CANARY)
        settled(window)
        window.see("Healthy", "version 3", "4 Pods prêts sur 4")
        for step in steps(window)[:-1]:
            assert "faite" in step, step

    with window.step("restart it: new Pods, the same version"):
        window.open_object("Rollouts", CANARY)
        before = pods(cluster, CANARY)
        restart = ("Redémarrer…", "Redémarrer", "Redémarrer", "Redémarrage demandé")
        title = f"Redémarrer Rollout {CANARY}"
        for yes in (False, True):
            window.click(restart[0], role="push button", whole=False)
            popup(window, cluster, title, restart[2])
            window.see("Les Pods sont remplacés par de nouveaux, avec la même version.")
            if not yes:
                give_up(window, cluster)
                assert not read(cluster, CANARY)["spec"].get("restartAt"), "restarted by « Annuler »"
        send(window, CANARY, restart)
        cluster.wait("the Pods are not new", lambda: len(pods(cluster, CANARY)) == 4
                     and not before.keys() & pods(cluster, CANARY).keys(), 120)
        wait_pods(cluster, CANARY, three=4)
        healthy(cluster, CANARY)
        settled(window)

    with window.step("the events of the Rollout tell what happened"):
        text = cluster.kubectl("-n", NS, "get", "events", "-o", "json",
                               "--field-selector", f"involvedObject.name={CANARY},involvedObject.kind=Rollout")
        reasons = {event["reason"] for event in json.loads(text)["items"]}
        assert reasons, "Argo Rollouts wrote no event"
        window.open_object("Rollouts", CANARY)
        tab_by_key(window, "e", "Événements")
        # D4: the tab draws every event. There are more than twenty by now, the first ones included.
        window.see(*sorted(reasons))
        # The pause is of the second that ends the step before it: what was said last is above.
        window.wait_for("the events are not the last first", lambda: above(
            window, "Rollout is paused (CanaryPauseStep)", "Rollout step 3/6 completed (setWeight: 50)"))


def analyses(window, cluster):
    with window.step("an analysis that fails stops a version"):
        # The page is open before: the analysis only runs for some seconds.
        window.open_object("Rollouts", CHECKED)
        change(cluster, CHECKED, {"template": template(CHECKED, "two")})
        window.see("Étape 2 sur 6 : une analyse vérifie la nouvelle version.", timeout=60)
        window.see("Abandonné à l'étape 2 sur 6", "l'analyse checks a échoué.", timeout=60)
        wait_pods(cluster, CHECKED, one=4)
        assert read(cluster, CHECKED)["status"]["abort"] is True
        assert "arrêt ici" in steps(window)[1], steps(window)

    with window.step("read the analysis that failed"):
        window.open_object("Rollouts", CHECKED)
        window.click("Voir l'analyse", role="push button")
        wait_runs(window, ("checks", "Échouée"))
        window.see("étape 2 · lancée", "answers", "1 mesure en échec sur 1, limite : 0",
                   "closed", "ne décide pas (dryRun)", "En erreur",
                   "Les valeurs mesurées et les arguments ne sont pas affichés")
        # The controller quotes the address: the app cuts what comes after the "?".
        window.see("127.0.0.1:1/value?…")
        assert WITNESS not in window.said()
        window.shot("an analysis that failed")

    with window.step("repair the check and try again, until an analysis that says neither yes nor no"):
        apply(cluster, checks(0))
        window.open_object("Rollouts", CHECKED)
        ask(window, cluster, CHECKED, RETRY)
        send(window, CHECKED, RETRY)
        window.see("L'analyse de l'étape 4 sur 6 n'a dit ni oui ni non : "
                   "le Rollout attend une promotion ou un abandon.", timeout=120)
        wait_pods(cluster, CHECKED, one=2, two=2)
        window.tab("Analyses")
        wait_runs(window, ("number", "Ni oui ni non"), ("checks", "Réussie"), ("checks", "Échouée"))
        # G10: `j` goes to the next analysis, and its metrics follow.
        window.key("j")
        window.see("answers")
        assert WITNESS not in window.said()

    with window.step("promote it past the analysis, then to the last step"):
        window.open_object("Rollouts", CHECKED)
        ask(window, cluster, CHECKED, FULL, folded=True)
        window.see("Les analyses qui restent ne sont pas jouées : plus rien ne vérifiera cette version.")
        give_up(window, cluster)
        assert waits(cluster, CHECKED), "promoted by « Annuler »"
        ask(window, cluster, CHECKED, PROMOTE)
        window.see("Le Rollout s'arrêtera de nouveau à l'étape 6, jusqu'à la prochaine promotion.")
        send(window, CHECKED, PROMOTE)
        wait_pods(cluster, CHECKED, one=1, two=3)
        window.see("En pause à l'étape 6 sur 6", timeout=60)
        ask(window, cluster, CHECKED, PROMOTE)
        window.see("C'est la dernière étape")
        send(window, CHECKED, PROMOTE)
        wait_pods(cluster, CHECKED, two=4)
        healthy(cluster, CHECKED)
        settled(window)
        window.see("version 2", "4 Pods prêts sur 4")


def blue_green(window, cluster):
    with window.step("a blue-green keeps the new version in preview"):
        change(cluster, BLUE, {"template": template(BLUE, "two")})
        wait_pods(cluster, BLUE, one=2, two=2)
        window.open_object("Rollouts", BLUE)
        window.see("La version 2 est prête en preview depuis", "elle attend une promotion.",
                   "Aucun trafic ne lui arrive encore par le Service actif.", "Preview", "Active", timeout=60)
        pair(window, "Stratégie", "^Blue-green$")
        assert "Étapes" not in window.said(), "a blue-green has no steps (G9)"
        window.shot("a blue-green in preview")
        assert sends_to(cluster, "active") == read(cluster, BLUE)["status"]["stableRS"]
        assert sends_to(cluster, "preview") == read(cluster, BLUE)["status"]["currentPodHash"]

    with window.step("promote the preview: the active Service switches"):
        two = read(cluster, BLUE)["status"]["currentPodHash"]
        window.open_object("Rollouts", BLUE)
        ask(window, cluster, BLUE, PROMOTE)
        window.see("Le Service actif bascule d'un coup : tout le trafic va vers la nouvelle version.")
        give_up(window, cluster)
        assert waits(cluster, BLUE) and sends_to(cluster, "active") != two, "switched by « Annuler »"
        ask(window, cluster, BLUE, PROMOTE)
        send(window, BLUE, PROMOTE)
        cluster.wait("the active Service did not switch", lambda: sends_to(cluster, "active") == two)
        healthy(cluster, BLUE)
        settled(window)

    with window.step("abort a preview, try it again, and promote it to the end"):
        two = sends_to(cluster, "active")
        change(cluster, BLUE, {"template": template(BLUE, "three")})
        window.open_object("Rollouts", BLUE)
        window.see("La version 3 est prête en preview depuis", timeout=90)
        three = read(cluster, BLUE)["status"]["currentPodHash"]
        ask(window, cluster, BLUE, ABORT)
        window.see("Le trafic ne change pas : il est resté sur la version active.")
        send(window, BLUE, ABORT)
        window.see("Mise à jour abandonnée il y a", timeout=60)
        assert sends_to(cluster, "active") == two, "an aborted preview has the traffic"
        ask(window, cluster, BLUE, RETRY)
        send(window, BLUE, RETRY)
        window.see("La version 3 est prête en preview depuis", timeout=60)
        ask(window, cluster, BLUE, FULL, folded=True)
        send(window, BLUE, FULL)
        cluster.wait("the active Service did not switch", lambda: sends_to(cluster, "active") == three)
        healthy(cluster, BLUE)
        settled(window)


def borrowed(window, cluster):
    with window.step("a Rollout whose Pods come from a Deployment follows it"):
        window.open_object("Rollouts", BORROWED)
        pair(window, "Modèle des Pods", "^Deployment source$")
        change(cluster, "source", {"template": template(BORROWED, "two")}, kind="deployment")
        wait_pods(cluster, BORROWED, one=1, two=1)
        window.see("En pause à l'étape 2 sur 2", timeout=60)
        ask(window, cluster, BORROWED, PROMOTE)
        window.see("C'est la dernière étape")
        send(window, BORROWED, PROMOTE)
        wait_pods(cluster, BORROWED, two=2)
        healthy(cluster, BORROWED)
        settled(window)


def slow(window, cluster):
    # Around the step: its picture is the one of a Rollout that is still there.
    try:
        with window.step("more Pods for a Rollout, which take their time: it counts the ready ones, its Service too"):
            # One Pod of three stays ready for as long as the pictures need, on a slow runner and on a fast one.
            waiting = rollout(SLOW, 1, {"canary": {"steps": [{"setWeight": 50}]}})
            waiting["spec"]["template"]["spec"]["containers"][0]["readinessProbe"] = {
                "exec": {"command": ["test", "-f", "/tmp/ready"]}, "periodSeconds": 1}
            apply(cluster, waiting, service(SLOW, SLOW))
            let_in(cluster, SLOW, 1)
            healthy(cluster, SLOW)
            change(cluster, SLOW, {"replicas": 3})
            wait_pods(cluster, SLOW, one=3)
            window.open_object("Rollouts", SLOW)
            window.see("Ses Pods arrivent : 1 prêt sur 3.", "1 Pod prêt sur 3", timeout=60)
            window.shot("a Rollout whose Pods come")
            window.open_object("Services", SLOW)
            window.see("Endpoints : 1 prêt sur 3")
            window.shot("a Service with one ready Pod of three")
            let_in(cluster, SLOW, 3)
            window.see("Endpoints : 3 prêts sur 3", timeout=60)
            window.shot("a Service with its three ready Pods")
            window.open_object("Rollouts", SLOW)
            settled(window)
            window.see("3 Pods prêts sur 3")
    finally:
        cluster.kubectl("-n", NS, "delete", f"{KIND}/{SLOW}", f"service/{SLOW}", "--ignore-not-found",
                        check=False)


def takes_turns(window, cluster):
    services = "ping", "pong"
    # Around the step: its picture and its text are those of a Service that is still there.
    try:
        with window.step("the two Services of a canary that take turns are in its links"):
            # No traffic router and no Pod: whatever Argo Rollouts makes of it, the manifest names the two.
            turns = {"pingPong": {"pingService": services[0], "pongService": services[1]}}
            apply(cluster, *(service(name, TURNS) for name in services), rollout(TURNS, 0, {"canary": turns}))
            window.go("Rollouts")
            in_row(window, TURNS, "Healthy", "0")
            # G9: without a router the weight is a share of its Pods, and it has none.
            row = cells(window, TURNS)
            assert row[4] == "—", f"the weight of a Rollout without a Pod: {row}"
            window.shot("a Rollout with no replica in the list")
            window.open_object("Rollouts", TURNS)
            for name in services:
                link = window.wait_for(f"no link to {name}", lambda one=name: window.find(one, role="link"), 60)
                assert link.tip == f"Ouvrir Service {name}", str(link)
            window.shot("the links of a Rollout with two Services")
            window.click("pong", role="link")
            window.wait_for("the link does not open the Service", lambda: window.object() == "pong")
    finally:
        cluster.kubectl("-n", NS, "delete", f"{KIND}/{TURNS}", *(f"service/{name}" for name in services),
                        "--ignore-not-found", check=False)


def held(window, cluster):
    # Around the step: its picture is the one of a Rollout that is still there.
    try:
        with window.step("a Rollout made with spec.paused says what holds it (G9)"):
            stopped = rollout(HELD, 1, {"canary": {"steps": [{"setWeight": 50}]}})
            stopped["spec"]["paused"] = True
            apply(cluster, stopped)
            cluster.wait("the controller does not say that it is paused",
                         lambda: read(cluster, HELD).get("status", {}).get("phase") == "Paused")
            window.go("Rollouts")
            in_row(window, HELD, "Paused")
            window.shot("a Rollout that its manifest holds, in the list")
            window.open_object("Rollouts", HELD)
            window.see("Le Rollout est mis en pause dans son manifeste (spec.paused) : "
                       "rien n'avance sans une promotion.")
    finally:
        cluster.kubectl("-n", NS, "delete", f"{KIND}/{HELD}", "--ignore-not-found", check=False)


def cut_off(window, cluster):
    """What stays of the analyses of a Rollout when the network goes."""
    def running():
        status = read(cluster, CHECKED)["status"].get("canary", {}).get("currentStepAnalysisRunStatus", {})
        return status.get("status") == "Running"

    with window.step("one more version, whose analysis runs for minutes"):
        apply(cluster, checks(0, seconds=600))
        change(cluster, CHECKED, {"template": template(CHECKED, "three")})
        cluster.wait("no analysis runs", running)

    with app_behind_relay(window, cluster, "offline", "open the app on a network that goes down") as (second, relay):
        with second.step("the network goes while an analysis runs: the analyses stay (G10)"):
            assert running(), "no analysis runs: this proves nothing"
            second.entry("Rollouts", timeout=60)
            second.open_object("Rollouts", CHECKED)
            second.tab("Analyses")

            def look():
                """The name and the end of each analysis."""
                return [(run.split()[0], next(end for end in ENDS if end in run)) for run in runs(second)]
            second.wait_for("the analysis that runs is not there", lambda: ("checks", "En cours") in look())
            before = look()
            relay.cut()
            # They are read every 10 s while one runs, and the app says that it is offline later than that.
            time.sleep(12)
            assert look() == before, f"{before}, and after the cut {look()}"
            second.see("Hors ligne · cache local", timeout=90)
            second.see("answers", "étape 2")
            assert look() == before, f"{before}, and offline {look()}"
