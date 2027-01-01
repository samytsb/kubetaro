"""The page "Conformité" with Gatekeeper 3.24: its templates, its constraints, and everything that changes one.

The rules are X11 to X20 of docs/behaviour.md, L8 for the popups, A3 for "Pourquoi". A rule of
Gatekeeper is two objects: a template makes a kind, and an object of this kind is the rule. The
samples are the ones of tests/kind/tools/samples-gatekeeper.yaml, moved to `kd-win-gatekeeper`.
"""

import json
import re
import subprocess

from policies_kyverno import (
    BAD_POD, BREAKS, EDITOR, MODELS, POPUP, REASON, RESPECTS, act, all_say, apply, ask_except, ask_mode, ask_restart,
    blocks_first, copied, delete_rule, dimmed_mode, drop_text, escape, first_rule, keep_modes, leave_namespace_out,
    listed, new_rule, open_rule, opened, patch, pod, refused_creation, refused_restart, removal, reread, restarted,
    rule, rules, samples, section, think_again, touched, tried, unfolded, write,
)
from policies_kyverno import deployment as workload

NAMESPACE = "kd-win-gatekeeper"
TEMPLATES = "constrainttemplates.templates.gatekeeper.sh"

# The rule of each model, and the kind that its template makes.
KINDS = {
    "require-app-label": "RequiredLabels",
    "require-image-tag": "PinnedImageTags",
    "require-requests": "ContainerRequests",
    "disallow-privileged": "NoPrivilegedContainers",
    "allowed-registries": "AllowedRegistries",
}
SAYS = {
    "require-app-label": "the label app.kubernetes.io/name is missing",
    "require-image-tag": "the image of main has no tag, or the tag latest",
    "require-requests": "main has no cpu request",
    "disallow-privileged": "main is privileged",
    "allowed-registries": "the image of main comes from another registry",
}
# The samples that the steps are about.
DENY, DRYRUN, WARN = "kd-it-deny", "kd-it-dryrun", "kd-it-warn"
SCOPED, RESPECTED = "kd-it-scoped", "kd-it-respected"
# The rule that most steps change: it is about Deployments, and `bare` breaks it.
LABEL = "require-app-label"
LEFT_OUT = ["kube-system", "gatekeeper-system"]
NOT_ALL = "Gatekeeper ne liste qu'une partie des violations de chaque règle : des objets peuvent manquer."


# --- the cluster ------------------------------------------------------------------------------


def resource(kind):
    """The rules of a kind, as kubectl names them. The template has the same name, without its group."""
    return f"{kind.lower()}.constraints.gatekeeper.sh"


def mode(cluster, name):
    """The mode of the rule that a model made, as Gatekeeper writes it."""
    return cluster.get(resource(KINDS[name]), name)["spec"]["enforcementAction"]


def set_mode(cluster, name, action):
    patch(cluster, resource(KINDS[name]), name, {"enforcementAction": action})


def served(cluster, kind):
    """The template made its kind, and the API server knows it."""
    def made():
        found = cluster.get(TEMPLATES, kind.lower())
        return found and found.get("status", {}).get("created")
    cluster.wait(f"the template makes no kind {kind}", made)
    cluster.kubectl("wait", "--for=condition=Established", f"crd/{resource(kind)}", "--timeout=60s")


def left_out(cluster):
    """The namespaces that the rule leaves out, and the reason written for ours."""
    found = cluster.get(resource(KINDS[LABEL]), LABEL)
    annotations = found["metadata"].get("annotations", {})
    return found["spec"]["match"]["excludedNamespaces"], annotations.get(f"exception.kubetaro/{NAMESPACE}")


def prepare(cluster):
    """What breaks the rules comes first: the first audit of a rule then sees everything."""
    cluster.kubectl("create", "namespace", NAMESPACE)
    own = samples("samples-gatekeeper.yaml", NAMESPACE)
    # Gatekeeper lists 20 violations of a rule at most: one rule has more.
    maps = [{"apiVersion": "v1", "kind": "ConfigMap", "metadata": {"name": f"nobody-{at}"}} for at in range(25)]
    cluster.apply(json.dumps({"apiVersion": "v1", "kind": "List", "items": [*maps, BAD_POD]}), NAMESPACE)
    apply(cluster, own["bare"])
    for name in ("kditlabels", "kditreplicas"):
        apply(cluster, own[name])
    for kind in ("KdItLabels", "KdItReplicas"):
        served(cluster, kind)
    for name in (DENY, DRYRUN, WARN, SCOPED, RESPECTED):
        apply(cluster, own[name])


# --- the window -------------------------------------------------------------------------------


def reopen(window):
    """Quits the app and opens it again, as it was opened."""
    window.app.terminate()
    try:
        window.app.wait(20)
    except subprocess.TimeoutExpired:
        window.app.kill()
        window.app.wait()
    log = open(window.out / "app-again.txt", "a")  # noqa: SIM115: it lives as long as the app
    window.app = subprocess.Popen(window.app.args, stdout=log, stderr=subprocess.STDOUT)
    window.ready()


# --- the scenario -----------------------------------------------------------------------------


def play(window, cluster):
    with window.step("open Conformité with Gatekeeper and no rule: both tabs say it (X11, X12)"):
        assert not cluster.kubectl("get", TEMPLATES, "-o", "name"), "this cluster has templates already"
        window.go("Conformité")
        window.see("Aucune règle ici pour l'instant", timeout=60)
        window.see(re.compile(r"0 règles? de Gatekeeper 3\.24\."))
        window.see("Gatekeeper compte des violations, pas des objets.",
                   "Les ValidatingAdmissionPolicy de Kubernetes ne sont pas montrées.")
        assert "Kyverno" not in window.said(), "a word about a tool that is not there"
        window.shot("no rule yet")
        rules(window, "Qui les enfreint")
        window.see("Aucun rapport ne dit que quelque chose ici enfreint une règle")
        assert "Kyverno" not in window.said(), "a word about a tool that is not there"

    for name, model in MODELS.items():
        kind = KINDS[name]
        template = kind.lower()
        with window.step(f"make the template of the model {model!r} (X18)"):
            shown = write(window, model, "ConstraintTemplate", template, "Son modèle s'ouvre d'abord")
            if name == LABEL:
                shown = think_again(window, shown, f"Créer ConstraintTemplate {template}", f"name: {template}")
                assert cluster.get(TEMPLATES, template) is None, "Annuler creates the template"
            window.press("Créer", within=shown)
            window.see(f"Créé : ConstraintTemplate {template}")
            served(cluster, kind)

    # This step and the one after the samples play a bug seen in the code: the app asks the cluster
    # for its kinds once, when it connects. It never learns of the kind that a template just made.
    with window.step("the same model then opens the rule itself (X18)"):
        rules(window)
        window.see("Aucune règle ici pour l'instant")
        form = new_rule(window)
        window.click(MODELS[LABEL], role="radio button", whole=False, within=form)
        window.popup("Nouvelle règle", "Son modèle est déjà dans le cluster : la règle elle-même s'ouvre.")
        escape(window, "Nouvelle règle")

    with window.step("templates, rules and workloads come from elsewhere"):
        prepare(cluster)

    with window.step("a rule of a kind made since the app opened shows when the rules are read again (X11)"):
        rules(window)
        reread(window, "the page does not have the new rules", lambda: all_say(window, [DENY, DRYRUN, WARN]), 20)

    with window.step("quit the app and open it again: every rule is there, with its mode (X11, X16)"):
        reopen(window)
        rules(window)
        window.wait_for("the page does not have the rules", lambda: all_say(window, [DENY, RESPECTED], "Bloque"), 60)
        for name, shown in ((DRYRUN, "Observe"), (WARN, "Avertit"), (SCOPED, "Avertit en partie")):
            assert rule(window, name, shown, "Gatekeeper"), f"{name} does not say {shown}"

    for name, model in MODELS.items():
        kind = KINDS[name]
        with window.step(f"make a rule from the model {model!r}, now that its template is there (X18)"):
            shown = write(window, model, kind, name, "Son modèle est déjà dans le cluster")
            assert cluster.get(resource(kind), name) is None, "the rule is there before the button"
            window.press("Créer", within=shown)
            window.see(f"Créé : {kind} {name}")
            assert mode(cluster, name) == "dryrun", mode(cluster, name)
            window.wait_for("the new rule is not in the list", lambda: rule(window, name, "Observe"), 60)

    with window.step("the models refuse nothing while they observe, then exactly what they say (X16, X18)"):
        for name, thing in BREAKS.items():
            assert tried(cluster, thing, NAMESPACE) == "", f"{name} refuses while it observes"
        try:
            for name in MODELS:
                set_mode(cluster, name, "deny")
            for name, thing in BREAKS.items():
                cluster.wait(f"{name} does not refuse what breaks it", lambda one=thing, why=f"[{name}] {SAYS[name]}": (
                    why in tried(cluster, one, NAMESPACE)))
            for thing in RESPECTS:
                assert tried(cluster, thing, NAMESPACE) == "", "what respects the rules is refused"
            rules(window)
            reread(window, "the page does not say that the models block",
                   lambda: all_say(window, MODELS, "Bloque"), 60)
        finally:
            for name in MODELS:
                set_mode(cluster, name, "dryrun")

    with window.step("a rule with a mode for each place: its mode is not changed here (X16)"):
        open_rule(window, SCOPED)
        dimmed_mode(window, "Elle a un mode par endroit d'où elle s'applique : son YAML dit lequel.")

    with window.step("create an object that a rule refuses, then leave with Annuler (L8)"):
        refused_creation(window, cluster, NAMESPACE, "gatekeeper", f"[{DENY}] the object must have the labels")
        window.shot("a creation that a rule refuses")
        window.press("Annuler", within=window.popup(EDITOR))
        drop_text(window)

    with window.step("read which rules are broken after the audit, in violations (X12)"):
        rules(window)
        broken = [*MODELS, DRYRUN, WARN]

        def audited():
            rows = listed(window)
            return (all(section(rows, name).startswith("Pas respectées") for name in broken)
                    and section(rows, RESPECTED).startswith("Respectées") and rows)
        rows = reread(window, "the audit does not say that these rules are broken", audited)
        blocks_first(rows)
        total = cluster.get(resource("KdItLabels"), DRYRUN)["status"]["totalViolations"]
        assert total > 20, f"the audit only finds {total} ConfigMaps"
        assert rule(window, DRYRUN, f"{total} violations", "20 listées"), "the row does not say that the list is cut"
        assert rule(window, WARN, "1 violation", "bare"), "the row does not name the only workload"
        assert rule(window, "disallow-privileged", "bad"), "the privileged Pod is not in the row"

    with window.step("keep the rules that block, that warn, that observe (X11)"):
        keep_modes(window, DENY, WARN, DRYRUN)

    with window.step("copy what the filter keeps (X20)"):
        rules(window)
        window.click("Avertissent", role="toggle button")
        text = copied(window)
        assert f"- [ ] `{WARN}`" in text and f"`{DRYRUN}`" not in text, "the copy forgets the filter"
        assert f"Deployment `{NAMESPACE}/bare`" in text, "the copy does not say who breaks the rule"

    with window.step("read a rule: its violations, the namespaces it leaves out, its YAML (X13)"):
        open_rule(window, LABEL)
        window.see(re.compile(r"\d+ violations? au dernier audit\. Elle observe : rien n'est refusé\."), timeout=60)
        window.see("Ce que dit Gatekeeper", SAYS[LABEL], "Ce qu'elle vise", "tous, sauf ", *LEFT_OUT,
                   # Those of the model have no reason.
                   "Personne n'a écrit pourquoi.")
        window.shot("a rule of Gatekeeper")
        window.tab("YAML")
        window.see("enforcementAction")

    with window.step("a workload that breaks a rule twice: the page says both (X13)"):
        open_rule(window, "require-requests")
        window.see(SAYS["require-requests"], "main has no memory request")

    with window.step("a rule with more violations than Gatekeeper lists: the last line of the table says it (X13)"):
        open_rule(window, DRYRUN)
        window.see(NOT_ALL, "Ne la respectent pas", timeout=60)
        assert len(window.rows()) == 20, f"the table has {len(window.rows())} rows"
        # A click on the words does nothing. It brings them in sight.
        window.click(re.compile("^" + re.escape(NOT_ALL[:40])), role="paragraph")
        assert window.object() == DRYRUN, "the last line of the table opens something"

    with window.step("who has to fix what: a workload, its rules, then its page (X12, X14)"):
        rules(window, "Qui les enfreint")
        window.see(NOT_ALL)
        unfolded(window, "bare")
        window.see(SAYS[LABEL], "at least 2 replicas are needed")
        first_rule(window, "bare")
        window.click("Ouvrir le Deployment", role="push button")
        opened(window, "bare")
        assert window.heading() == "Deployments", window.heading()

    with window.step("the page of this workload does not wait for reports that no tool writes here (X1, X9)"):
        unfolded(window, "bare")
        window.click("Ouvrir le Deployment", role="push button")
        opened(window, "bare")
        window.gone("Lecture des rapports…", timeout=30)

    named = f"{KINDS[LABEL]} {LABEL}"
    with window.step("make a rule block: Escape changes nothing, the button does (X16)"):
        block = (f"Passer en mode « Bloque » : {named}", "Observe → Bloque", "Ce qui tourne continue de tourner.",
                 "au dernier audit", "bare")
        open_rule(window, LABEL)
        ask_mode(window, "Bloquer…", *block)
        window.shot("the popup of a rule that will block")
        escape(window)
        assert mode(cluster, LABEL) == "dryrun", "the rule blocks before the button"
        window.press("Bloquer", within=ask_mode(window, "Bloquer…", *block))
        window.see(f"Elle bloque maintenant : {named}")
        assert mode(cluster, LABEL) == "deny", mode(cluster, LABEL)
        window.see("Elle bloque : ce qui ne la respecte pas est refusé.", timeout=60)

    with window.step("restart a workload that a rule refuses: the page says which one (L8)"):
        set_mode(cluster, LABEL, "deny")
        cluster.wait("the rule does not refuse", lambda: SAYS[LABEL] in touched(cluster, NAMESPACE))
        refused_restart(window, cluster, NAMESPACE, LABEL, SAYS[LABEL])

    with window.step("make the rule observe again: the same restart goes (X16)"):
        set_mode(cluster, LABEL, "deny")
        rules(window)
        reread(window, "the page does not say that the rule blocks", lambda: rule(window, LABEL, "Bloque"), 60)
        open_rule(window, LABEL)
        shown = ask_mode(window, "Observer…", f"Passer en mode « Observe » : {named}", "Bloque → Observe",
                         "Rien n'est refusé : ce qui ne la respecte pas est seulement noté.")
        window.press("Observer", within=shown)
        window.see(f"Elle observe maintenant : {named}")
        assert mode(cluster, LABEL) == "dryrun", mode(cluster, LABEL)
        cluster.wait("the rule still refuses", lambda: touched(cluster, NAMESPACE) == "")
        window.press("Redémarrer", within=ask_restart(window))
        window.see("Redémarrage demandé : Deployment bare")
        assert restarted(cluster, NAMESPACE), "nothing restarts"

    with window.step("a Pod that is gone since the audit is said by its workload (X13, X14)"):
        name = "require-requests"

        def audit():
            return cluster.get(resource(KINDS[name]), name)["status"]

        def pods():
            return cluster.kubectl("-n", NAMESPACE, "get", "pods", "-l", "app=bare",
                                   "-o", "jsonpath={.items[*].metadata.name}").split()

        def said():
            return [row for title, row in listed(window) if title.startswith(NAMESPACE) and row.startswith("bare")]

        last = audit()["auditTimestamp"]
        # The restart comes right after an audit. The next one is a minute later: until then the list of
        # Gatekeeper has the Pod from before.
        cluster.wait("no audit comes", lambda: audit()["auditTimestamp"] != last and len(pods()) == 1, 150)
        [old] = pods()
        cluster.kubectl("-n", NAMESPACE, "rollout", "restart", "deployment/bare")
        cluster.wait("the Pod from before stays", lambda: (now := pods()) and old not in now)
        rules(window, "Qui les enfreint")
        rows = reread(window, "no row says that bare breaks the rule", lambda: any(
            name in row for row in said()) and said(), 60)
        assert len(rows) == 1 and re.match(r"bare\s?Deployment", rows[0]), rows
        unfolded(window, "bare")
        # The line of the rule is under the bottom of the window: a click on its words does nothing else
        # than bring them in sight.
        window.click(re.compile("^main has no memory request"), role="table cell")
        window.shot("a Pod that is gone, under its workload")
        open_rule(window, name)
        window.see("Ne la respectent pas")
        names = [node.name for node in window.nodes() if node.role == "push button" and node.name.startswith("bare")]
        assert names == ["bare"], names
        assert old in json.dumps(audit()), "an audit came meanwhile: this proves nothing"

    title = f"Faire une exception : {named}"
    only = "Gatekeeper ne sait écarter que des namespaces entiers."

    def ask_out():
        """The two steps that leave the namespace out: the form with its reason, then the popup."""
        act(window, "Faire une exception…")
        window.popup(title, only)
        leave_namespace_out(window, NAMESPACE, REASON)
        return window.popup(POPUP, title, REASON, f"La règle ne s'appliquera plus à rien dans {NAMESPACE}")

    with window.step("leave a namespace out of a rule that blocks: a reason, two steps, Annuler does nothing (X17)"):
        set_mode(cluster, LABEL, "deny")
        cluster.wait("the rule does not refuse", lambda: SAYS[LABEL] in touched(cluster, NAMESPACE))
        open_rule(window, LABEL)
        window.press("Annuler", within=ask_out())
        window.closed(POPUP)
        assert left_out(cluster) == (LEFT_OUT, None), left_out(cluster)
        window.press("Faire l'exception", within=ask_out())
        window.see(f"Exception faite : {named}")
        assert left_out(cluster) == ([*LEFT_OUT, NAMESPACE], REASON), left_out(cluster)
        window.see(f"« {REASON} »", timeout=60)
        cluster.wait("the rule still refuses", lambda: touched(cluster, NAMESPACE) == "")

    with window.step("put the namespace back: the rule applies again (X17)"):
        try:
            open_rule(window, LABEL)
            window.click(removal(window, REASON))
            shown = window.popup(POPUP, f"Retirer une exception : {named}",
                                 f"La règle s'applique de nouveau dans {NAMESPACE}.")
            window.press("Retirer", within=shown)
            window.see(f"Exception retirée : {named}")
            assert left_out(cluster) == (LEFT_OUT, None), left_out(cluster)
            window.gone(f"« {REASON} »", timeout=60)
            cluster.wait("the rule does not apply again", lambda: SAYS[LABEL] in touched(cluster, NAMESPACE))
        finally:
            set_mode(cluster, LABEL, "dryrun")

    whole = f"Faire une exception : KdItReplicas {WARN}"
    with window.step("from a workload and its rules, only its whole namespace can be left out (X17)"):
        ask_except(window, WARN)
        form = window.popup(whole, only)
        picked = window.find(f"Tout le namespace {NAMESPACE}", role="radio button", whole=False, within=form)
        assert picked and "checked" in picked.states, "the form is not about the namespace"
        assert window.find("Deployment bare", role="radio button", whole=False, within=form) is None, (
            "the form offers an exception that Gatekeeper cannot make")
        escape(window, whole)
        kept = cluster.get(resource("KdItReplicas"), WARN)["spec"]["match"]
        assert "excludedNamespaces" not in kept, kept

    with window.step("the page of a rule has the same button at the end of the row of a workload (X17)"):
        open_rule(window, WARN)
        window.click("Exception…", role="push button")
        window.popup(whole, only)
        escape(window, whole)

    with window.step("a rule keeps the Pods of a workload from coming: Pourquoi names it and opens it (A3, X13)"):
        name = "require-requests"
        hungry = workload("hungry", {"app.kubernetes.io/name": "hungry"})
        hungry["spec"]["template"]["spec"] = pod("hungry", resources={})["spec"]
        try:
            set_mode(cluster, name, "deny")
            cluster.wait("the rule does not refuse",
                         lambda: SAYS[name] in tried(cluster, BREAKS[name], NAMESPACE))
            # What was read of the rules answers for some minutes: the page would say that this one observes.
            rules(window)
            reread(window, "the page does not say that the rule blocks", lambda: rule(window, name, "Bloque"), 60)
            cluster.apply(json.dumps(hungry), NAMESPACE)
            cluster.wait("its Pods are not refused", lambda: any(
                one["type"] == "ReplicaFailure" and SAYS[name] in one["message"]
                for one in cluster.get("deployment", "hungry", NAMESPACE).get("status", {}).get("conditions", [])))
            window.open_object("Deployments", "hungry", "Pourquoi")
            window.see(re.compile(rf"ne peut pas créer ses Pods\s?: la règle\s?{name}\s?les refuse"), timeout=60)
            window.see("Cette règle refuse les Pods avant qu'ils existent")
            window.shot("why the Pods do not come")
            window.click("Ouvrir la règle", role="push button")
            opened(window, name)
            assert window.heading() == "Conformité", window.heading()
            window.see("Elle bloque : ce qui ne la respecte pas est refusé.")
            # The rule observes again before the picture of the end.
            window.shot("the rule that keeps the Pods from coming")
        finally:
            cluster.kubectl("-n", NAMESPACE, "delete", "deployment", "hungry", "--ignore-not-found")
            set_mode(cluster, name, "dryrun")

    with window.step("delete a rule: Escape leaves it, the button takes it away, its template stays (X15, L8)"):
        kind = KINDS["allowed-registries"]
        delete_rule(window, cluster, kind, resource(kind), "allowed-registries")
        assert cluster.get(TEMPLATES, kind.lower()), "the template went with the rule"
