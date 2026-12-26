"""Every page of the app, opened from the sidebar, in both lights."""

PAGES = [
    "Vue d'ensemble", "Problèmes", "Ce qui a changé", "Nodes", "Namespaces",
    "Dimensionnement", "Pods", "Deployments", "StatefulSets", "DaemonSets", "Jobs", "CronJobs",
    "Services", "ConfigMaps", "Secrets",
    "Qui peut parler à qui", "Ingresses", "Port-forwards", "Droits d'accès",
]


def play(window, _cluster):
    with window.step("the app opens on the overview"):
        window.see("Vue d'ensemble", "Connecté", timeout=60)
    for page in PAGES:
        with window.step(f"open {page}"):
            window.click(page)
            window.see(page)
    with window.step("the palette opens a page"):
        window.palette("Comparer")
        window.see("Comparer")
    with window.step("the palette finds a Pod"):
        window.key("ctrl+k")
        window.type("api-s1")
        window.see("api-s1")
        window.key("Escape")
    with window.step("the shortcuts"):
        window.key("question")
        window.see("Raccourcis")
        window.key("Escape")
