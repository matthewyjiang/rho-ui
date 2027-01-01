"""Each view of views.json opens and is drawn, and a small phone reaches all
the controls of a phone's. Also the page's half of the check that it lacks no
control the desktop app has: `ui_tests/same_controls.rs` is the desktop's, and
compare_views.py compares them."""

import json
from pathlib import Path

import pytest

from reach import Reach
from rho import ROOT

VIEWS = json.loads(Path(__file__).with_name("views.json").read_text())
OUT = ROOT / "target/views-page"


# A page walks through all the views on its way to one that no other opens from.
ENDS = VIEWS.keys() - {view.get("from") for view in VIEWS.values()}


def walk(page, machine, name, opened, window=None):
    """Opens each view on the way to `name`, and calls `opened` with the name
    of each once it shows. All in a `window` of that size, or their own."""
    view = VIEWS[name]
    if "from" in view:
        walk(page, machine, view["from"], opened, window)
    else:
        page.resize(*window or view.get("window", [1200, 1600]))  # As the desktop's, TALL.
    open_view(page, machine, name)
    opened(name)


def open_view(page, machine, name):
    """Opens view `name` from the one before it."""
    view = VIEWS[name]
    within = {view["within"]} if "within" in view else set()

    def shows():
        """The last thing to load, if it's there."""
        return page.find(view["shows"], lambda e: not e["disabled"] and within <= set(e["path"]))

    if view.get("syncs"):
        machine.daemon.share_settings()
    if view.get("bot"):
        machine.daemon.keep_bot()
    if view.get("panel"):
        machine.add_panel()
    if view["open"] or "menu" in view:
        assert not shows(), f"{view['shows']} shows before {name} opens, so it can't tell when it has loaded"
    search = False
    for id in view["open"]:
        # A command can be below the fold or only partly visible.
        if search:
            page.wait("the command palette", lambda: page.find("command"))
            page.type(id)
        search = id == "show-commands"
        scroll_to(page, id)
        page.click(id)
    if "search" in view:
        page.search_settings(view["search"])
    if "menu" in view:
        page.click(view["menu"], button="right")
    page.tab.mouse.move(0, 0)  # Off what it clicked, whose hover may or may not outlast a menu.
    page.wait(f"{name} to show {view['shows']}", shows)
    page.wait_drawn(view["shows"])


def scroll_to(page, id):
    """Turns the wheel to `id` where a small window's list has it out of view.
    A click still fails if that doesn't bring it into view."""
    width, height = page.tab.viewport_size.values()

    def drawn():
        found = [e for e in page.seen()["elements"] if id in (e["path"][-1], e["label"])]
        # A short window may not have drawn the bottom of the settings list yet.
        if not found and height < 400 and page.find("sidebar-item"):
            page.scroll((0, 0, width, height), down=height / 2)
        return sorted((e["box"][1], e["box"][0], e["visible"]) for e in found)

    found = page.wait_still(id, drawn)
    if not any(visible for _, _, visible in found):
        page.scroll((0, 0, width, height), down=found[0][0] - height / 2)


@pytest.mark.parametrize("end", sorted(ENDS))
def test_views_open(page, machine, end):
    def drawn():
        shown = ((e["path"][-1], e["label"] or "", bool(e["disabled"])) for e in page.seen()["elements"])
        return sorted(shown)

    def write_down(name):
        controls = [dict(zip(("id", "label", "disabled"), c)) for c in page.wait_still(name, drawn)]
        OUT.mkdir(parents=True, exist_ok=True)
        (OUT / f"{name}.json").write_text(json.dumps(controls))

    walk(page, machine, end, write_down)


# The windows of small iPhones, a first SE's screen upright and a later one's on
# its side less Safari's bars, and what is left of them above the keyboard: as
# #738, #779 and #780 fit them.
SMALL = {"upright": ((320, 568), (320, 228)), "on-its-side": ((667, 320), (667, 149))}

# What is out of reach, by view and the ids of its controls. Nothing new goes in.
KNOWN = {"upright": {}, "on-its-side": {}}


@pytest.mark.parametrize("computer", ["phone"], indirect=True)
@pytest.mark.parametrize("size", SMALL)
def test_a_small_phone_reaches_every_control(page, machine, logs, size):
    """None is out of the window for good, in any view of a phone's."""
    window, typing = SMALL[size]
    reach = Reach(page, logs, KNOWN[size])
    # Or a click while the sidebar slides in lands beside it, and shuts it.
    page.tab.emulate_media(reduced_motion="reduce")

    def opened(name):
        reach.look(name)
        if name == "phone-session":
            page.resize(*typing)
            # A page as short but narrower may have no room for the settings.
            for menu in ["phone-session-menu", *(["phone-modes", "phone-models"] if size == "on-its-side" else [])]:
                open_view(page, machine, menu)
                reach.look(menu)
            page.press("Escape")
            page.wait("the menu to go", lambda: not page.find(VIEWS[menu]["shows"]))
            page.resize(*window)

    try:
        for end in sorted(filter(on_a_phone, ENDS)):
            reach.reload()
            walk(page, machine, end, opened, window)
        reach.reload()
        type_on_a_phone(page, reach.look, window, typing)
    finally:  # Also where a view didn't open, maybe as its button is one.
        reach.check()
    assert KNOWN[size].keys() <= reach.lost.keys(), "KNOWN names a view this doesn't open"


def on_a_phone(name):
    view = VIEWS[name]
    return on_a_phone(view["from"]) if "from" in view else name == "phone"


def type_on_a_phone(page, look, window, typing):
    """What views.json can't open, as its steps are clicks alone: a request
    for a secret, find, and a long message."""
    page.resize(*window)
    page.click("toggle-sidebar")
    page.click("new")
    page.click("Session")
    page.wait("the sidebar to go", lambda: not page.find("sidebar"))
    page.click("input-state")
    # Only the page that began a session is asked for its secrets.
    page.type("secret")
    page.wait("the text", lambda: page.value("composer") == "secret")
    page.click("composer-send")
    page.wait("the request", lambda: page.find("secret-save"))
    page.resize(*typing)
    look("secret")
    page.resize(*window)
    page.click("approval-decline")
    page.wait("the reply", lambda: page.says("you declined"))
    page.wait("the turn's end", lambda: page.find("composer-send"))

    page.press("Mod+f")
    page.wait("find", lambda: page.find("find-bar"))
    page.resize(*typing)
    look("find")
    page.press("Escape")
    page.wait("find to go", lambda: not page.find("find-bar"))
    page.resize(*window)

    page.click("input-state")
    page.resize(*typing)
    for _ in range(12):
        page.type("line")
        page.press("Shift+Enter")
    page.wait("the message", lambda: (page.value("composer") or "").count("line") == 12)
    look("long-message")
