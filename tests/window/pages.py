"""Every page of the app, opened from the sidebar, in both lights. Then what stays around the page after
a key: the place of the sidebar, a ring, the word of a copy."""

import re

from window import clipboard, put_clipboard

# A page, what a click picks there, then the digit that picks another one: the first, which the page
# has at the start (the second, for the periods of the overview).
PICKS = (
    ("Ce qui a changé", "Pods", "page tab", "1"),
    ("Pods", "En échec", "page tab", "1"),
    ("Vue d'ensemble", "7 j", "radio button", "2"),
)


def entries(window):
    """The pages of the sidebar. Some have a count after their name: "Pods 25"."""
    links = [node for node in window.nodes() if node.role == "link"]
    return [re.sub(r" [\d\s]+$", "", link.name) for link in links]


def after_a_key(window):
    with window.step("back to the first entry of the sidebar with the keys: the title over it is in sight too"):
        window.go("CRD")
        assert not window.in_sight("Cluster", role="push button"), "the sidebar is not at its end"
        window.key("g", "o")
        window.wait_for("the first entry or its title is out of sight", lambda:
                        window.in_sight("Vue d'ensemble", role="link")
                        and window.in_sight("Cluster", role="push button"))

    with window.step("the title of a section at the keyboard: a ring around its line, and the arrows fold it"):
        def folded():
            # Once it is folded, the title has the count of what it hides.
            return "folded" in window.find(re.compile(r"^Workloads( \d+)?$"), role="push button").states

        window.go("Dimensionnement")
        # The keys go to the sidebar, on the entry of the page. The title is just above.
        window.key("ctrl+1", "k")
        window.shot("the ring of the title of a section")
        window.key("Left")
        window.wait_for("the title does not have the keys", folded)
        window.shot("a section that is folded, with its count")
        window.key("Right")
        window.wait_for("the section stays folded", lambda: not folded())

    for page, name, role, digit in PICKS:
        with window.step(f"{page}: a click on {name}, then a digit, and no ring stays on {name}"):
            def picked(name=name, role=role):
                states = window.find(re.compile(rf"^{name}( \d+)?$"), role=role).states
                return "selected" in states or "checked" in states

            window.go(page)
            window.click(re.compile(rf"^{name}( \d+)?$"), role=role)
            window.wait_for(f"the click does not pick {name}", picked)
            window.key(digit)
            window.wait_for(f"the digit {digit} picks nothing", lambda picked=picked: not picked())
            at = window.focused()
            assert at, "nothing has the keys"
            assert at.role != role, f"the ring is still on {at}"

    with window.step("sort a list by a number: the button says by which one, and gives the first order back"):
        def rows():
            return [row for row in window.rows() if len(row) > 2]

        def counts():
            return [int(row[2]) for row in rows()]

        def names():
            return [row[:2] for row in rows()]

        window.go("ConfigMaps")
        before = window.wait_for("no ConfigMap in the list", names)
        window.click("Data", role="section")
        window.wait_for("the button does not say the order", lambda: window.find("Tri : Data ↑", role="push button"))
        window.wait_for("the rows are not in this order", lambda: counts() and counts() == sorted(counts()))
        window.shot("a list sorted by a number")
        window.click("Tri : Data ↑", role="push button")
        window.wait_for("the button does not say the first order",
                        lambda: window.find("Tri : gravité", role="push button"))
        window.wait_for("the rows do not come back in the first order", lambda: names() == before)

    with window.step("copy a chain with its button: the page says it beside the button"):
        window.palette("oom-killed")
        window.wait_for("the Pod does not open", lambda: window.object() == "oom-killed")
        window.tab("Pourquoi")
        put_clipboard("")
        window.click("Copier la chaîne", role="push button", whole=False)
        window.see("Copié dans le presse-papiers")
        window.shot("a chain that was copied")
        assert "oom-killed" in clipboard(), f"the clipboard has {clipboard()!r}"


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
    after_a_key(window)
