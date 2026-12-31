"""The page "Conformité" with Kyverno 1.19: its rules, who breaks them, and everything that changes one.

The rules are X11 to X20 of docs/behaviour.md, L8 for the popups. The policies are the ones of
tests/kind/tools/samples-kyverno*.yaml, moved to `kd-win-policies`, and the models of "Nouvelle
règle". `policies_gatekeeper.py` takes its helpers here.
"""

import json
import re
import time

from cluster import BUSYBOX, KIND
from second import opened_offline
from window import GUARD, Failed, clipboard, flat, put_clipboard

NAMESPACE = "kd-win-policies"
VALIDATING = "validatingpolicies.policies.kyverno.io"
CLUSTER_POLICIES = "clusterpolicies.kyverno.io"
EXCEPTIONS = "policyexceptions.policies.kyverno.io"
REPORTS = "policyreports.wgpolicyk8s.io"

# The samples that the steps are about.
TEAM, DENY, WARN = "kd-it-new-team", "kd-it-new-deny", "kd-it-new-warn"
ERROR, MUTATE, MIXED = "kd-it-new-error", "kd-it-new-mutate", "kd-it-old-mixed"
NO_TEAM = "The label team is missing."
REASON = "Its team is not known yet"

# The title of the popup of every action on one object (L8).
POPUP = "Action protégée sur kind-kd-it"
EDITOR = "Créer depuis un YAML"
FOLD = "Modifient ou créent des objets"
OTHERS = "Règles d'autres outils"

# The five models of "Nouvelle règle": what the form calls them, and the rule each one makes.
MODELS = {
    "require-app-label": "Un label obligatoire",
    "require-image-tag": "Un tag d'image fixe",
    "require-requests": "CPU et mémoire demandés",
    "disallow-privileged": "Pas de conteneur privilégié",
    "allowed-registries": "Des registres connus",
}
# What each rule says when it refuses.
SAYS = {
    "require-app-label": "The label app.kubernetes.io/name is missing.",
    "require-image-tag": "An image has no tag",
    "require-requests": "A container has no CPU request or no memory request.",
    "disallow-privileged": "A container is privileged.",
    "allowed-registries": "An image comes from another registry.",
}


# --- objects that break one rule each ---------------------------------------------------------


def pod(name, image="registry.example.com/app:1.0", **more):
    """A Pod that respects the five models, but for what `more` changes in its container."""
    container = {
        "name": "main", "image": image, "imagePullPolicy": "Never",
        "resources": {"requests": {"cpu": "10m", "memory": "16Mi"}},
    } | more
    return {
        "apiVersion": "v1", "kind": "Pod", "metadata": {"name": name},
        "spec": {"terminationGracePeriodSeconds": 0, "containers": [container]},
    }


def deployment(name, labels):
    template = {"metadata": {"labels": {"app": name}}, "spec": pod(name)["spec"]}
    return {
        "apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": name, "labels": labels},
        "spec": {"selector": {"matchLabels": {"app": name}}, "template": template},
    }


PRIVILEGED = {"securityContext": {"privileged": True}}
RESPECTS = [pod("good"), deployment("good", {"app.kubernetes.io/name": "good"})]
BREAKS = {
    "require-app-label": deployment("no-label", {}),
    "require-image-tag": pod("no-tag", "registry.example.com/app"),
    "require-requests": pod("no-requests", resources={}),
    "disallow-privileged": pod("privileged", **PRIVILEGED),
    "allowed-registries": pod("elsewhere", "docker.io/library/app:1.0"),
}
# It breaks all the models about Pods at once. Its image is not there: it never runs.
BAD_POD = pod("bad", "busybox", resources={}, **PRIVILEGED)


# --- the cluster ------------------------------------------------------------------------------


def samples(file, namespace):
    """The objects of a file of tests/kind/tools, by name, with `namespace` in the place of theirs."""
    text = (KIND / "tools" / file).read_text()
    text = text.replace("kd-it-samples", namespace).replace("__KD_IT_BUSYBOX_IMAGE__", BUSYBOX)
    documents = re.split(r"^---$", text, flags=re.M)
    return {re.search(r"^  name: (\S+)", one, re.M).group(1): one for one in documents}


def apply(cluster, text):
    """Applies one object. An engine that learns of a new kind, or of a new right, refuses at first."""
    for last in (False, False, True):
        try:
            return cluster.apply(text)
        except Failed:
            if last:
                raise
            time.sleep(8)


def refusal(cluster, *arguments, text=None):
    """What the cluster answers when it refuses, on one line; "" when it accepts."""
    try:
        cluster.kubectl(*arguments, text=text)
    except Failed as error:
        return flat(str(error))
    return ""


def tried(cluster, thing, namespace):
    """The refusal of the creation of `thing`. A dry run: the engines look at it, nothing is made."""
    return refusal(cluster, "-n", namespace, "create", "--dry-run=server", "-f", "-", text=json.dumps(thing))


def touched(cluster, namespace, name="bare"):
    """The refusal of a change of the Deployment `name`, as a restart would be. A dry run too."""
    return refusal(cluster, "-n", namespace, "annotate", f"deployment/{name}", "kd-win.test/touched=yes",
                   "--overwrite", "--dry-run=server")


def restarted(cluster, namespace, name="bare"):
    """A restart was written in the Deployment `name`."""
    template = cluster.get("deployment", name, namespace)["spec"]["template"]["metadata"]
    return "kubectl.kubernetes.io/restartedAt" in template.get("annotations", {})


def patch(cluster, kind, name, spec):
    cluster.kubectl("patch", kind, name, "--type=merge", "-p", json.dumps({"spec": spec}))


def written(name, policy, namespace=NAMESPACE, **more):
    """A PolicyException that somebody wrote by hand: neither a reason, nor the condition the app writes."""
    return json.dumps({
        "apiVersion": "policies.kyverno.io/v1", "kind": "PolicyException",
        "metadata": {"name": name, "namespace": namespace},
        "spec": {"policyRefs": [{"kind": "ValidatingPolicy", "name": policy}], **more},
    })


def modes(cluster, name):
    """The mode of a ValidatingPolicy, as Kyverno writes it."""
    found = cluster.get(VALIDATING, name)
    return found and found["spec"]["validationActions"]


def reported(cluster, policy, name="bare"):
    """What the reports of Kyverno say of the Deployment `name` for one policy: "fail", "skip"… or None."""
    for report in json.loads(cluster.kubectl("-n", NAMESPACE, "get", REPORTS, "-o", "json"))["items"]:
        about = report.get("scope") or {}
        if (about.get("kind"), about.get("name")) == ("Deployment", name):
            return next((one["result"] for one in report.get("results") or [] if one["policy"] == policy), None)
    return None


def in_reports(cluster, policy):
    """A report of the namespace has a result for this policy, there or deleted."""
    found = json.loads(cluster.kubectl("-n", NAMESPACE, "get", REPORTS, "-o", "json"))["items"]
    return any(one["policy"] == policy for report in found for one in report.get("results") or [])


def left_out(cluster, policy, exception):
    """The Deployments that the reports of Kyverno leave out of `policy` for this exception."""
    found = json.loads(cluster.kubectl("-n", NAMESPACE, "get", REPORTS, "-o", "json"))["items"]
    return {report["scope"]["name"] for report in found for one in report.get("results") or []
            if (one["policy"], one["result"]) == (policy, "skip") and exception in json.dumps(one)}


# --- the window -------------------------------------------------------------------------------


def rules(window, tab="Règles"):
    """The list of the page, on one of its tabs, with every mode."""
    if window.heading() != "Conformité":
        window.go("Conformité")

    def settled():
        """One reading says what is left to click: a rule that is open, another tab, a filter."""
        nodes = [node for node in window.nodes() if node.shown()]
        back = next((node for node in nodes if (node.role, node.name) == ("push button", "Retour")), None)
        own = next((node for node in nodes if node.role == "page tab" and node.name.startswith(tab)), None)
        every = next((node for node in nodes if (node.role, node.name) == ("toggle button", "Toutes")), None)
        if back:
            window.click(back)
        elif own and "selected" not in own.states:
            window.click(own)
        elif every and "pressed" not in every.states:
            window.click(every)
        else:
            return own and every
    window.wait_for(f"the tab {tab!r} does not show", settled, 60)


def tab_open(window, name):
    own = window.find(name, role="page tab", whole=False)
    return own is not None and "selected" in own.states


def reread(window, what, look, timeout=240):
    """Reads the rules again until `look` is true: the engines take minutes to write what they saw."""
    def again():
        button = window.find("Relire les règles", role="push button", whole=False)
        return button if button and "disabled" not in button.states else None
    end = time.time() + timeout
    while True:
        window.click(window.wait_for("the rules are never read", again, 60))
        window.wait_for("the rules are never read", again, 60)
        found = look()
        if found:
            return found
        if time.time() > end:
            raise Failed(f"after {timeout} s: {what}")
        time.sleep(3)


def named(name):
    """The name of a rule in a row, where its title comes right after it. Not the start of a longer one."""
    return re.compile(rf"{re.escape(name)}(?![a-z0-9.-])")


def listed(window):
    """The rules of the list in order: the title they are under, and what their row says."""
    title, found = "", []
    for node in window.nodes():
        if node.role == "heading":
            title = node.name
        elif node.role == "list item" and node.shown():
            found.append((title, node.said()))
    return found


def all_say(window, names, *texts):
    """Each of the rules `names` has a row, which says each of `texts`."""
    rows = [said for _, said in listed(window)]
    return all(any(named(name).search(said) and all(text in said for text in texts) for said in rows)
               for name in names)


def section(listing, name):
    """The title that the rule `name` is under (X12)."""
    return next((title for title, said in listing if named(name).search(said)), "")


def blocks_first(listing):
    """What blocks is the first of what is broken, then what warns, then what observes (X12)."""
    order = ["Bloque", "Avertit", "Observe"]
    ranks = [next(at for at, mode in enumerate(order) if said.startswith(mode))
             for title, said in listing if title.startswith("Pas respectées")]
    assert ranks and ranks == sorted(ranks), f"the order is {ranks}"


def keep_modes(window, blocks, warns, observes):
    """Each filter of the modes keeps its rule and hides the others; "Toutes" brings them back (X11)."""
    rules(window)
    own = {"Bloquent": blocks, "Avertissent": warns, "Observent": observes}
    for label, name in own.items():
        window.click(label, role="toggle button")
        others = [other for other in own.values() if other != name]
        window.wait_for(f"{label!r} does not keep {name} alone", lambda kept=name, gone=others: (
            all_say(window, [kept]) and not any(all_say(window, [other]) for other in gone)))
    window.click("Toutes", role="toggle button")
    window.wait_for("the filter stays", lambda: all_say(window, own.values()))


def copied(window):
    """The Markdown of the page, by its button (X20)."""
    put_clipboard("")
    window.click("Copier en Markdown", role="push button", whole=False)
    window.see("Copié dans le presse-papiers")
    text = clipboard()
    assert text.startswith("# Conformité: Règles"), f"the clipboard has {text[:200]!r}"
    return text


def dimmed_mode(window, why):
    """The mode of the rule that is open cannot be changed, and its button says `why` (X16)."""
    button = action(window, "Changer le mode")
    assert "disabled" in button.states, "its mode can be changed"
    assert why in f"{button.tip} {window.said()}", f"no reason: {button.tip!r}"


def rule(window, name, *texts):
    """The row of the rule `name`, when it also says each of `texts`. None: there is no such row."""
    for node in window.nodes():
        if node.role == "list item" and node.shown():
            said = node.said()
            if named(name).search(said) and all(text in said for text in texts):
                return node
    return None


def unfolded(window, name):
    """The row of the Deployment `name` in "Qui les enfreint", opened on the rules it breaks (X14)."""
    rules(window, "Qui les enfreint")
    row = window.wait_for(f"{name} is not in the list", lambda: next(
        (node for node in window.nodes() if node.role == "list item"
         and re.search(rf"(^|\s){re.escape(name)}\s?Deployment", node.said())), None))
    if window.find("Ouvrir le Deployment", role="push button") is None:
        window.click(row)


def first_rule(window, name):
    """j goes from the row of a workload, unfolded, to the first rule it breaks, and Enter opens that one.
    Then the same row again, unfolded (X11, X14)."""
    unfolded(window, name)
    window.key("ctrl+2", "j")
    window.shot("the name of a rule, reached with j")
    window.key("Return")
    window.wait_for("Enter opens no rule", window.object)
    assert window.heading() == "Conformité", window.heading()
    unfolded(window, name)


def ask_except(window, name, workload="bare"):
    """The "Exception…" of the rule `name`, among the rules that a Deployment breaks (X14, X17)."""
    unfolded(window, workload)

    def look():
        for row in window.nodes():
            if row.role == "table row" and any(node.name == name for node in row.all()):
                return next((node for node in row.all() if node.name == "Exception…"), None)
        return None
    window.click(window.wait_for(f"no exception of {name} for {workload}", look))


def opened(window, name):
    """The page of an object is there."""
    window.wait_for(f"the page of {name!r} does not open", lambda: window.object() == name)
    time.sleep(GUARD)


def open_rule(window, name):
    rules(window)
    window.click(window.wait_for(f"no rule {name!r} in the list", lambda: rule(window, name), 60))
    opened(window, name)


def action(window, label):
    """An action of the page of an object: on its line, or under "⋯" when the line is too short."""
    found = window.find(label, whole=False)
    if found is None:
        window.click("Plus d'actions", role="push button")
        found = window.wait_for(f"no action {label!r}", lambda: window.find(label, whole=False))
    return found


def act(window, label):
    found = action(window, label)
    assert "disabled" not in found.states, f"{label!r} is dimmed: {found.tip}"
    window.click(found)


def escape(window, title=POPUP):
    window.key("Escape")
    window.closed(title)


def field(window, own_id):
    """A field, by its id: its name is the one of a label beside it."""
    return window.wait_for(f"no field #{own_id}", lambda: next(
        (node for node in window.nodes() if node.id == own_id and node.shown()), None))


def paste_yaml(window, text):
    """Puts `text` in the editor of a creation, as somebody who copied it elsewhere."""
    put_clipboard(text)
    window.click(field(window, "create-yaml"))
    window.key("ctrl+a", "ctrl+v")
    window.wait_for("the text is not in the field", lambda: flat(text) in field(window, "create-yaml").value)


def drop_text(window):
    """The question of the editor of a creation when somebody leaves it: its text is dropped (L8)."""
    window.press("Abandonner", within=window.popup("Abandonner ce texte ?"))
    window.closed(EDITOR)


def new_rule(window):
    """The form of "Nouvelle règle" (X18)."""
    rules(window)
    window.click("Nouvelle règle…", role="push button")
    return window.popup("Nouvelle règle")


def write(window, model, kind, name, note):
    """A model of the form, its YAML, then the popup that names what is about to be created."""
    form = new_rule(window)
    window.click(model, role="radio button", whole=False, within=form)
    window.popup("Nouvelle règle", note)
    window.press("Ouvrir le YAML", within=form)
    editor = window.popup(EDITOR)
    text = field(window, "create-yaml").value
    assert f"kind: {kind} metadata: name: {name}" in text, text
    window.press("Vérifier…", within=editor)
    return window.popup(f"Créer {kind} {name}")


def think_again(window, shown, title, text):
    """The popup of a creation: "Annuler" goes back to the text (L8), which is then checked again."""
    window.press("Annuler", within=shown)
    window.closed(title)
    assert text in field(window, "create-yaml").value, "Annuler loses the text"
    window.press("Vérifier…", within=window.popup(EDITOR))
    return window.popup(title)


def ask_mode(window, label, *facts):
    """The popup of another mode for the rule that is open (X16)."""
    act(window, "Changer le mode")
    window.click(label, whole=False)
    return window.popup(POPUP, *facts)


def delete_rule(window, cluster, kind, resource, name):
    """Escape leaves the rule there, the button takes it away (X15, L8)."""
    open_rule(window, name)
    act(window, "Supprimer…")
    window.popup(POPUP, f"Supprimer {kind} {name}")
    escape(window)
    assert cluster.get(resource, name), "Escape deletes the rule"
    act(window, "Supprimer…")
    window.press("Supprimer", within=window.popup(POPUP, f"Supprimer {kind} {name}"))
    window.see(f"Suppression demandée : {kind} {name}")
    cluster.wait("the rule is still there", lambda: cluster.get(resource, name) is None, 30)
    rules(window)
    window.wait_for("the list still has the rule", lambda: rule(window, name) is None, 60)


def ask_restart(window, name="bare"):
    """The popup that restarts a Deployment, from its page."""
    window.open_object("Deployments", name)
    act(window, "Redémarrer…")
    return window.popup(POPUP, f"Redémarrer Deployment {name}")


def refused_restart(window, cluster, namespace, *causes):
    """The button of a restart says which rule refuses it, and nothing is written."""
    window.press("Redémarrer", within=ask_restart(window))
    window.see(f"Le cluster a refusé le redémarrage de Deployment {namespace}/bare : rien n'a été modifié", *causes)
    assert "auth can-i" not in window.said(), "the refusal of a rule is said as a missing right"
    window.shot("a restart that a rule refuses")
    assert not restarted(cluster, namespace), "the restart is written"
    window.click("Fermer", role="push button")
    window.gone("Le cluster a refusé le redémarrage")


def refused_creation(window, cluster, namespace, label, cause):
    """A ConfigMap whose label a rule does not want: said over the text, before any popup."""
    window.palette("depuis un yaml")
    editor = window.popup(EDITOR)
    paste_yaml(window, "apiVersion: v1\nkind: ConfigMap\n"
               f"metadata: {{name: refused, namespace: {namespace}, labels: {{kd-it-refuse: {label}}}}}\n")
    window.press("Vérifier…", within=editor)
    window.see("1 problème, rien n'a été créé", f"Le cluster refuse ConfigMap {namespace}/refused", cause)
    assert window.dialog("Créer ConfigMap refused") is None, "the popup opens all the same"
    assert cluster.get("configmap", "refused", namespace) is None, "the ConfigMap is there"


def leave_out(window, reason):
    """The reason of an exception, which the form does not go without (X17). It has the keys."""
    form = window.wait_for("no form of an exception", lambda: window.find("Continuer…", role="push button"))
    assert "disabled" in form.states, "the form goes on without a reason"
    window.type(reason)
    window.wait_for("the reason is not in its field", lambda: field(window, "rul-reason").value == reason)


def leave_namespace_out(window, namespace, reason):
    """The form opened from the bar of a rule: a namespace, a reason, then Enter (X17)."""
    # The field of the namespace has the keys.
    window.type(namespace)
    window.wait_for("the namespace is not in its field", lambda: field(window, "rul-namespace").value == namespace)
    window.click(field(window, "rul-reason"))
    leave_out(window, reason)
    window.key("Return")


def removal(window, reason):
    """The "Retirer…" of the exception that gives `reason`: the last one above it."""
    window.see(f"« {reason} »", timeout=60)
    nodes = [node for node in window.nodes() if node.shown()]
    line = min((node for node in nodes if reason in node.name), key=lambda node: node.box[2] * node.box[3])
    above = [node for node in nodes
             if node.role == "push button" and node.name == "Retirer…" and node.box[1] < line.box[1]]
    assert above, "no button takes the exception away"
    return max(above, key=lambda node: node.box[1])


def keep_namespace(window, namespace):
    """Only `namespace` in the lists (V3): the search of the popover puts the cursor on it."""
    every_namespace(window)
    window.click("Namespace tous", role="combo box")
    window.type(namespace)
    window.key("space", "Escape")
    window.wait_for(f"the page does not keep to {namespace}",
                    lambda: window.find(f"Namespace {namespace}", role="combo box"))


def every_namespace(window):
    if window.find("Retirer le filtre Namespace", role="push button", whole=False):
        window.click("Retirer le filtre Namespace", role="push button", whole=False)
    window.wait_for("the namespaces stay cut", lambda: window.find("Namespace tous", role="combo box"))


# --- the scenario -----------------------------------------------------------------------------


def prepare(cluster):
    """The policies first: Kyverno then looks at the workloads as they arrive."""
    cluster.kubectl("create", "namespace", NAMESPACE)
    base = samples("samples-kyverno.yaml", NAMESPACE)
    new = samples("samples-kyverno-new.yaml", NAMESPACE)
    # The exception whose date is past is about `bare` in the sample. Kyverno 1.19 refuses `bare` all the
    # same, but its reports seem to skip it: nobody would know that it breaks the rule. Another name then.
    new["kd-it-new-expired"] = new["kd-it-new-expired"].replace("'bare'", "'gone'")
    old = samples("samples-kyverno-old.yaml", NAMESPACE)
    apply(cluster, base["kd-it-kyverno-configmaps"])
    for name in (TEAM, DENY, WARN, ERROR, MUTATE, "kd-it-new-excused", "kd-it-new-expired"):
        apply(cluster, new[name])
    apply(cluster, old[MIXED])
    for name in ("bare", "named", "excused"):
        apply(cluster, base[name])


def play(window, cluster):
    with window.step("open Conformité with Kyverno and no rule (X11)"):
        for kind in (VALIDATING, CLUSTER_POLICIES):
            assert not cluster.kubectl("get", kind, "-o", "name"), "this cluster has rules already"
        window.go("Conformité")
        window.see("Aucune règle ici pour l'instant", timeout=60)
        window.see(re.compile(r"0 règles? de Kyverno 1\.19\."))
        window.see("Les ValidatingAdmissionPolicy de Kubernetes ne sont pas montrées.")
        assert "Gatekeeper" not in window.said(), "a word about a tool that is not there"
        assert window.find("Nouvelle règle…", role="push button"), "no way to make a first rule"

    with window.step("rules and workloads come from elsewhere: read the page again"):
        prepare(cluster)
        rules(window)
        reread(window, "the new rules do not show", lambda: rule(window, TEAM, "Observe"), 60)
        for name, mode in ((DENY, "Bloque"), (WARN, "Avertit"), (MIXED, "Bloque en partie")):
            assert rule(window, name, mode), f"{name} does not say {mode}"

    with window.step("look at the form of a new rule at the keyboard, then at the empty YAML (X18)"):
        form = new_rule(window)
        window.popup("Nouvelle règle", "Chaque modèle commence en mode « Observe » : le créer ne refuse rien.")
        radios = [node for node in form.all() if node.role == "radio button"]
        # Kyverno 1.19 serves both families: each has its models.
        families, models = radios[:2], radios[2:]
        assert [family.name for family in families] == ["policies.kyverno.io", "kyverno.io"], families
        for model, label in zip(models, [*MODELS.values(), "Un YAML vide"], strict=True):
            assert model.name.startswith(label), f"{model.name!r} is not {label!r}"
        window.key("Down")
        second = window.find(models[1].name, role="radio button")
        assert "checked" in second.states, "Down does not go to the next model"
        window.click("kyverno.io", role="radio button", within=form)
        old = window.find("kyverno.io", role="radio button")
        assert "checked" in old.states, "the models of the old family cannot be picked"
        window.shot("the form of a new rule with the two families")
        escape(window, "Nouvelle règle")
        form = new_rule(window)
        window.click("Un YAML vide", role="radio button", whole=False, within=form)
        window.press("Ouvrir le YAML", within=form)
        editor = window.popup(EDITOR)
        assert field(window, "create-yaml").value == "", "the empty YAML is not empty"
        check = window.find("Vérifier…", role="push button", within=editor)
        assert "disabled" in check.states, "an empty text can be checked"
        escape(window, EDITOR)

    for name, model in MODELS.items():
        with window.step(f"make a rule from the model {model!r} (X18)"):
            shown = write(window, model, "ValidatingPolicy", name, "Chaque modèle commence en mode « Observe »")
            if name == "require-app-label":
                shown = think_again(window, shown, f"Créer ValidatingPolicy {name}", f"name: {name}")
                assert cluster.get(VALIDATING, name) is None, "Annuler creates the rule"
            window.press("Créer", within=shown)
            window.see(f"Créé : ValidatingPolicy {name}")
            assert modes(cluster, name) == ["Audit"], modes(cluster, name)
            window.wait_for("the new rule is not in the list", lambda: rule(window, name, "Observe"), 60)

    with window.step("the models refuse nothing while they observe, then exactly what they say (X16, X18)"):
        # What was there before them is looked at again.
        cluster.kubectl("-n", NAMESPACE, "annotate", "deployment/bare", "kd-win.test/seen=again")
        cluster.kubectl("-n", NAMESPACE, "apply", "-f", "-", text=json.dumps(BAD_POD))
        for name, thing in BREAKS.items():
            assert tried(cluster, thing, NAMESPACE) == "", f"{name} refuses while it observes"
        try:
            for name in MODELS:
                patch(cluster, VALIDATING, name, {"validationActions": ["Deny"]})
            for name, thing in BREAKS.items():
                cluster.wait(f"{name} does not refuse what breaks it",
                             lambda one=thing, why=SAYS[name]: why in tried(cluster, one, NAMESPACE))
            for thing in RESPECTS:
                assert tried(cluster, thing, NAMESPACE) == "", "what respects the rules is refused"
            rules(window)
            reread(window, "the page does not say that the models block",
                   lambda: all_say(window, MODELS, "Bloque"), 60)
            window.shot("the models block")
        finally:
            for name in MODELS:
                patch(cluster, VALIDATING, name, {"validationActions": ["Audit"]})

    old = {name: f"{name}-old" for name in MODELS}
    # Around the step, as for the exceptions below: its picture is the one of rules that are still there.
    # Nothing catches an error there: a clean-up that fails would end the scenario.
    try:
        with window.step("the five models of the old family, from their files: listed, and they refuse too"):
            # They are the files of the app itself: the form opens the same ones.
            folder = KIND.parent.parent / "crates/core/src/compliance/starters/kyverno-old"
            for file in sorted(folder.glob("*.yaml")):
                apply(cluster, re.sub(r"^  name: (\S+)$", r"  name: \1-old", file.read_text(), flags=re.M))
            for name in old.values():
                assert cluster.get(CLUSTER_POLICIES, name), f"no file makes {name}"
            rules(window)
            reread(window, "the rules of the old family do not show",
                   lambda: all_say(window, old.values(), "Observe", "Kyverno"), 60)
            for name in old.values():
                patch(cluster, CLUSTER_POLICIES, name, {"validationFailureAction": "Enforce"})
            for name, thing in BREAKS.items():
                cluster.wait(f"{name}-old does not refuse what breaks it",
                             lambda one=thing, why=SAYS[name]: why in tried(cluster, one, NAMESPACE))
            for thing in RESPECTS:
                assert tried(cluster, thing, NAMESPACE) == "", "what respects the rules is refused"
            reread(window, "the page does not say that the old family blocks",
                   lambda: all_say(window, old.values(), "Bloque", "Kyverno"), 60)
            window.shot("the models of the old family block")
    finally:
        cluster.kubectl("delete", CLUSTER_POLICIES, *old.values(), "--ignore-not-found", check=False)

    with window.step("a rule that changes objects: under its fold, without a mode (X12, X16)"):
        rules(window)
        assert rule(window, MUTATE) is None, "it is not under a fold"
        window.click(FOLD, role="push button", whole=False)
        window.click(window.wait_for("the fold has no rule", lambda: rule(window, MUTATE, "Modifie")))
        opened(window, MUTATE)
        window.see("Elle modifie les objets quand ils arrivent : il n'y a rien à respecter.")
        dimmed_mode(window, "Elle n'a pas de mode : elle modifie, crée ou supprime des objets.")

    with window.step("a rule whose parts have two modes (X13)"):
        open_rule(window, MIXED)
        window.see("Ses parties n'ont pas toutes le même mode.", "refused-label", "memory", timeout=60)
        window.see(re.compile(r"Ses parties\s?2"))

    lost = "allowed-registries"
    with window.step("delete a rule: Escape leaves it, the button takes it away (X15, L8)"):
        assert cluster.get(VALIDATING, lost), f"no model made {lost}"
        # The next step is about what its reports become.
        cluster.wait(f"no report names {lost}", lambda: in_reports(cluster, lost), 180)
        delete_rule(window, cluster, "ValidatingPolicy", VALIDATING, lost)

    with window.step("a rule of Kyverno that was deleted is not a rule of another tool (X11)"):
        # Its reports stay for minutes. The five rules of the old family are gone too.
        rules(window)
        assert OTHERS not in window.said(), "the deleted rules of Kyverno are said to be of another tool"
        assert cluster.get(VALIDATING, lost) is None, f"{lost} is not deleted: this proves nothing"
        # Read after the page: what a report says now, it said then.
        assert in_reports(cluster, lost), f"no report names {lost}: this proves nothing"

    refused = "new", "The label kd-it-refuse is not allowed."
    with window.step("create an object that a rule refuses, then leave with Annuler (L8)"):
        refused_creation(window, cluster, NAMESPACE, *refused)
        window.shot("a creation that a rule refuses")
        window.press("Annuler", within=window.popup(EDITOR))
        drop_text(window)

    with window.step("Escape leaves the editor too, once the cluster refused its text (L8)"):
        refused_creation(window, cluster, NAMESPACE, *refused)
        window.key("Escape")
        drop_text(window)

    with window.step("read which rules are broken, and by whom (X12)"):
        # The engine first: what the page says is only right or wrong once a report says it.
        cluster.wait("no report says that bare has no team", lambda: reported(cluster, TEAM) == "fail", 180)
        rules(window)
        broken = [TEAM, *(name for name in MODELS if name != "allowed-registries")]

        def all_known():
            rows = listed(window)
            return all(section(rows, name).startswith("Pas respectées") for name in broken) and rows
        rows = reread(window, "the page does not say that these rules are broken", all_known, 120)
        window.see("Tous les rapports sont lus.")
        window.see(re.compile(r"\d+ règles ne sont pas respectées : "))
        team = rule(window, TEAM, "Every workload says its team", "1 objet", "Kyverno")
        assert team, "the row does not count the one workload without a team"
        assert "bare" in team.said() and "excused" not in team.said(), team.said()
        assert rule(window, "disallow-privileged", "bad"), "the privileged Pod is not in the row"
        blocks_first(rows)

    with window.step("a rule that Kyverno could not compute is not a broken one (X12, X13)"):
        rules(window)
        reread(window, "the page does not say that the engine could not check everything",
               lambda: rule(window, ERROR, "son moteur n'a pas pu tout vérifier"))
        assert section(listed(window), ERROR).startswith("On ne sait pas"), "it is not under its title"
        open_rule(window, ERROR)
        window.see("On ne sait pas qui l'enfreint : son moteur n'a pas pu tout vérifier.")
        window.see(re.compile(r"Pas vérifiés\s?\d"))
        assert "Ne la respectent pas" not in window.said(), "what is not checked is said to break it"

    with window.step("keep the rules that block, that warn, that observe (X11)"):
        keep_modes(window, DENY, WARN, TEAM)

    with window.step("copy what the filter keeps, then the whole page with y (X20)"):
        rules(window)
        window.click("Bloquent", role="toggle button")
        text = copied(window)
        assert f"`{DENY}`" in text and f"`{TEAM}`" not in text, "the copy forgets the filter"
        window.click("Toutes", role="toggle button")
        window.key("ctrl+2", "y")
        window.wait_for("y does not copy the page", lambda: f"- [ ] `{TEAM}`" in clipboard())
        assert f"Deployment `{NAMESPACE}/bare`" in clipboard(), "the copy does not say who breaks the rule"

    with window.step("the keys 2 and 1 change the tab, j and Enter open a rule, Escape comes back (X11)"):
        rules(window)
        window.key("ctrl+2", "2")
        window.wait_for("2 does not open the second tab", lambda: tab_open(window, "Qui les enfreint"))
        window.key("1")
        window.wait_for("1 does not come back", lambda: tab_open(window, "Règles"))
        window.key("Home", "j", "Return")
        window.wait_for("Enter opens no rule", lambda: window.find("Retour", role="push button"))
        window.key("Escape")
        window.wait_for("Escape does not close the rule",
                        lambda: window.find("Retour", role="push button") is None and rule(window, TEAM))

    with window.step("keep one namespace: every rule stays, only who breaks them is cut (X11)"):
        rules(window, "Qui les enfreint")
        try:
            keep_namespace(window, NAMESPACE)

            def only_ours():
                titles = {title for title, _ in listed(window)}
                return titles and all(title.startswith(NAMESPACE) for title in titles)
            window.wait_for("another namespace shows", only_ours)
            window.shot("who breaks the rules in one namespace")
            # Nothing runs in this one.
            keep_namespace(window, "default")
            window.wait_for("a workload of another namespace stays", lambda: not listed(window))
            window.tab("Règles")
            row = window.wait_for("the rule went with the namespace", lambda: rule(window, TEAM))
            assert "bare" not in row.said(), "the row names a workload of another namespace"
            # They are all read, and no other answer comes: nothing is promised.
            window.see("Aucun rapport ne parle de default", "Tous les rapports sont lus.", timeout=60)
            assert "pas encore" not in window.said(), "the page still waits for an answer"
            window.shot("the rules in a namespace where nothing runs")
        finally:
            every_namespace(window)

    with window.step("read a rule: who breaks it, its exceptions, what it is about, its YAML (X13)"):
        open_rule(window, TEAM)
        window.see("1 objet ne la respecte pas. Elle observe : rien n'est refusé.",
                   "Without the label team, nobody knows whom to call.",
                   "Ce que dit Kyverno", NO_TEAM,
                   # The two exceptions of the samples: one is past, and nobody wrote why.
                   "N'agit plus : sa date est passée.", "Personne n'a écrit pourquoi.",
                   "Ce qu'elle vise", timeout=60)
        window.see(re.compile(r"Ne la respectent pas\s?1"))
        assert "orValue" not in window.said(), "the page has a word of CEL"
        window.shot("a rule")
        window.tab("YAML")
        window.see("orValue")

    with window.step("a rule says how many workloads an exception kept out of its reports (X13)"):
        cluster.wait("no report leaves out the workload of the exception",
                     lambda: reported(cluster, TEAM, "excused") == "skip", 180)
        rules(window)
        reread(window, "the rule is not there any more", lambda: rule(window, TEAM))
        open_rule(window, TEAM)
        window.see(re.compile(r"Dans les rapports lus, 1 objet n'a pas été vérifié : "
                              r"l'exception \S+/kd-it-new-excused l'a laissé de côté\."), timeout=60)

    with window.step("from a rule to the workload that breaks it, and back (X9, X13)"):
        open_rule(window, TEAM)
        window.click("bare", role="push button")
        opened(window, "bare")
        assert window.heading() == "Deployments", window.heading()
        assert tab_open(window, "Scans"), "it opens on another tab"
        window.see("Règles non respectées", NO_TEAM, timeout=60)
        window.key("ctrl+bracketleft")
        opened(window, TEAM)

    with window.step("who has to fix what: a workload, its rules, then its page (X14)"):
        rules(window, "Qui les enfreint")
        window.see(re.compile(r"\d+ objets? enfrei\w+ au moins une règle"))
        window.see("Pour chaque objet, ce qui bloque vient d'abord.")
        unfolded(window, "bare")
        window.see(NO_TEAM, SAYS["require-app-label"], SAYS["require-requests"])
        assert window.find("Exception…", role="push button"), "no way to an exception"
        window.shot("a workload and its rules")
        first_rule(window, "bare")
        window.click(TEAM, role="push button")
        opened(window, TEAM)
        assert window.heading() == "Conformité", window.heading()
        rules(window, "Qui les enfreint")
        # The row stays unfolded.
        window.click("Ouvrir le Deployment", role="push button")
        opened(window, "bare")
        assert window.heading() == "Deployments", window.heading()

    block = (f"Passer en mode « Bloque » : ValidatingPolicy {TEAM}", "Observe → Bloque",
             "Ce qui tourne continue de tourner.", "1 objet ne la respecte pas aujourd'hui", "bare")
    with window.step("the popup that makes a rule block says first what it would refuse (X16)"):
        open_rule(window, TEAM)
        said = ask_mode(window, "Bloquer…", *block).said()
        escape(window)
        keeps, refuses = said.index("Ce qui tourne continue de tourner."), said.index("1 objet ne la respecte pas")
        assert refuses < keeps, "it says first that what runs keeps running"

    with window.step("make a rule block: Annuler changes nothing, the button does (X16)"):
        open_rule(window, TEAM)
        shown = ask_mode(window, "Bloquer…", *block)
        window.shot("the popup of a rule that will block")
        window.press("Annuler", within=shown)
        window.closed(POPUP)
        assert modes(cluster, TEAM) == ["Audit"], "the rule blocks before the button"
        window.press("Bloquer", within=ask_mode(window, "Bloquer…", *block))
        window.see(f"Elle bloque maintenant : ValidatingPolicy {TEAM}")
        assert modes(cluster, TEAM) == ["Deny"], modes(cluster, TEAM)
        window.see("Elle bloque : ce qui ne la respecte pas est refusé.", timeout=60)

    with window.step("restart a workload that a rule refuses: the page says which one (L8)"):
        patch(cluster, VALIDATING, TEAM, {"validationActions": ["Deny"]})
        cluster.wait("the rule does not refuse", lambda: NO_TEAM in touched(cluster, NAMESPACE))
        refused_restart(window, cluster, NAMESPACE, TEAM, NO_TEAM)

    with window.step("make the rule observe again: the same restart goes (X16)"):
        patch(cluster, VALIDATING, TEAM, {"validationActions": ["Deny"]})
        rules(window)
        reread(window, "the page does not say that the rule blocks", lambda: rule(window, TEAM, "Bloque"), 60)
        open_rule(window, TEAM)
        shown = ask_mode(window, "Observer…", f"Passer en mode « Observe » : ValidatingPolicy {TEAM}",
                         "Bloque → Observe", "Rien n'est refusé : ce qui ne la respecte pas est seulement noté.")
        window.press("Observer", within=shown)
        window.see(f"Elle observe maintenant : ValidatingPolicy {TEAM}")
        assert modes(cluster, TEAM) == ["Audit"], modes(cluster, TEAM)
        cluster.wait("the rule still refuses", lambda: touched(cluster, NAMESPACE) == "")
        window.press("Redémarrer", within=ask_restart(window))
        window.see("Redémarrage demandé : Deployment bare")
        assert restarted(cluster, NAMESPACE), "nothing restarts"

    # The kind and the name of the rule, then what the exception covers.
    exception = f"validatingpolicy.{TEAM}.{NAMESPACE}.deployment.bare"
    form_title = f"Faire une exception : ValidatingPolicy {TEAM}"

    def ask_exception():
        """The two steps, from a workload and the rules it breaks: the form with its reason, then the popup."""
        ask_except(window, TEAM)
        form = window.popup(form_title, "Tout le namespace " + NAMESPACE)
        own = window.find("Deployment bare", role="radio button", whole=False, within=form)
        assert own and "checked" in own.states, "the form is not about the workload of the row"
        leave_out(window, REASON)
        window.press("Continuer…", within=form)
        return window.popup(POPUP, form_title, exception, REASON,
                            "La règle ne s'appliquera plus à ce Deployment ni à ses Pods.")

    with window.step("the page of a rule has the same button at the end of the row of a workload (X17)"):
        open_rule(window, TEAM)
        window.click("Exception…", role="push button")
        window.popup(form_title, "Deployment bare")
        escape(window, form_title)

    with window.step("write an exception for a workload: a reason, two steps, Escape makes none (X17)"):
        ask_exception()
        escape(window)
        assert cluster.get(EXCEPTIONS, exception, NAMESPACE) is None, "Escape writes the exception"
        window.press("Faire l'exception", within=ask_exception())
        window.see(f"Exception faite : ValidatingPolicy {TEAM}")
        made = cluster.wait("no exception", lambda: cluster.get(EXCEPTIONS, exception, NAMESPACE), 20)
        assert made["metadata"]["annotations"]["kubernetes.io/description"] == REASON, made["metadata"]
        assert made["spec"]["policyRefs"] == [{"kind": "ValidatingPolicy", "name": TEAM}], made["spec"]
        open_rule(window, TEAM)
        window.see(f"« {REASON} »", timeout=60)

    with window.step("the exception lets the workload pass, and no other; take it away (X17)"):
        try:
            patch(cluster, VALIDATING, TEAM, {"validationActions": ["Deny"]})
            other = deployment("other", {"app.kubernetes.io/name": "other"})
            cluster.wait("the rule does not refuse the others", lambda: NO_TEAM in tried(cluster, other, NAMESPACE))
            cluster.wait("the exception does nothing", lambda: touched(cluster, NAMESPACE) == "")
            open_rule(window, TEAM)
            window.click(removal(window, REASON))
            window.press("Supprimer", within=window.popup(POPUP, f"Supprimer PolicyException {exception}"))
            window.see(f"Suppression demandée : PolicyException {exception}")
            cluster.wait("the exception stays", lambda: cluster.get(EXCEPTIONS, exception, NAMESPACE) is None, 30)
            cluster.wait("the rule does not apply again", lambda: NO_TEAM in touched(cluster, NAMESPACE))
            window.gone(f"« {REASON} »", timeout=60)
        finally:
            patch(cluster, VALIDATING, TEAM, {"validationActions": ["Audit"]})

    whole = f"validatingpolicy.{WARN}.{NAMESPACE}"
    try:
        with window.step("write an exception for a whole namespace, from the bar of a rule (X17)"):
            open_rule(window, WARN)
            act(window, "Faire une exception…")
            title = f"Faire une exception : ValidatingPolicy {WARN}"
            window.popup(title, "Vide : tout le namespace.")
            leave_namespace_out(window, NAMESPACE, REASON)
            shown = window.popup(POPUP, title, whole, f"La règle ne s'appliquera plus à rien dans {NAMESPACE}")
            window.press("Faire l'exception", within=shown)
            window.see(f"Exception faite : ValidatingPolicy {WARN}")
            made = cluster.wait("no exception", lambda: cluster.get(EXCEPTIONS, whole, NAMESPACE), 20)
            assert made["metadata"]["annotations"]["kubernetes.io/description"] == REASON, made["metadata"]
            window.see("tout le namespace", f"« {REASON} »", timeout=60)
    finally:
        cluster.kubectl("-n", NAMESPACE, "delete", EXCEPTIONS, whole, "--ignore-not-found", check=False)

    everything = "kd-win-everything"
    try:
        with window.step("an exception without a condition covers everything its rule is about (X13)"):
            workloads = ("bare", "excused", "named")
            apply(cluster, written(everything, WARN))
            # Kyverno looks again at a workload that changes, and writes it in its reports.
            cluster.kubectl("-n", NAMESPACE, "annotate", "deployment", *workloads, "kd-win.test/again=yes")
            cluster.wait("the reports do not leave out what the exception covers",
                         lambda: left_out(cluster, WARN, everything) == set(workloads), 240)
            rules(window)
            reread(window, "the rule is not there any more", lambda: rule(window, WARN), 60)
            open_rule(window, WARN)
            window.see("Tout ce qu'elle vise", "Personne n'a écrit pourquoi.", f"{NAMESPACE}/{everything}",
                       "On ne sait pas qui l'enfreint : les rapports ne parlent que d'objets laissés de côté.",
                       f"3 objets n'ont pas été vérifiés : l'exception {NAMESPACE}/{everything} les a laissés de côté.",
                       timeout=60)
    finally:
        cluster.kubectl("-n", NAMESPACE, "delete", EXCEPTIONS, everything, "--ignore-not-found", check=False)

    name, elsewhere = "kd-win-late", f"{NAMESPACE}-other"
    try:
        with window.step("two exceptions of one name: the page names the one that kept a workload out, "
                         "and its date (X13)"):
            def about(workload):
                return [{"name": "one", "expression": f"object.metadata.name == '{workload}'"}]
            late = deployment("late", {"app.kubernetes.io/name": "late"})
            late["spec"]["replicas"] = 0
            # The exceptions first: Kyverno then looks at the workload as it arrives.
            cluster.kubectl("create", "namespace", elsewhere)
            apply(cluster, written(name, TEAM, expiresAt="2026-01-01T00:00:00Z", matchConditions=about("late")))
            apply(cluster, written(name, TEAM, elsewhere, matchConditions=about("nobody")))
            cluster.apply(json.dumps(late), NAMESPACE)
            # Past its date, an exception lets nothing in, and the reports of Kyverno go on with it.
            cluster.wait("no report leaves out the workload of the exception that is past",
                         lambda: reported(cluster, TEAM, "late") == "skip", 240)
            rules(window)
            reread(window, "the rule is not there any more", lambda: rule(window, TEAM))
            open_rule(window, TEAM)
            window.see(f"Dans les rapports lus, 1 objet n'a pas été vérifié : l'exception {NAMESPACE}/{name} "
                       "l'a laissé de côté, alors que sa date est passée.", f"{elsewhere}/{name}", timeout=60)
    finally:
        cluster.kubectl("-n", NAMESPACE, "delete", EXCEPTIONS, name, "--ignore-not-found", check=False)
        cluster.kubectl("-n", NAMESPACE, "delete", "deployment", "late", "--ignore-not-found", check=False)
        cluster.kubectl("delete", "namespace", elsewhere, "--ignore-not-found", "--wait=false", check=False)

    opened_offline(window, cluster, "Conformité")
