"""Why a Service or an Ingress does not answer (rules W1 to W7 of docs/behaviour.md), and who can
talk to whom (E1 to E12). Nothing listens for a long time here: the app only reads, and so do we.
"""

import re
import tempfile
import time

from capacity import another_minute, read_at
from cluster import BUSYBOX
from rights import PAGE as RIGHTS
from second import app_behind_relay, second_app
from window import clipboard, flat, says

HERE, FAR = "kd-win-network", "kd-win-network-far"
TALK = "Qui peut parler à qui"
# What a page only says once everything that the problems are read from has answered (O1, I2).
REST = "Tout le reste va bien"
WELL = ("Tout va bien", "Vérifié à", REST, "Rien ne requiert votre attention pour l'instant",
        re.compile(r"\b0 problème"))
AWAY, LATE = "Hors ligne · cache local", "late a 1 réplica indisponible"


# --- what the cluster holds ----------------------------------------------------------------


def workload(name, labels="", replicas=1, ready="true"):
    """A Deployment that answers on the port 8080, which it names `http`."""
    return f"""
apiVersion: apps/v1
kind: Deployment
metadata: {{name: {name}}}
spec:
  replicas: {replicas}
  selector: {{matchLabels: {{app: {name}}}}}
  template:
    metadata: {{labels: {{app: {name}{labels}}}}}
    spec: {pod_spec(ready)}
---"""


def pod(name, labels="", ready="true"):
    """A Pod that no workload made."""
    return f"""
apiVersion: v1
kind: Pod
metadata: {{name: {name}, labels: {{app: {name}{labels}}}}}
spec: {pod_spec(ready)}
---"""


def pod_spec(ready):
    return f"""{{terminationGracePeriodSeconds: 0, containers: [{{name: main, image: "{BUSYBOX}",
      command: [httpd, -f, -p, "8080"], ports: [{{name: http, containerPort: 8080}}],
      readinessProbe: {{exec: {{command: ["{ready}"]}}, periodSeconds: 2}}}}]}}"""


def service(name, selector, target="http"):
    return f"""
apiVersion: v1
kind: Service
metadata: {{name: {name}}}
spec: {{selector: {{{selector}}}, ports: [{{port: 80, targetPort: {target}}}]}}
---"""


def ingress(name, to, port, more=""):
    return f"""
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata: {{name: {name}}}
spec:
  {more}
  rules:
    - host: {name}.kd-win.test
      http: {{paths: [{{path: /, pathType: Prefix, backend: {{service: {{name: {to}, port: {{number: {port}}}}}}}}}]}}
---"""


def policy(name, app, rules):
    return f"""
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: {{name: {name}}}
spec: {{podSelector: {{matchLabels: {{app: {app}}}}}, {rules}}}
---"""


FROM_FAR = "{namespaceSelector: {matchLabels: {kubernetes.io/metadata.name: %s}}}" % FAR
OBJECTS = "".join([
    workload("front", ", role: front"),
    workload("back", ", role: back"),
    workload("web"),
    workload("asleep", replicas=0),
    workload("late", ready="false"),
    pod("lonely"),
    pod("sealed"),
    service("front", "app: front"),
    service("web", "app: web"),
    service("asleep", "app: asleep"),
    service("late", "app: late"),
    service("nobody", "app: nobody"),
    service("typo", "app: frontt"),
    service("strict", "app: back, tier: db"),
    service("named-port", "app: front", "grpc"),
    service("number-port", "app: front", "9090"),
    ingress("no-class", "absent", 80),
    ingress("wrong-class", "front", 81, "ingressClassName: gone\n  tls: [{secretName: missing-tls}]"),
    ingress("no-certificate", "front", 80, "tls: [{secretName: missing-tls}]"),
    policy("web-from-front", "web",
           "ingress: [{from: [{podSelector: {matchLabels: {role: front}}}], ports: [{port: 8080}]}]"),
    policy("back-from-far", "back", "ingress: [{from: [%s]}]" % FROM_FAR),
    # `frnt` is the typing error that nobody sees in a policy (E8). It may go to `front`, not to the DNS.
    policy("sealed", "sealed",
           "policyTypes: [Ingress, Egress], ingress: [{from: [{podSelector: {matchLabels: {role: frnt}}}]}], "
           "egress: [{to: [{podSelector: {matchLabels: {app: front}}}]}]"),
])
# One Service, three Pods, and one of them is ready.
TRIO = service("trio", "part: trio") + "".join(
    pod(f"trio-{number}", ", part: trio", "true" if number == 1 else "false") for number in (1, 2, 3))


# Nothing answers for this class: the claim stays as it is, whoever mounts it.
CLAIM = """
apiVersion: v1
kind: PersistentVolumeClaim
metadata: {name: shared}
spec: {accessModes: [ReadWriteOnce], storageClassName: kd-win-none, resources: {requests: {storage: 1Mi}}}
---"""


def mounts(name):
    """A Pod that mounts `shared`. It never starts, and the claim counts it all the same."""
    volumes = "volumes: [{name: shared, persistentVolumeClaim: {claimName: shared}}], containers: ["
    return pod(name).replace("containers: [", volumes, 1)


# --- what the hand does ----------------------------------------------------------------------


def says_not(window, *texts):
    """None of `texts` is on the page as it is now."""
    said = window.said()
    found = [text for text in texts if says(said, text)]
    assert not found, f"the page says {found}: {said}"


# For upgrade.py and secrets_certs.py, whose window opens before everything is read.
def not_well(window, problem=None):
    """The page does not say that all is well. Gives whether it names `problem`: under it, "Problèmes" may
    say that the rest is well."""
    said = window.said()
    named = problem is not None and says(said, problem)
    early = [text for text in WELL if says(said, text) and not (named and text == REST)]
    assert not early, f"the page says {early} before everything is read: {said}"
    return named


def never_well(window, problem, timeout=60):
    """Reads the page again and again until it names `problem`: before that it never says that all is well."""
    window.wait_for(f"the page does not name {problem!r}", lambda: not_well(window, problem), timeout)


def without_a_count(window, *more, timeout):
    """The overview has no count of the period under way: its lanes have their name alone, never a zero (O5).
    `more`: the names of the lanes that it draws beside the two that every cluster has."""
    names = ("Redémarrages", "Warning Events", *more)
    window.wait_for("a lane counts what nobody counted", lambda: all(
        window.find(name, role="push button") for name in names), timeout)
    says_not(window, "0 redémarrage", "0 Warning Event", "0 Node indisponible")


def opened(window, name):
    """The detail of `name` is open, by another way than its list."""
    window.wait_for(f"the detail of {name!r} is not open", lambda: window.object() == name)


def why(window, page, name):
    """Opens the tab "Pourquoi" of an object, from its list."""
    window.open_object(page, name, "Pourquoi")


def others(window, count):
    """Unfolds "Autres pistes"."""
    window.click(f"Autres pistes ({count})", role="push button", whole=False)


def end(namespace, name):
    return f"{namespace} / {name}"


def pick(window, token, what, value=None):
    """Clicks a token of the question ("De", "Vers", "Port"…), types, and takes the first answer."""
    window.click(re.compile(rf"^{token} "), role="combo box")
    if what:
        window.type(what.replace(" ", ""))
    window.key("Return")
    value = what if value is None else value
    window.wait_for(f"the token {token!r} does not hold {value!r}",
                    lambda: window.find(f"{token} {value}", role="combo box"))


def ask(window, start, to):
    """Asks whether `start` can talk to `to`, on every port."""
    window.go(TALK)
    window.click("Entre deux Pods", role="page tab")
    pick(window, "De", start)
    pick(window, "Vers", to)
    if not window.find("Port tous", role="combo box"):
        # The port of an earlier question on the same Pods. Nothing typed: "tous les ports" is first.
        pick(window, "Port", "", "tous")


def around(window, who):
    """Asks who can talk to `who`, and where it may go."""
    window.go(TALK)
    window.click("Autour d'un Pod", role="page tab")
    pick(window, "Pod ou workload", who)


def copied():
    """What was copied last, on one line and without its Markdown."""
    return flat(clipboard()).replace("`", "")


def back(window):
    """Ctrl+[: the place before."""
    window.key("ctrl+bracketleft")


# --- the scenario ------------------------------------------------------------------------------


def play(window, cluster):
    with window.step("the Services, the Ingresses and the policies are there"):
        cluster.apply(OBJECTS, HERE)
        cluster.apply(workload("visitor", ", role: front"), FAR)
        for name in ("front", "back", "web"):
            cluster.ready("deployment", name, HERE)
        cluster.ready("deployment", "visitor", FAR)
        cluster.kubectl("-n", HERE, "wait", "--for=condition=Ready", "pod/lonely", "pod/sealed", "--timeout=90s")
        cluster.wait("the Pod of `late` does not run", lambda: "Running" in cluster.kubectl(
            "-n", HERE, "get", "pods", "-l", "app=late", "-o", "jsonpath={.items[*].status.phase}"))
    talk(window, cluster)
    way(window, cluster)
    links(window)
    followed(window, cluster)
    offline(window, cluster)
    cluster.kubectl("delete", "namespace", HERE, FAR, "--wait=false", check=False)


def talk(window, cluster):
    front, back_, web = end(HERE, "front"), end(HERE, "back"), end(HERE, "web")
    lonely, sealed, visitor = end(HERE, "lonely"), end(HERE, "sealed"), end(FAR, "visitor")

    with window.step("the page of who can talk to whom, before a question"):
        window.go(TALK)
        window.see("Choisissez deux Pods ou workloads pour voir ce que les NetworkPolicies laissent passer")
        # E2: the list has the workloads and the Pods without one, not the Pods of a Deployment.
        window.click(re.compile("^De "), role="combo box")
        window.type(f"{HERE}/")
        window.see(front, web, lonely)
        says_not(window, f"{HERE} / front-", visitor)
        window.key("Escape")
        window.gone(web)

    with window.step("two workloads that a policy lets talk, on one port (E4)"):
        ask(window, front, web)
        window.see("Les NetworkPolicies laissent front joindre web, sur le port 8080/TCP seulement",
                   "Il peut sortir", "aucune policy ne limite sa sortie",
                   "Il peut entrer", "par web-from-front, sur 8080/TCP",
                   "Deployment, kd-win-network, 1 Pod",
                   "Pods role=front du namespace kd-win-network", "laisse passer",
                   "L'app lit les règles, elle n'envoie rien entre les Pods.")
        window.shot("two workloads that a policy lets talk")

    with window.step("the same two on a port that is closed, then on the open one (E2)"):
        ask(window, front, web)
        pick(window, "Port", "9090", "9090/TCP")
        window.see("Les NetworkPolicies ne laissent pas front joindre web sur 9090/TCP",
                   "Une règle le vise presque : elle ouvre 8080/TCP, pas 9090/TCP",
                   "Il ne peut pas entrer", "1 policy, aucune règle pour lui")
        pick(window, "Port", "8080", "8080/TCP")
        window.see("Les NetworkPolicies laissent front joindre web sur 8080/TCP", "par web-from-front")
        says_not(window, "Il ne peut pas entrer")

    with window.step("a workload that a policy keeps out for its label, then the two swapped (E7)"):
        ask(window, back_, web)
        window.see("Les NetworkPolicies ne laissent pas back joindre web",
                   "Une règle le vise presque : elle demande le label role=front, back a role=back",
                   "role=back au lieu de front",
                   # The nearest rule is unfolded by itself.
                   "La règle demande", "ne correspond pas")
        window.shot("a workload that a policy keeps out")
        window.click("Échanger les deux", role="push button")
        window.see("Les NetworkPolicies ne laissent pas web joindre back",
                   f"Une règle le vise presque : elle demande le namespace {FAR}, web est dans {HERE}",
                   f"Tous les Pods du namespace {FAR}")

    with window.step("a policy that opens to a namespace, and one that stays in its own (E5)"):
        ask(window, visitor, back_)
        window.see("Les NetworkPolicies laissent visitor joindre back",
                   "par back-from-far, sur tous les ports", f"Deployment, {FAR}, 1 Pod")
        # It has the label the policy of `web` wants, in the wrong namespace.
        ask(window, visitor, web)
        window.see("Les NetworkPolicies ne laissent pas visitor joindre web",
                   f"Une règle le vise presque : elle demande le namespace {HERE}, visitor est dans {FAR}",
                   "La règle ne nomme aucun namespace : elle ne vise que les Pods du sien.")

    with window.step("an address outside of the cluster (E2)"):
        ask(window, sealed, "203.0.113.9")
        window.see("Les NetworkPolicies ne laissent pas sealed joindre 203.0.113.9",
                   "adresse hors du cluster", "une adresse n'a pas de policy", "Il ne peut pas sortir")

    with window.step("a Pod without a policy gets one: the page says it once it reads again (E3)"):
        ask(window, front, lonely)
        window.see("Les NetworkPolicies laissent front joindre lonely", "aucune policy ne limite ce qui entre")
        cluster.apply(policy("lonely-shut", "lonely", "policyTypes: [Ingress]"), HERE)
        window.click("Actualiser", role="push button")
        window.see("Les NetworkPolicies ne laissent pas front joindre lonely",
                   "Personne : cette policy n'a pas de règle", "lonely-shut")

    with window.step("the policy goes away, and the keyboard reads again (E1, E3)"):
        cluster.kubectl("-n", HERE, "delete", "networkpolicy", "lonely-shut", "--ignore-not-found")
        ask(window, front, lonely)
        window.key("r")
        window.see("Les NetworkPolicies laissent front joindre lonely")

    with window.step("the page keeps the keys after a click on its button to read again (E1)"):
        ask(window, front, lonely)
        window.click("Actualiser", role="push button")
        # The button is off while the page reads: it cannot hold the keys.
        window.key("x")
        window.see("Les NetworkPolicies laissent lonely joindre front")

    with window.step("around a workload: who may come in, and where it may go (E8)"):
        around(window, web)
        window.see("1 règle laisse entrer dans web, et il peut aller partout",
                   "Rien d'autre ne peut entrer", "Qui peut entrer", "Où il peut aller",
                   "front, 1 Pod", "8080/TCP",
                   "Partout : aucune NetworkPolicy ne vise la sortie de ces Pods",
                   "Toujours ouvert, quelles que soient les règles")

    with window.step("a policy opens over its own list, and Ctrl+[ comes back to the same answer (E1, V4)"):
        around(window, web)
        window.click("web-from-front", role="push button")
        opened(window, "web-from-front")
        assert window.heading() == "NetworkPolicies", window.heading()
        back(window)
        window.wait_for("not back on the page", lambda: window.heading() == TALK)
        window.see("1 règle laisse entrer dans web, et il peut aller partout")

    with window.step("around a Pod that no policy is about"):
        around(window, lonely)
        window.see("Tout peut entrer dans lonely, et il peut aller partout",
                   "Tout : aucune NetworkPolicy ne vise l'entrée de ces Pods",
                   "Partout : aucune NetworkPolicy ne vise la sortie de ces Pods")
        says_not(window, "Rien d'autre ne peut entrer")

    with window.step("around a Pod closed both ways, without the DNS (E8, E9)"):
        around(window, sealed)
        window.see("1 règle laisse entrer dans sealed, et 1 le laisse sortir",
                   "Tout le reste est fermé, dans les deux sens",
                   "aucun Pod n'a ces labels",
                   "Le DNS est fermé à sealed",
                   "Aucune règle ne le laisse joindre coredns sur le port 53.")
        window.shot("around a Pod closed both ways")

    with window.step("a rule folded, unfolded and opened with the keyboard, then back to it (E1)"):
        ask(window, back_, web)
        window.see("La règle demande")
        window.key("Left")
        window.gone("La règle demande")
        window.key("Right")
        window.see("La règle demande")
        window.key("Return")
        opened(window, "web-from-front")
        back(window)
        window.see("Les NetworkPolicies ne laissent pas back joindre web", "La règle demande")

    with window.step("the two ends, the tabs and an end asked again with the keyboard (E1)"):
        ask(window, back_, web)
        window.key("x")
        window.see("Les NetworkPolicies ne laissent pas web joindre back")
        window.key("2")
        window.wait_for("2 does not open the second tab", lambda: window.find(
            re.compile("^Pod ou workload "), role="combo box"))
        window.key("1")
        window.key("slash")
        # Both ends are picked: `/` asks again for the second one.
        window.type(lonely.replace(" ", ""))
        window.key("Return")
        window.see("Les NetworkPolicies laissent web joindre lonely")


def way(window, cluster):
    with window.step("a Service that answers: nothing stops a request (W4, W7)"):
        why(window, "Services", "front")
        window.see("front : rien ne bloque sur le chemin vérifié",
                   "Vérifié : Service, EndpointSlice, Pod, NetworkPolicy.",
                   "L'app n'a envoyé aucune requête au Service.",
                   "1/1 Pod prêt", "Sélectionne app=front", "Adresses prêtes : 1. Pas prêtes : 0", "lu à ")
        says_not(window, "Cause racine", "En échec", "NetworkPolicy limite")
        window.shot("a Service that answers")

    with window.step("a Service whose selector matches no Pod, its chain copied (W3)"):
        why(window, "Services", "nobody")
        window.see("Le sélecteur de nobody ne correspond à aucun Pod",
                   "Pods tournent dans le namespace, aucun n'a tous ces labels",
                   "Cause racine", f"Service {HERE}/nobody", "spec.selector", "app=nobody", "En échec")
        window.shot("a Service whose selector matches no Pod")
        window.key("y")
        window.see("Copié dans le presse-papiers")
        window.wait_for("the clipboard does not hold the chain",
                        lambda: "Le sélecteur de nobody ne correspond à aucun Pod" in copied())
        # That word is about this tab: another one takes it away, and nothing else does.
        window.tab("YAML")
        window.tab("Pourquoi")
        window.see("Le sélecteur de nobody ne correspond à aucun Pod")
        window.gone("Copié dans le presse-papiers")

    with window.step("a selector with a typing error, and one with a label too many (W3)"):
        why(window, "Services", "typo")
        window.see("Le sélecteur de typo ne correspond à aucun Pod",
                   "1 Pod a app=front, qui ressemble à frontt : front-")
        why(window, "Services", "strict")
        window.see("Le sélecteur de strict ne correspond à aucun Pod",
                   "1 Pod a tous les autres labels, mais pas de label tier : back-")

    with window.step("a Service that sends to a port name nobody has (W3)"):
        why(window, "Services", "named-port")
        window.see("Aucun Pod de named-port ne déclare de port nommé grpc",
                   "Le port 80 du Service va vers ce nom. Ses Pods déclarent : http 8080/TCP", "En échec")

    with window.step("a port number nobody declares is a lead, not a cause (W4)"):
        lead = ("Le port 80 de number-port va vers 9090, que ses Pods ne déclarent pas (http 8080/TCP). "
                "Un conteneur peut écouter sans le déclarer")
        why(window, "Services", "number-port")
        window.see("number-port : rien ne bloque sur le chemin vérifié")
        says_not(window, lead, "En échec")
        others(window, 1)
        window.see(lead, "piste probable")

    with window.step("a Service whose Pods are not ready (W3)"):
        why(window, "Services", "late")
        window.see("Aucun Pod de late n'est prêt",
                   "Pas prêt : le Service ne lui envoie aucune requête", "0/1 Pod prêt")

    with window.step("the page of a Service with one ready Pod of three counts one, in the singular"):
        cluster.apply(TRIO, HERE)
        cluster.kubectl("-n", HERE, "wait", "--for=condition=Ready", "pod/trio-1", "--timeout=90s")
        window.open_object("Services", "trio", "Vue d'ensemble")
        window.see("Endpoints : 1 prêt sur 3", timeout=60)
        window.shot("one ready Pod of three")

    with window.step("the button of the chain opens the Pod over the list of the Pods (V4, W3)"):
        why(window, "Services", "late")
        window.click("Ouvrir le Pod", role="push button", whole=False)
        window.wait_for("the detail of the Pod of late is not open", lambda: window.object().startswith("late-"))
        assert window.heading() == "Pods", window.heading()

    with window.step("a workload at 0 is a choice, not a failure (W4)"):
        why(window, "Services", "asleep")
        window.see("asleep n'a aucun Pod : Deployment asleep est à 0 réplica", "Ce n'est pas une panne")
        says_not(window, "En échec")

    with window.step("the button of the chain opens the Deployment over its list, Ctrl+[ comes back (V4, D1)"):
        why(window, "Services", "asleep")
        window.click("Ouvrir le Deployment", role="push button", whole=False)
        window.wait_for("the list of the Deployments is not under it", lambda: window.heading() == "Deployments")
        opened(window, "asleep")
        back(window)
        window.wait_for("not back on the Service",
                        lambda: (window.heading(), window.object()) == ("Services", "asleep"))

    with window.step("the workload scaled up, the page follows by itself (W2)"):
        why(window, "Services", "asleep")
        window.see("Deployment asleep est à 0 réplica")
        cluster.kubectl("-n", HERE, "scale", "deployment/asleep", "--replicas=1")
        cluster.ready("deployment", "asleep", HERE)
        # Nobody touches the window: its Pods changed, the way is read again.
        window.see("asleep : rien ne bloque sur le chemin vérifié", "1/1 Pod prêt", timeout=60)

    with window.step("an Ingress without a class, to a Service that is not there, then repaired (W3, W4)"):
        no_class = "no-class ne nomme aucune classe et le cluster n'en a pas par défaut"
        why(window, "Ingresses", "no-class")
        window.see("Le Service absent n'existe pas",
                   f"Une règle envoie vers un Service absent du namespace {HERE}",
                   "envoie vers le port 80", "1 route", "Routes", "absent:80", "En échec")
        window.shot("an Ingress to a Service that is not there")
        says_not(window, no_class)
        others(window, 1)
        window.see(no_class)
        cluster.apply(service("absent", "app: front"), HERE)
        # W2: read again every 30 s while it is broken.
        window.see("no-class : rien ne bloque sur le chemin vérifié", timeout=50)
        says_not(window, "Le Service absent n'existe pas")

    with window.step("an Ingress with an unknown class, a wrong port and no certificate (W3)"):
        why(window, "Ingresses", "wrong-class")
        window.see("L'IngressClass gone n'existe pas",
                   "Aucun contrôleur ne prend un Ingress dont la classe n'existe pas", "Classe gone", "front:81")
        others(window, 2)
        window.see("Le Service front n'a pas de port 81", "Le Secret TLS missing-tls n'existe pas")

    with window.step("an Ingress that only lacks its certificate: its cause is a warning, in amber (W3, R9)"):
        why(window, "Ingresses", "no-certificate")
        window.see("À surveiller", "Le Secret TLS missing-tls n'existe pas", "Cause racine",
                   "L'Ingress le cite pour le HTTPS : son certificat ne peut pas être servi")
        says_not(window, "Critique")
        # The words cannot say it: the tag "Cause racine" has the amber of a warning, not the red.
        window.shot("the cause of a warning")

    with window.step("the way of a request from the keyboard: filter, j, w, Escape (W1)"):
        # Another list first: the rows, the filter and the selection of the Services start anew.
        window.go("Ingresses")
        window.go("Services")
        window.key("slash")
        window.type("nobody")
        window.key("Return")
        window.wait_for("the filter leaves more than one row",
                        lambda: [row[0] for row in window.rows()] == ["nobody"])
        window.key("j")
        window.key("w")
        window.see("Le sélecteur de nobody ne correspond à aucun Pod")
        window.key("Escape")
        window.wait_for("the list is not back",
                        lambda: [row[0] for row in window.rows()] == ["nobody"])
        window.key("Escape")
        window.row("front")


def links(window):
    """What leads to the page from elsewhere (E10)."""
    with window.step("from the detail of a Pod, who can talk to it (E10)"):
        window.go("Pods")
        window.fill(re.compile("^Filtrer"), "lonely", role="entry")
        window.key("Return")
        window.click(window.row("lonely"))
        opened(window, "lonely")
        window.click("Qui peut lui parler", role="push button")
        window.wait_for("the page is not open", lambda: window.heading() == TALK)
        window.see("Pod ou workload kd-win-network / lonely",
                   "Tout peut entrer dans lonely, et il peut aller partout")
        back(window)
        opened(window, "lonely")
        # Back to the whole list for whoever comes next.
        window.key("Escape", "Escape")
        window.row("sealed")

    with window.step("from the detail of a Deployment (E10)"):
        window.open_object("Deployments", "web")
        window.click("Qui peut lui parler", role="push button")
        window.see("1 règle laisse entrer dans web, et il peut aller partout")

    with window.step("from the Service, the policy to check leads to who may come in (W4, E10)"):
        why(window, "Services", "web")
        window.see("web : rien ne bloque sur le chemin vérifié",
                   "À vérifier : une NetworkPolicy limite ce qui entre dans ces Pods (web-from-front)")
        window.shot("a Service whose Pods have a policy")
        window.click("Voir qui peut entrer", role="push button")
        window.wait_for("the page is not open", lambda: window.heading() == TALK)
        window.see("1 règle laisse entrer dans web, et il peut aller partout",
                   "Service, kd-win-network, 1 Pod")


def followed(window, cluster):
    """A page that counts Pods follows them while it is open: its own object does not change (D5)."""
    for kind, page, name, made, before, a_pod, new, after in (
        ("NetworkPolicy", "NetworkPolicies", "later", policy("later", "selected-later", "ingress: []"),
         "Pods sélectionnés : 0", pod, "selected-later", "Pods sélectionnés : 1"),
        ("PersistentVolumeClaim", "PersistentVolumeClaims", "shared", CLAIM + mounts("mounts-first"),
         "Monté par 1 Pod", mounts, "mounts-later", "Monté par 2 Pods"),
    ):
        with window.step(f"a {kind} left open while one more of its Pods comes: the page counts it (D5)"):
            def version(kind=kind, name=name):
                return cluster.get(kind, name, HERE)["metadata"]["resourceVersion"]

            cluster.apply(made, HERE)
            window.open_object(page, name, "Vue d'ensemble")
            window.see(before, timeout=60)
            # The class of the claim does not exist: no Pod that mounts it makes its volume come.
            says_not(window, "WaitForFirstConsumer")
            window.shot(f"a {kind} before its next Pod")
            was = version()
            cluster.apply(a_pod(new), HERE)
            window.see(after)
            window.wait_for(f"no link to {new}", lambda new=new: window.find(new, role="link"))
            # A change of the object itself makes the app read its page again.
            assert version() == was, f"the {kind} changed too: this proves nothing"

    with window.step("a claim whose class does not exist says so, not that it waits for a Pod (M23)"):
        window.open_object("PersistentVolumeClaims", "shared", "Vue d'ensemble")
        window.see("La StorageClass kd-win-none n'existe pas", timeout=60)
        says_not(window, "WaitForFirstConsumer")


def offline(window, cluster):
    """What stays of an answer without a network."""
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as home, app_behind_relay(
            window, cluster, "offline", "open the app on a network that goes down", home=home) as (second, relay):
        with second.step("the overview counts a whole minute, and its Nodes (O5)"):
            # The minute under way may be one of the two: the other one is kept. The one in which the
            # network goes never is.
            second.wait_for("no minute is counted", lambda: re.search(
                r"L'historique se remplit : [2-9] min enregistrées", second.said()), timeout=200)
            second.see("0 Node indisponible")

        # The sentence of each answer, and the time when it was read.
        answers = {
            # In every namespace, of one account or more.
            RIGHTS: re.compile(r"(groupes?|ServiceAccounts?) peu(t|vent) lire les Secrets d'au moins un namespace"),
            TALK: "Les NetworkPolicies laissent front joindre web, sur le port 8080/TCP seulement",
        }
        times = {}
        with second.step("who has a right and who can talk to whom, asked before the network goes (Q1, E1)"):
            second.go(RIGHTS)
            second.click("Lire les Secrets", role="toggle button")
            second.see(answers[RIGHTS])
            times[RIGHTS] = read_at(second)
            ask(second, end(HERE, "front"), end(HERE, "web"))
            second.see(answers[TALK])
            times[TALK] = read_at(second)

        with second.step("the network goes down: a chain keeps what it read (W2)"):
            sentence = "Le sélecteur de nobody ne correspond à aucun Pod"
            why(second, "Services", "nobody")
            second.see(sentence)
            says_not(second, AWAY)
            before = read_at(second)
            relay.cut()
            second.see(AWAY, timeout=90)
            # Something is wrong there: with a network, the way is read again every 30 s. That time passes
            # first: a read that fails must not take the place of the chain, nor of its time.
            another_minute()
            second.see(sentence, "Cause racine", f"Service {HERE}/nobody")
            assert read_at(second) == before, f"read at {before}, and offline at {read_at(second)}"
            # The EndpointSlices prove it, whatever the age of the list of Pods.
            says_not(second, "La liste des Pods n'est peut-être pas à jour")

        with second.step("without a network, who has a right and who can talk to whom keep their answer (L3)"):
            relay.cut()
            for page, sentence in answers.items():
                second.go(page)
                second.see(AWAY, sentence, timeout=90)
                before = times.get(page)
                assert read_at(second) == before, f"read at {before}, and offline at {read_at(second)}"
                second.shot(f"{page} without a network")

        with second.step("without a network the overview keeps what it read too (L3)"):
            relay.cut()
            second.go("Vue d'ensemble")
            second.see(AWAY, timeout=90)
            second.wait_for("the overview lost its Node", lambda: second.find(
                re.compile(r"\b1 Node prêt sur 1$"), role="push button"))
            says_not(second, "Lecture du cluster…")
            # Over an hour a period is a minute. The one under way is in the table whatever was kept.
            second.click("1 h", role="radio button")
            second.key("t")
            second.wait_for("the minute that was counted is lost", lambda: any(
                "–" not in row for row in second.rows()[1:]))
            second.key("t")
            second.wait_for("the table stays", lambda: not second.rows())
            second.see("L'historique se remplit")
            # The minute in which the network went may have a count: the next one has none.
            without_a_count(second, "Nodes non prêts ou isolés", timeout=90)

        with second.step("the network is back: until its problems are read again, nothing says that all is well (I7)"):
            live = None
            relay.cut()
            second.go("Vue d'ensemble")
            second.see(AWAY, LATE, timeout=90)
            relay.open()

            def live_for_a_while():
                """The page is read all along, and for 10 s more: the Pods come back before the rest."""
                nonlocal live
                not_well(second, LATE)
                said = second.said()
                here = "Hors ligne" not in said and re.search(r"live · \d\d:\d\d", said)
                live = (live or time.time()) if here else None
                return live and time.time() > live + 10

            second.wait_for("the page does not say that it is live", live_for_a_while, timeout=100)
            second.see(LATE)

        relay.cut()
        second.close()
        # It counted for minutes: the cache has its Pods, and each kind that the problems are read from.
        with second_app(window, "offline-start", "open the app again while the network is away", relay.kubeconfig,
                        cluster.context, says="Hors ligne · échec de connexion à", home=home) as other:
            with other.step("a start without a network: what the cache kept waits for nothing (O1, I2)"):
                other.go("Problèmes")
                other.see(AWAY, LATE, REST, timeout=60)
                other.shot("Problèmes of an app that starts without a network")
                other.go("Vue d'ensemble")
                other.see(AWAY, LATE)
                says_not(other, "Lecture du cluster…")
