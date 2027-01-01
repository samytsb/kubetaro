"""What Trivy Operator found in the images: the page "Résultats des scans" and the tab "Scans" of a
workload and of its Pod. X1 to X10 of docs/behaviour.md; the page without a scanner is in pages.py.

The workloads are the ones of crates/shell/tests/kind/kind_trivy.rs: an old image of Alpine, whose flaws
have fixes, and an image that nobody can scan. What the page must say is counted in the report of
the operator, since the flaws that are known change every day.
"""

import json
import re

from cluster import KIND
from second import opened_offline
from window import Failed, clipboard

SPACE = "kd-win-scans"
PAGE = "Résultats des scans"
OLD = re.search(r"^ALPINE_IMAGE=(\S+)", (KIND / "tools.env").read_text(), re.M).group(1)
# Its registry does not exist: neither the kubelet nor Trivy can read it.
ABSENT = "kd-it.invalid/shop/api:1.0"
WITNESS = "exposed-witness"

GROUP = "aquasecurity.github.io"
FLAWS = f"vulnerabilityreports.{GROUP}"
CHECKS = f"configauditreports.{GROUP}"
EXPOSED = f"exposedsecretreports.{GROUP}"

# The first column of what an image unfolds: it is there once.
UNFOLDED = "Paquet à mettre à jour"


def sleeper(name, image):
    return json.dumps({
        "apiVersion": "apps/v1", "kind": "Deployment", "metadata": {"name": name},
        "spec": {
            "selector": {"matchLabels": {"app": name}},
            "template": {
                "metadata": {"labels": {"app": name}},
                "spec": {
                    "terminationGracePeriodSeconds": 0,
                    "containers": [{"name": "main", "image": image, "command": ["sleep", "86400"]}],
                },
            },
        },
    })


def by_hand(owner):
    """What the operator writes over a report, to say which container it is about."""
    return {"name": "replicaset-by-hand", "labels": {
        "trivy-operator.container.name": "main",
        "trivy-operator.resource.kind": "ReplicaSet",
        "trivy-operator.resource.name": owner,
        "trivy-operator.resource.namespace": SPACE,
    }}


def exposed_secret(owner):
    """The report that the operator writes when it finds a secret in an image."""
    return json.dumps({
        "apiVersion": f"{GROUP}/v1alpha1", "kind": "ExposedSecretReport",
        "metadata": by_hand(owner),
        "report": {
            "artifact": {"repository": "library/alpine", "tag": "3.18.0"},
            "registry": {"server": "index.docker.io"},
            "scanner": {"name": "Trivy", "vendor": "Aqua Security", "version": "0.77.0"},
            "summary": {"criticalCount": 1, "highCount": 0, "mediumCount": 0, "lowCount": 0},
            "updateTimestamp": "2026-12-26T00:00:00Z",
            "secrets": [{
                "category": "kd-it", "match": f"PASSWORD={WITNESS}", "ruleID": "kd-it-by-hand",
                "severity": "CRITICAL", "target": f"/etc/{WITNESS}", "title": f"A password: {WITNESS}",
            }],
        },
    })


# Packages that are fixed in several versions: the texts of Trivy, one for each flaw, then what the page
# makes of them. The highest first, a release before its candidates, and a constraint whole. The image
# of Alpine has no such text.
MANY = {
    ("stdlib", "1.22.0"): (["1.24.4", "1.23.12, 1.24.6"], "1.24.6, 1.24.4, 1.23.12"),
    ("candidate", "1.9.0"): (["2.0.0-rc.1", "2.0.0"], "2.0.0, 2.0.0-rc.1"),
    ("rails", "7.0.1"): (["~> 7.0.8, >= 7.0.8.7"], "~> 7.0.8, >= 7.0.8.7"),
}


def many_versions(owner):
    """The report of an image with the packages of `MANY`."""
    flaws = []
    for (package, installed), (texts, _) in MANY.items():
        for fixed in texts:
            flaws.append({
                "vulnerabilityID": f"CVE-2026-{90001 + len(flaws)}", "resource": package,
                "installedVersion": installed, "fixedVersion": fixed, "severity": "CRITICAL",
                "target": "", "title": f"A flaw of {package}", "publishedDate": "2026-12-01T00:00:00Z",
                "lastModifiedDate": "2026-12-01T00:00:00Z",
            })
    return json.dumps({
        "apiVersion": f"{GROUP}/v1alpha1", "kind": "VulnerabilityReport",
        "metadata": by_hand(owner),
        "report": {
            "artifact": {"repository": "shop/api", "tag": "1.0"},
            "os": {"family": "alpine", "name": "3.18.0"},
            "registry": {"server": "kd-it.invalid"},
            "scanner": {"name": "Trivy", "vendor": "Aqua Security", "version": "0.77.0"},
            "summary": {"criticalCount": len(flaws), "highCount": 0, "mediumCount": 0, "lowCount": 0,
                        "unknownCount": 0},
            "updateTimestamp": "2026-12-26T00:00:00Z",
            "vulnerabilities": flaws,
        },
    })


# --- what the operator wrote ----------------------------------------------------------------


def items(cluster, kind):
    return json.loads(cluster.kubectl("-n", SPACE, "get", kind, "-o", "json"))["items"]


def replicaset(cluster, app):
    """The owner of the Pods of `app`: the operator writes its reports about it."""
    return cluster.kubectl("-n", SPACE, "get", "replicasets", "-l", f"app={app}",
                           "-o", "jsonpath={.items[0].metadata.name}")


def packages(flaws):
    """The packages of `flaws`, each with the version that is in the image."""
    return {(flaw["resource"], flaw["installedVersion"]) for flaw in flaws}


class Found:
    """The flaws of the old image, counted in the report of the operator."""

    def __init__(self, cluster):
        reports = items(cluster, FLAWS)
        if not reports:
            raise Failed("the operator has not scanned the old image")
        flaws = reports[0]["report"]["vulnerabilities"]
        critical = [flaw for flaw in flaws if flaw["severity"] == "CRITICAL"]
        high = [flaw for flaw in flaws if flaw["severity"] == "HIGH"]
        self.critical, self.serious = len(critical), len(critical) + len(high)
        fixed_critical = [flaw for flaw in critical if flaw.get("fixedVersion")]
        fixed_high = [flaw for flaw in high if flaw.get("fixedVersion")]
        self.fixed_critical, self.fixed_high = len(fixed_critical), len(fixed_high)
        # The packages to update: the ones with a critical flaw, and the ones that the filter
        # "Critiques" leaves out. The database decides whether there are any of these.
        self.worst = packages(fixed_critical)
        self.lesser = packages(fixed_high) - self.worst
        if not fixed_critical or not fixed_high:
            raise Failed(f"{OLD} has nothing for the filters to keep or to leave out: take another image")


# --- what somebody does ---------------------------------------------------------------------


def image_row(window, name):
    """The row of an image. What it unfolds is the next item of the list."""
    return window.wait_for(f"no row for the image {name!r}", lambda: next(
        (node for node in window.nodes()
         if node.role == "list item" and node.shown() and name in node.words()), None))


def scans(window):
    """The page, on the namespace of this scenario, with no filter and nothing unfolded.

    The app keeps all of it from one visit to the next (X4)."""
    window.go(PAGE)
    if window.find(f"Namespace {SPACE}", role="combo box") is None:
        window.click("Namespace", role="combo box", whole=False)
        window.type(SPACE)
        # Space ticks the first answer, Enter closes the list.
        window.key("space", "Return")
        window.wait_for("the namespace is not picked",
                        lambda: window.find(f"Namespace {SPACE}", role="combo box"))
    window.see("Lu à", timeout=60)
    if not is_pressed(window, "Tout"):
        window.click("Tout")
    if is_pressed(window, "Avec un correctif"):
        window.click("Avec un correctif")
    if UNFOLDED in window.said():
        window.click(image_row(window, "alpine"))
        window.gone(UNFOLDED)


def is_pressed(window, name):
    """A button of the filters. They come first on the page: some titles have the same words."""
    button = window.find(name)
    return button is not None and "pressed" in button.states


def copied(window, what, right):
    """The clipboard, once `right` accepts it: the text may come a moment after the page says so."""
    window.wait_for(f"the page says that it is copied, the clipboard does not have {what}",
                    lambda: right(clipboard()), 10)
    return clipboard()


def read_again(window):
    """What was read answers for 5 minutes (X7): this asks the cluster again, and waits."""
    def ready():
        button = window.find("Relire les rapports", role="push button")
        return button and "disabled" not in button.states
    window.press("Relire les rapports", timeout=60)
    window.wait_for("the reports are still being read", ready, 60)


def open_scans_tab(window, page, name):
    """The tab "Scans" of an object of the list `page`."""
    window.open_object(page, name, "Scans")
    window.see("Lu à", timeout=60)


def play(window, cluster):
    with window.step("nothing is scanned yet: the page says that it does not know"):
        # The operator leaves the namespaces of the system out: nothing else runs yet.
        # The app has just opened: it is still asking the cluster what it serves.
        window.entry(PAGE, timeout=60)
        window.go(PAGE)
        window.see("Pas encore de rapport sur les images qui tournent ici", timeout=60)
        window.see("Sans rapport", "pas scannées, ou leur rapport n'est pas encore là",
                   "Repris tel quel de Trivy Operator.")
        said = window.said()
        for claim in ("Rien trouvé", "Un correctif existe"):
            assert claim not in said, claim

    with window.step("run an old image, and wait for the operator to scan it"):
        cluster.apply(sleeper("api", OLD), SPACE)
        cluster.apply(sleeper("absent", ABSENT), SPACE)
        cluster.ready("deployment", "api", SPACE)
        # The first scan downloads the database of the flaws.
        for kind, timeout in ((FLAWS, 600), (CHECKS, 120), (EXPOSED, 120)):
            cluster.wait(f"no {kind}", lambda k=kind: items(cluster, k), timeout)
        # What it looks like when a password was left in the image.
        cluster.apply(exposed_secret(replicaset(cluster, "api")), SPACE)

    with window.step("read the reports again: the old image comes first"):
        found = Found(cluster)
        scans(window)
        read_again(window)
        critical, high = found.fixed_critical, found.fixed_high
        lede = re.compile(rf"Un correctif existe pour {critical} vulnérabilités? critiques? "
                          rf"et {high} hautes?, dans 1 image")
        window.wait_for(f"the page does not say {lede.pattern!r}",
                        lambda: lede.search(window.said()), 60)
        window.see("2 images tournent.", "1 est lue en entier", "1 n'a pas de rapport")
        row = image_row(window, "alpine").words()
        for text in ("3.18.0", "api", f"{critical + high} sur {found.serious}"):
            assert text in row, f"{text!r} is not in the row {row!r}"
        window.shot("the results of the scans")

    with window.step("keep the critical ones, then what has a fix"):
        found = Found(cluster)
        scans(window)
        window.click("Critiques")
        assert is_pressed(window, "Critiques") and not is_pressed(window, "Tout")
        some = f"{found.fixed_critical} sur {found.critical}"
        window.wait_for(f"the row does not say {some!r}",
                        lambda: some in image_row(window, "alpine").words())
        window.click("Critiques et hautes")
        assert is_pressed(window, "Critiques et hautes") and not is_pressed(window, "Critiques")
        every = f"{found.fixed_critical + found.fixed_high} sur {found.serious}"
        window.wait_for(f"the row does not say {every!r}",
                        lambda: every in image_row(window, "alpine").words())
        window.key("f")
        assert is_pressed(window, "Avec un correctif"), "f keeps what has a fix"
        # Nobody knows anything of the other image: no filter hides it (X3).
        window.see("Sans rapport")
        image_row(window, "alpine")
        window.key("f")
        assert not is_pressed(window, "Avec un correctif"), "f a second time shows all of them"

    with window.step("unfold an image: the packages to update"):
        found = Found(cluster)
        scans(window)
        window.click(image_row(window, "alpine"))
        window.see(UNFOLDED, "Installé", "Corrigé dans", "La plus grave", "En tout :", "CVE-", "Tourne dans")
        window.see(*(f"{name} {version}" for name, version in found.worst | found.lesser))
        window.shot("the packages of an image")
        window.click("Critiques")
        window.gone(*(f"{name} {version}" for name, version in found.lesser))
        window.see(*(f"{name} {version}" for name, version in found.worst))
        window.click(image_row(window, "alpine"))
        window.gone(UNFOLDED)

    with window.step("unfold and fold an image with the keyboard"):
        scans(window)
        # The keys go to the page, not to the button of a filter that was just clicked.
        window.go(PAGE)
        # Up to the first row, wherever the last visit stopped.
        window.key("k", "k", "k", "k", "k")
        window.key("Right")
        window.see(UNFOLDED)
        window.key("Left")
        window.gone(UNFOLDED)
        window.key("Return")
        window.see(UNFOLDED)

    with window.step("open the workload of an image, then come back to the page as it was"):
        scans(window)
        window.click(image_row(window, "alpine"))
        window.click("api", role="push button")
        window.wait_for("the Deployment is not open", lambda: window.object() == "api")
        window.see("Deployment dans", SPACE, "Règles non respectées")
        tab = window.find("Scans", role="page tab", whole=False)
        assert tab and "selected" in tab.states, "not on its tab"
        # One press: nobody opened the list of the Deployments (X4, K4).
        window.key("ctrl+bracketleft")
        window.wait_for("the page did not come back", lambda: window.heading() == PAGE)
        window.see(UNFOLDED)

    with window.step("leave the page and open it again: its filter and what is unfolded are kept"):
        scans(window)
        window.click("Critiques")
        window.click(image_row(window, "alpine"))
        window.see(UNFOLDED)
        window.go("Pods")
        window.go(PAGE)
        window.see(UNFOLDED)
        assert is_pressed(window, "Critiques"), "the filter is lost"

    with window.step("an image without a report: nothing is known of it"):
        scans(window)
        group = window.find("Sans rapport", role="push button", whole=False)
        if "expanded" not in group.states:
            window.click(group)
        row = image_row(window, "kd-it.invalid")
        assert "pas de rapport" in row.words(), row.words()
        window.click(row)
        window.see("Pas de rapport.", "on ne sait rien d'elle")
        window.click(image_row(window, "kd-it.invalid"))
        window.gone("Pas de rapport.")
        window.click("Sans rapport", role="push button", whole=False)

    with window.step("copy the page in Markdown"):
        found = Found(cluster)
        scans(window)
        window.key("y")
        window.see("Copié dans le presse-papiers")
        text = copied(window, "the page", lambda held: held.startswith(f"# {PAGE}"))
        names = [f"`{name}`" for name, _ in found.worst | found.lesser]
        for part in (cluster.context, f"- [ ] `{OLD}`", "CVE-", "Sans rapport", *names):
            assert part in text, f"{part!r} is not in the copy:\n{text}"
        assert WITNESS not in text, "a secret found in an image is in the copy"
        # The button does the same as the key, with what the page shows now.
        window.click("Critiques")
        window.click("Copier en Markdown", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        # The page said so already for the first copy: only the text tells them apart.
        copied(window, "the packages with a critical flaw, and these only", lambda held: (
            held.startswith(f"# {PAGE}")
            and all(f"`{name}`" in held for name, _ in found.worst)
            and not any(f"`{name}`" in held for name, _ in found.lesser)))

    with window.step("the tab of a Deployment: its flaws and the rules it breaks"):
        found = Found(cluster)
        open_scans_tab(window, "Deployments", "api")
        window.see("main", "Scannée il y a moins d'une heure, sur alpine 3.18", "Gravité", "Identifiant",
                   "Paquet", "Titre", "CVE-")
        # The worst ones first.
        window.see("Critique", next(iter(found.worst))[0])
        window.see("Règles non respectées", "Ce que dit la règle", "AVD-KSV-", "Trivy")
        window.shot("the tab Scans of a Deployment")
        read_again(window)
        window.see("Lu à", "AVD-KSV-")
        # The first 8 show: the others are under a line that unfolds.
        others = found.fixed_critical + found.fixed_high - 8
        if others > 0:
            line = re.compile(rf"^{others} autres? critiques? (et|ou) hautes? avec un correctif")
            assert "expanded" not in window.click(line, role="push button").states
            window.wait_for("the other flaws do not show",
                            lambda: "expanded" in window.find(line, role="push button").states)

    with window.step("the tab of its Pod says the same"):
        found = Found(cluster)
        pod = cluster.kubectl("-n", SPACE, "get", "pods", "-l", "app=api",
                              "-o", "jsonpath={.items[0].metadata.name}")
        open_scans_tab(window, "Pods", pod)
        window.see("main", "sur alpine 3.18", next(iter(found.worst))[0], "CVE-", "AVD-KSV-")

    with window.step("the tab of a Deployment whose image nobody scanned"):
        open_scans_tab(window, "Deployments", "absent")
        window.see("main", ABSENT, "Pas de rapport.")
        said = window.said()
        assert "CVE-" not in said and "Rien trouvé" not in said, said

    with window.step("the secrets found in the images are nowhere"):
        assert WITNESS in cluster.kubectl("-n", SPACE, "get", EXPOSED, "-o", "json"), "nothing to look for"
        scans(window)
        window.click(image_row(window, "alpine"))
        window.see(UNFOLDED)
        assert WITNESS not in window.said(), "on the page"
        open_scans_tab(window, "Deployments", "api")
        window.see("AVD-KSV-")
        assert WITNESS not in window.said(), "in the tab"
        # Their kind is not in the sidebar, where the other reports are.
        window.entry("VulnerabilityReport")
        assert window.find(re.compile("exposed ?secret", re.I)) is None, "in the sidebar"
        # Nor in the palette, which finds the other reports.
        window.key("ctrl+k")
        window.type("vulnerabilityrep")
        window.see("VulnerabilityReport")
        window.key("ctrl+a")
        window.type("exposedsecretrep")
        window.gone("VulnerabilityReport")
        assert "ExposedSecret" not in window.said(), "in the palette"
        window.key("Escape")

    # Last: for this step only, there is a report on the image that nobody can scan.
    with window.step("a package that is fixed in several versions: all of them, the highest first"):
        cluster.apply(many_versions(replicaset(cluster, "absent")), SPACE)
        try:
            scans(window)
            read_again(window)
            row = image_row(window, "kd-it.invalid")
            assert "pas de rapport" not in row.words(), row.words()
            window.click(row)
            window.see(UNFOLDED, "Corrigé dans", *(shown for _, shown in MANY.values()))
            window.shot("the versions that fix a package")
            window.click(image_row(window, "kd-it.invalid"))
            window.gone(UNFOLDED)
        finally:
            cluster.kubectl("-n", SPACE, "delete", FLAWS, "replicaset-by-hand", "--ignore-not-found")
        read_again(window)
        window.see("1 n'a pas de rapport")

    opened_offline(window, cluster, PAGE)
