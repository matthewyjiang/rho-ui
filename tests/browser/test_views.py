"""Each view of views.json opens and is drawn. Also the page's half of the
check that it lacks no control the desktop app has: `ui_tests/same_controls.rs`
is the desktop's, and compare_views.py compares them."""

import json
from pathlib import Path

import pytest

from rho import ROOT

VIEWS = json.loads(Path(__file__).with_name("views.json").read_text())
OUT = ROOT / "target/views-page"


def go_to(page, name):
    view = VIEWS[name]
    if "from" in view:
        go_to(page, view["from"])
    for id in view["open"]:
        page.click(id)
    page.wait_drawn(view["shows"])


@pytest.mark.parametrize("name", VIEWS)
def test_a_view_opens(page, name):
    page.tab.set_viewport_size({"width": 1200, "height": 800})  # As the desktop's.
    go_to(page, name)

    def drawn():
        shown = ((e["path"][-1], e["label"] or "", bool(e["disabled"])) for e in page.seen()["elements"])
        return sorted(shown)

    controls = [dict(zip(("id", "label", "disabled"), c)) for c in page.wait_still(name, drawn)]
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{name}.json").write_text(json.dumps(controls))
