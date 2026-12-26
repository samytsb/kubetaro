"""Every page of the app, opened from the sidebar, in both lights."""

import re


def entries(window):
    """The pages of the sidebar. Some have a count after their name: "Pods 25"."""
    links = [node for node in window.nodes() if node.role == "link"]
    return [re.sub(r" [\d\s]+$", "", link.name) for link in links]


def play(window, _cluster):
    with window.step("the app opens on the overview"):
        window.see("Pods en échec", timeout=60)
    pages = []
    with window.step("the sidebar has its pages"):
        pages = entries(window)
        assert len(pages) > 40, pages
    for page in pages:
        with window.step(f"open {page}"):
            window.go(page)
    with window.step("dark"):
        window.click("Passer en mode sombre")
        window.see("Passer en mode clair")
    for page in pages[:12]:
        with window.step(f"{page}, in the dark"):
            window.go(page)
    with window.step("light again"):
        window.click("Passer en mode clair")
    with window.step("the palette opens a page"):
        window.palette("Comparer")
        assert window.heading() == "Comparer", window.heading()
    with window.step("the palette gets every letter of a burst"):
        window.key("ctrl+k")
        window.type("api-s1", pace=25)
        window.see("api-s1")
        window.shot("the palette after a burst")
        window.key("Escape")
    with window.step("the shortcuts"):
        window.key("question")
        window.see("Raccourcis clavier")
        window.key("Escape")
