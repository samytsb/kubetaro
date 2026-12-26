"""Why a Service or an Ingress does not answer (rules W1 to W7 of docs/behaviour.md), and who can
talk to whom (E1 to E12). Nothing listens for a long time here: the app only reads, and so do we.
"""

import re
import subprocess

from cluster import BUSYBOX
from window import Failed, clipboard, flat

HERE, FAR = "kd-win-network", "kd-win-network-far"
TALK = "Qui peut parler à qui"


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


def pod(name):
    """A Pod that no workload made."""
    return f"""
apiVersion: v1
kind: Pod
metadata: {{name: {name}, labels: {{app: {name}}}}}
spec: {pod_spec("true")}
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
    policy("web-from-front", "web",
           "ingress: [{from: [{podSelector: {matchLabels: {role: front}}}], ports: [{port: 8080}]}]"),
    policy("back-from-far", "back", "ingress: [{from: [%s]}]" % FROM_FAR),
    # `frnt` is the typing error that nobody sees in a policy (E8). It may go to `front`, not to the DNS.
    policy("sealed", "sealed",
           "policyTypes: [Ingress, Egress], ingress: [{from: [{podSelector: {matchLabels: {role: frnt}}}]}], "
           "egress: [{to: [{podSelector: {matchLabels: {app: front}}}]}]"),
])


# --- what the hand does ----------------------------------------------------------------------


def plain(text):
    """`text` without the spaces beside its punctuation: the bus may add some around a word in mono."""
    return re.sub(r" ?([(),.:/]) ?", r"\1", text)


def see_all(window, *texts, timeout=20):
    """`window.see` with one reading of the page for all the texts; says which ones miss."""
    missing = list(texts)

    def look():
        said = plain(window.said())
        missing[:] = [text for text in texts if plain(text) not in said]
        return not missing

    try:
        window.wait_for("the page is not whole", look, timeout)
    except Failed as error:
        raise Failed(f"{error}: it does not say {missing}") from error


def says_not(window, *texts):
    """None of `texts` is on the page as it is now."""
    said = plain(window.said())
    found = [text for text in texts if plain(text) in said]
    assert not found, f"the page says {found}: {said}"


def opened(window, name, timeout=20):
    """The detail of `name` is open: its name is the second title, under the one of the list."""
    window.wait_for(f"the detail of {name!r} is not open",
                    lambda: window.find(name, role="heading"), timeout)


def why(window, page, name):
    """Opens the tab "Pourquoi" of an object, from its list."""
    window.go(page)
    window.click(window.row(name))
    opened(window, name)
    window.click(re.compile("^Pourquoi"), role="page tab")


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
    """What was copied last, on one line and without its Markdown; nothing when nothing was."""
    try:
        return flat(clipboard()).replace("`", "")
    except subprocess.SubprocessError:
        return ""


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
    cluster.kubectl("delete", "namespace", HERE, FAR, "--wait=false", check=False)


def talk(window, cluster):
    front, back_, web = end(HERE, "front"), end(HERE, "back"), end(HERE, "web")
    lonely, sealed, visitor = end(HERE, "lonely"), end(HERE, "sealed"), end(FAR, "visitor")

    with window.step("the page of who can talk to whom, before a question"):
        window.go(TALK)
        see_all(window, "Choisissez deux Pods ou workloads pour voir ce que les NetworkPolicies laissent passer")
        # E2: the list has the workloads and the Pods without one, not the Pods of a Deployment.
        window.click(re.compile("^De "), role="combo box")
        window.type(f"{HERE}/")
        see_all(window, front, web, lonely)
        says_not(window, f"{HERE} / front-", visitor)
        window.key("Escape")
        window.gone(web)

    with window.step("two workloads that a policy lets talk, on one port (E4)"):
        ask(window, front, web)
        see_all(window,
                "Les NetworkPolicies laissent front joindre web, sur le port 8080/TCP seulement",
                "Il peut sortir", "aucune policy ne limite sa sortie",
                "Il peut entrer", "par web-from-front, sur 8080/TCP",
                "Deployment, kd-win-network, 1 Pod",
                "Pods role=front du namespace kd-win-network", "laisse passer",
                "L'app lit les règles, elle n'envoie rien entre les Pods.")
        window.shot("two workloads that a policy lets talk")

    with window.step("the same two on a port that is closed, then on the open one (E2)"):
        ask(window, front, web)
        pick(window, "Port", "9090", "9090/TCP")
        see_all(window,
                "Les NetworkPolicies ne laissent pas front joindre web sur 9090/TCP",
                "Une règle le vise presque : elle ouvre 8080/TCP, pas 9090/TCP",
                "Il ne peut pas entrer", "1 policy, aucune règle pour lui")
        pick(window, "Port", "8080", "8080/TCP")
        see_all(window, "Les NetworkPolicies laissent front joindre web sur 8080/TCP", "par web-from-front")
        says_not(window, "Il ne peut pas entrer")

    with window.step("a workload that a policy keeps out for its label, then the two swapped (E7)"):
        ask(window, back_, web)
        see_all(window,
                "Les NetworkPolicies ne laissent pas back joindre web",
                "Une règle le vise presque : elle demande le label role=front, back a role=back",
                "role=back au lieu de front",
                # The nearest rule is unfolded by itself.
                "La règle demande", "ne correspond pas")
        window.shot("a workload that a policy keeps out")
        window.click("Échanger les deux", role="push button")
        see_all(window,
                "Les NetworkPolicies ne laissent pas web joindre back",
                f"Une règle le vise presque : elle demande le namespace {FAR}, web est dans {HERE}",
                f"Tous les Pods du namespace {FAR}")

    with window.step("a policy that opens to a namespace, and one that stays in its own (E5)"):
        ask(window, visitor, back_)
        see_all(window, "Les NetworkPolicies laissent visitor joindre back",
                "par back-from-far, sur tous les ports", f"Deployment, {FAR}, 1 Pod")
        # It has the label the policy of `web` wants, in the wrong namespace.
        ask(window, visitor, web)
        see_all(window, "Les NetworkPolicies ne laissent pas visitor joindre web",
                f"Une règle le vise presque : elle demande le namespace {HERE}, visitor est dans {FAR}",
                "La règle ne nomme aucun namespace : elle ne vise que les Pods du sien.")

    with window.step("an address outside of the cluster (E2)"):
        ask(window, sealed, "203.0.113.9")
        see_all(window, "Les NetworkPolicies ne laissent pas sealed joindre 203.0.113.9",
                "adresse hors du cluster", "une adresse n'a pas de policy", "Il ne peut pas sortir")

    with window.step("a Pod without a policy gets one: the page says it once it reads again (E3)"):
        try:
            ask(window, front, lonely)
            see_all(window, "Les NetworkPolicies laissent front joindre lonely",
                    "aucune policy ne limite ce qui entre")
            cluster.apply(policy("lonely-shut", "lonely", "policyTypes: [Ingress]"), HERE)
            window.click("Actualiser", role="push button")
            see_all(window, "Les NetworkPolicies ne laissent pas front joindre lonely",
                    "Personne : cette policy n'a pas de règle", "lonely-shut")
            cluster.kubectl("-n", HERE, "delete", "networkpolicy", "lonely-shut")
            window.key("r")
            see_all(window, "Les NetworkPolicies laissent front joindre lonely")
        finally:
            cluster.kubectl("-n", HERE, "delete", "networkpolicy", "lonely-shut", "--ignore-not-found")

    with window.step("around a workload: who may come in, and where it may go (E8)"):
        around(window, web)
        see_all(window,
                "1 règle laisse entrer dans web, et il peut aller partout",
                "Rien d'autre ne peut entrer", "Qui peut entrer", "Où il peut aller",
                "front, 1 Pod", "8080/TCP",
                "Partout : aucune NetworkPolicy ne vise la sortie de ces Pods",
                "Toujours ouvert, quelles que soient les règles")
        window.shot("around a workload")
        # Its policy opens over its own list, and Ctrl+[ comes back to the same answer (E1).
        window.click("web-from-front", role="push button")
        opened(window, "web-from-front")
        assert window.heading() == "NetworkPolicies", window.heading()
        back(window)
        window.wait_for("not back on the page", lambda: window.heading() == TALK)
        see_all(window, "1 règle laisse entrer dans web, et il peut aller partout")

    with window.step("around a Pod that no policy is about"):
        around(window, lonely)
        see_all(window,
                "Tout peut entrer dans lonely, et il peut aller partout",
                "Tout : aucune NetworkPolicy ne vise l'entrée de ces Pods",
                "Partout : aucune NetworkPolicy ne vise la sortie de ces Pods")
        says_not(window, "Rien d'autre ne peut entrer")

    with window.step("around a Pod closed both ways, without the DNS (E8, E9)"):
        around(window, sealed)
        see_all(window,
                "1 règle laisse entrer dans sealed, et 1 le laisse sortir",
                "Tout le reste est fermé, dans les deux sens",
                "aucun Pod n'a ces labels",
                "Le DNS est fermé à sealed",
                "Aucune règle ne le laisse joindre coredns sur le port 53.")
        window.shot("around a Pod closed both ways")

    with window.step("the rules with the keyboard alone (E1)"):
        ask(window, back_, web)
        see_all(window, "La règle demande")
        window.key("Left")
        window.gone("La règle demande")
        window.key("Right")
        see_all(window, "La règle demande")
        window.key("Return")
        opened(window, "web-from-front")
        back(window)
        see_all(window, "Les NetworkPolicies ne laissent pas back joindre web", "La règle demande")
        window.key("x")
        see_all(window, "Les NetworkPolicies ne laissent pas web joindre back")
        window.key("2")
        window.wait_for("2 does not open the second tab", lambda: window.find(
            re.compile("^Pod ou workload "), role="combo box"))
        window.key("1")
        window.key("slash")
        # Both ends are picked: `/` asks again for the second one.
        window.type(lonely.replace(" ", ""))
        window.key("Return")
        see_all(window, "Les NetworkPolicies laissent web joindre lonely")


def way(window, cluster):
    with window.step("a Service that answers: nothing stops a request (W4, W7)"):
        why(window, "Services", "front")
        see_all(window,
                "front : rien ne bloque sur le chemin vérifié",
                "Vérifié : Service, EndpointSlice, Pod, NetworkPolicy. L'app n'a envoyé aucune requête au Service.",
                "1/1 Pods prêts", "Sélectionne app=front", "Adresses prêtes : 1. Pas prêtes : 0", "lu à ")
        says_not(window, "Cause racine", "En échec", "NetworkPolicy limite")
        window.shot("a Service that answers")

    with window.step("a Service whose selector matches no Pod, its chain copied (W3)"):
        why(window, "Services", "nobody")
        see_all(window, "Le sélecteur de nobody ne correspond à aucun Pod",
                "Pods tournent dans le namespace, aucun n'a tous ces labels",
                "Cause racine", f"Service {HERE}/nobody", "spec.selector", "app=nobody", "En échec")
        window.shot("a Service whose selector matches no Pod")
        window.key("y")
        see_all(window, "Copié dans le presse-papiers")
        window.wait_for("the clipboard does not hold the chain",
                        lambda: "Le sélecteur de nobody ne correspond à aucun Pod" in copied())

    with window.step("a selector with a typing error, and one with a label too many (W3)"):
        why(window, "Services", "typo")
        see_all(window, "Le sélecteur de typo ne correspond à aucun Pod",
                "1 Pod a app=front, qui ressemble à frontt : front-")
        why(window, "Services", "strict")
        see_all(window, "Le sélecteur de strict ne correspond à aucun Pod",
                "1 Pod a tous les autres labels, mais pas de label tier : back-")

    with window.step("a Service that sends to a port name nobody has (W3)"):
        why(window, "Services", "named-port")
        see_all(window, "Aucun Pod de named-port ne déclare de port nommé grpc",
                "Le port 80 du Service va vers ce nom. Ses Pods déclarent : http 8080/TCP", "En échec")

    with window.step("a port number nobody declares is a lead, not a cause (W4)"):
        lead = ("Le port 80 de number-port va vers 9090, que ses Pods ne déclarent pas (http 8080/TCP). "
                "Un conteneur peut écouter sans le déclarer")
        why(window, "Services", "number-port")
        see_all(window, "number-port : rien ne bloque sur le chemin vérifié")
        says_not(window, lead, "En échec")
        others(window, 1)
        see_all(window, lead, "piste probable")

    with window.step("a Service whose Pods are not ready, then the Pod itself (W3)"):
        why(window, "Services", "late")
        see_all(window, "Aucun Pod de late n'est prêt",
                "Pas prêt : le Service ne lui envoie aucune requête", "0/1 Pods prêts")
        window.click("Ouvrir le Pod", role="push button", whole=False)
        opened(window, re.compile("^late-"))
        assert window.heading() == "Pods", window.heading()

    with window.step("a workload at 0 is a choice; scaled up, the page follows by itself (W2, W4)"):
        why(window, "Services", "asleep")
        see_all(window, "asleep n'a aucun Pod : Deployment asleep est à 0 réplica", "Ce n'est pas une panne")
        says_not(window, "En échec")
        window.click("Ouvrir le Deployment", role="push button", whole=False)
        window.wait_for("the Deployment is not open", lambda: window.heading() == "Deployments")
        opened(window, "asleep")
        back(window)
        window.wait_for("not back on the Service", lambda: window.heading() == "Services")
        window.click(re.compile("^Pourquoi"), role="page tab")
        see_all(window, "Deployment asleep est à 0 réplica")
        cluster.kubectl("-n", HERE, "scale", "deployment/asleep", "--replicas=1")
        cluster.ready("deployment", "asleep", HERE)
        # Nobody touches the window: its Pods changed, the way is read again.
        see_all(window, "asleep : rien ne bloque sur le chemin vérifié", "1/1 Pods prêts", timeout=60)

    with window.step("an Ingress without a class, to a Service that is not there, then repaired (W3, W4)"):
        no_class = "no-class ne nomme aucune classe et le cluster n'en a pas par défaut"
        why(window, "Ingresses", "no-class")
        see_all(window, "Le Service absent n'existe pas",
                f"Une règle envoie vers un Service absent du namespace {HERE}",
                "envoie vers le port 80", "1 route", "Routes", "absent:80", "En échec")
        window.shot("an Ingress to a Service that is not there")
        says_not(window, no_class)
        others(window, 1)
        see_all(window, no_class)
        cluster.apply(service("absent", "app: front"), HERE)
        # W2: read again every 30 s while it is broken.
        see_all(window, "no-class : rien ne bloque sur le chemin vérifié", timeout=50)
        says_not(window, "Le Service absent n'existe pas")

    with window.step("an Ingress with an unknown class, a wrong port and no certificate (W3)"):
        why(window, "Ingresses", "wrong-class")
        see_all(window, "L'IngressClass gone n'existe pas",
                "Aucun contrôleur ne prend un Ingress dont la classe n'existe pas", "Classe gone", "front:81")
        others(window, 2)
        see_all(window, "Le Service front n'a pas de port 81", "Le Secret TLS missing-tls n'existe pas")

    with window.step("the way of a request from the keyboard: filter, j, w, Escape (W1)"):
        # Another list first: the rows, the filter and the selection of the Services start anew.
        window.go("Ingresses")
        window.go("Services")
        window.key("slash")
        window.type("nobody")
        window.key("Return")
        window.wait_for("the filter leaves more than one row",
                        lambda: [row[0] for row in window.rows() if row] == ["nobody"])
        window.key("j")
        window.key("w")
        see_all(window, "Le sélecteur de nobody ne correspond à aucun Pod")
        window.key("Escape")
        window.wait_for("the list is not back",
                        lambda: [row[0] for row in window.rows() if row] == ["nobody"])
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
        see_all(window, "Pod ou workload kd-win-network / lonely",
                "Tout peut entrer dans lonely, et il peut aller partout")
        back(window)
        opened(window, "lonely")
        # Back to the whole list for whoever comes next.
        window.key("Escape", "Escape")
        window.row("sealed")

    with window.step("from the detail of a Deployment (E10)"):
        window.go("Deployments")
        window.click(window.row("web"))
        opened(window, "web")
        window.click("Qui peut lui parler", role="push button")
        see_all(window, "1 règle laisse entrer dans web, et il peut aller partout")

    with window.step("from the Service, the policy to check leads to who may come in (W4, E10)"):
        why(window, "Services", "web")
        see_all(window, "web : rien ne bloque sur le chemin vérifié",
                "À vérifier : une NetworkPolicy limite ce qui entre dans ces Pods (web-from-front)")
        window.shot("a Service whose Pods have a policy")
        window.click("Voir qui peut entrer", role="push button")
        window.wait_for("the page is not open", lambda: window.heading() == TALK)
        see_all(window, "1 règle laisse entrer dans web, et il peut aller partout",
                "Service, kd-win-network, 1 Pod")
