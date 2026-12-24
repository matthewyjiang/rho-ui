"""Each view of views.json opens and is drawn. Also the page's half of the
check that it lacks no control the desktop app has: `ui_tests/same_controls.rs`
is the desktop's, and compare_views.py compares them."""

import json
from pathlib import Path

import pytest

from rho import ROOT

VIEWS = json.loads(Path(__file__).with_name("views.json").read_text())
OUT = ROOT / "target/views-page"


# A page walks through all the views on its way to one that no other opens from.
ENDS = VIEWS.keys() - {view.get("from") for view in VIEWS.values()}


def walk(page, daemon, name):
    """Opens each view on the way to `name`, and writes down its controls."""
    view = VIEWS[name]
    if "from" in view:
        walk(page, daemon, view["from"])
    else:
        width, height = view.get("window", [1200, 1600])  # As the desktop's, TALL.
        page.tab.set_viewport_size({"width": width, "height": height})
        page.wait(f"{name} at its size", lambda: (page.find("page-and-sides") or {"box": [0] * 4})["box"][2:] == [width, height])

    within = {view["within"]} if "within" in view else set()

    def shows():
        """The last thing to load, if it's there."""
        return page.find(view["shows"], lambda e: not e["disabled"] and within <= set(e["path"]))

    if view.get("syncs"):
        daemon.share_settings()
    if view["open"] or "menu" in view:
        assert not shows(), f"{view['shows']} shows before {name} opens, so it can't tell when it has loaded"
    for id in view["open"]:
        page.click(id)
    if "menu" in view:
        page.click(view["menu"], button="right")
    page.tab.mouse.move(0, 0)  # Off what it clicked, whose hover may or may not outlast a menu.
    page.wait(f"{name} to show {view['shows']}", shows)
    page.wait_drawn(view["shows"])

    def drawn():
        shown = ((e["path"][-1], e["label"] or "", bool(e["disabled"])) for e in page.seen()["elements"])
        return sorted(shown)

    controls = [dict(zip(("id", "label", "disabled"), c)) for c in page.wait_still(name, drawn)]
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{name}.json").write_text(json.dumps(controls))


@pytest.mark.parametrize("end", sorted(ENDS))
def test_views_open(page, daemon, end):
    walk(page, daemon, end)
