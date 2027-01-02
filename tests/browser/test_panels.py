"""A custom panel in the page: a folder beside the settings, whose view nsh
draws in an element over the canvas."""

import contextlib
import io
import json
import shutil
import sqlite3

import pytest
from PIL import Image

from page import middle
from test_page import on_a_phone, open_session, open_session_on_a_phone

VIEW = """
import { act, data, List, Panel, Text } from "rho-ui";
const answer = data<{ rows: { id: number; title: string }[] }>();
export default () => (
  <Panel><List items={answer().rows} empty="Nothing here.">{(row) => <Text>{row().title}</Text>}</List></Panel>
);
"""
WITH_FIELD = 'import { Field, signal } from "rho-ui"; const typed = signal("");' + VIEW.replace(
    "<Panel>", '<Panel><Field label="Yours" value={typed()} onChange={typed.set} />'
)
# It answers what `rows.json` beside it says.
PROGRAM = """
import json, pathlib
rows = pathlib.Path("rows.json").read_text()
print(json.dumps({"data": {"rows": json.loads(rows)}}))
"""


class Folder:
    """The panel "rows" of `machine`'s user."""

    def __init__(self, machine, view=VIEW):
        self.at = machine.home / ".config/rho-ui/panels/rows"
        self.at.mkdir(parents=True)
        self.show("first", "second")
        (self.at / "rows.py").write_text(PROGRAM)
        (self.at / "view.tsx").write_text(view)
        config = {"title": "Rows", "icon": "inbox", "command": ["python3", "rows.py"]}
        (self.at / "panel.json").write_text(json.dumps(config))

    def show(self, *titles):
        rows = [{"id": id, "title": title} for id, title in enumerate(titles)]
        (self.at / "rows.json").write_text(json.dumps(rows))


def shown(page):
    """What the panel's element says."""
    return page.tab.locator(".rho-panel").inner_text()


def open_rows(page):
    """Opens the panel in the session on screen, and waits for its rows."""
    page.click("open-panel-rows")
    page.wait("the rows", lambda: page.tab.locator(".rho-panel").count() and "second" in shown(page))


def test_a_panel_draws_its_data_and_follows_it(page, machine):
    folder = Folder(machine)
    open_session(page)
    page.click("toggle-right-panel")
    open_rows(page)
    folder.show("first", "another")
    page.wait("the new row", lambda: "another" in shown(page))
    # Chromium once left out the header above it, but not in a picture of that.
    window = Image.open(io.BytesIO(page.tab.screenshot())).convert("RGB")
    header = window.crop(page.find("panel-tab-custom")["box"])
    assert len(header.getcolors(header.width * header.height)) > 1


def test_a_list_keeps_its_place_through_an_update(page, machine):
    folder = Folder(machine)
    titles = ["first", "second", *(f"row {n}" for n in range(200))]
    folder.show(*titles)
    open_session(page)
    page.click("toggle-right-panel")
    open_rows(page)
    left, top, right, bottom = page.wait("the panel", lambda: page.find("panel-view"))["box"]
    page.scroll((left, top, right, bottom), down=1500)

    def places():
        """Where the rows in view are."""
        return page.tab.evaluate("""() => [...document.querySelectorAll('.rho-panel *')]
            .filter(e => !e.children.length && /^row \\d+$/.test(e.textContent))
            .map(e => [e.textContent, Math.round(e.getBoundingClientRect().top)])
            .filter(([, top]) => top > 100 && top < 700).sort()""")

    before = page.wait_still("the rows further down", lambda: "row 0" not in dict(places()) and places())
    changed = before[len(before) // 2][0]
    titles[titles.index(changed)] = "row 999"
    folder.show(*titles)
    page.wait("the update", lambda: "row 999" in dict(places()))
    tops = {"row 999": dict(before)[changed], **{row: top for row, top in before if row != changed}}
    assert dict(places()) == tops


def test_a_menu_and_a_dialog_lie_over_the_panel(page, machine):
    """The panel is an element over the canvas, which draws them."""
    Folder(machine).show("first", "second", *(f"row {n}" for n in range(200)))
    open_session(page)
    page.click("toggle-right-panel")
    open_rows(page)
    page.tab.mouse.move(0, 0)
    alone = page.picture("panel-view")

    def hit(x, y):
        return page.tab.evaluate("([x, y]) => document.elementFromPoint(x, y)?.localName", [x, y])

    page.click("panel-surfaces")
    left, top, right, bottom = page.wait_still("the menu", lambda: page.find("popup-menu"))["box"]
    page.wait("the hole", lambda: hit((left + right) / 2, bottom - 20) == "canvas")
    panel = page.find("panel-view")["box"]
    spot = int((left + right) / 2 - panel[0]), int(bottom + 2 - panel[1])
    lit, shaded = alone.getpixel(spot), page.picture("panel-view").getpixel(spot)
    assert sum(shaded) < sum(lit), "the menu's shadow falls on the panel"
    # A press on the panel closes it, as one on the canvas does.
    page.tab.mouse.click((left + right) / 2, bottom + 100)
    page.tab.mouse.move(0, 0)
    page.wait("the panel to be whole", lambda: page.picture("panel-view").tobytes() == alone.tobytes())

    page.click("composer")
    page.click("show-commands")
    page.wait("the palette", lambda: page.find("command"))

    def dimmed():
        """The panel still shows its text, in other colors."""
        now = page.picture("panel-view").convert("L").getextrema()
        return now != alone.convert("L").getextrema() and now[1] - now[0] > 40

    page.wait("the panel under it", dimmed)
    page.press("Escape")

    # A theme chosen in a dialog changes that color too.
    page.click("open-settings")
    page.click("Appearance")
    page.click("appearance-light")

    def as_the_header():
        window = Image.open(io.BytesIO(page.tab.screenshot())).convert("RGB")
        left, top, right, bottom = page.find("panel-view")["box"]
        header, panel = window.getpixel((right - 80, top - 10)), window.getpixel((right - 5, bottom - 5))
        return header == panel and min(panel) > 128

    page.wait("the light theme's", as_the_header)


CHOICES = """
import { Button, copy, data, openLink, Panel, saved, Text } from "rho-ui";
const filter = saved("filter", "all");
export default () => (
  <Panel>
    <Text>second: {filter()} {data()().rows.length}</Text>
    <Button label="Filter" onPress={() => filter.set("mine")} />
    <Button label="Link" onPress={() => openLink("https://example.com/")} />
    <Button label="Copy" onPress={() => copy("T-1").then(() => filter.set("copied"))} />
  </Panel>
);
"""


def kept(machine):
    """The values that the server keeps for the panels, as JSON."""
    state = machine.home / ".local/state/rho-ui/state.sqlite3"
    with contextlib.closing(sqlite3.connect(state)) as db:
        return [value for (value,) in db.execute("SELECT value FROM panels")]


def test_a_panel_keeps_choices_opens_links_and_copies(page, machine):
    """In this browser, whose own rules want a press behind the last two."""
    Folder(machine, CHOICES)
    open_session(page)
    page.click("toggle-right-panel")
    open_rows(page)
    panel = page.tab.locator(".rho-panel")
    page.context.route("https://example.com/", lambda route: route.fulfill(body="The ticket", content_type="text/html"))
    with page.context.expect_page() as opened:
        panel.get_by_text("Link").click()
    opened.value.get_by_text("The ticket").wait_for()
    panel.get_by_text("Copy").click()
    page.wait("the copy", lambda: "second: copied" in shown(page))
    assert page.clipboard() == "T-1"
    panel.get_by_text("Filter").click()
    page.wait("the choice", lambda: "second: mine" in shown(page))
    page.wait("the server to keep it", lambda: '"mine"' in kept(machine))
    page.reload()
    page.wait("the choice again", lambda: panel.count() and "second: mine" in shown(page))


MARKDOWN = """
import { data, Markdown, Panel } from "rho-ui";
const answer = data<{ rows: { title: string }[] }>();
export default () => <Panel><Markdown text={answer().rows.map((row) => row.title).join("\\n\\n")} /></Panel>;
"""


def test_markdown_loads_no_picture_and_colors_code_in_the_theme(page, machine):
    """A picture's server would learn who looks."""
    asked = []
    page.context.on("request", lambda request: asked.append(request.url))
    picture = '![a chart](https://pictures.invalid/a.png) <img src="https://pictures.invalid/b.png" alt="a plan">'
    Folder(machine, MARKDOWN).show(picture, "```rust\nlet n = 1; // second\n```")
    open_session(page)
    page.click("toggle-right-panel")
    open_rows(page)
    assert "a chart" in shown(page) and "a plan" in shown(page)

    def colors():
        """Of the keyword and the comment, once they have some."""
        found = page.tab.evaluate("""() => [...document.querySelectorAll('.rho-panel *')]
            .filter(e => !e.children.length && ['let', '// second'].includes(e.textContent.trim()))
            .map(e => getComputedStyle(e).color)""")
        return len(set(found)) == 2 and found

    dark = page.wait("the colors", colors)
    page.click("open-settings")
    page.click("Appearance")
    page.click("appearance-light")
    page.wait("the light theme's", lambda: (light := colors()) and not set(light) & set(dark))
    assert not [url for url in asked if "pictures.invalid" in url]


def test_a_player_that_did_not_load_is_tried_again(page, machine):
    Folder(machine)
    page.tab.route("**/nsh/nsh.js", lambda route: route.abort(), times=1)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    page.wait("the browser's error", lambda: page.problems)
    page.problems.clear()
    page.wait("Retry", lambda: page.find("panel-retry"))
    page.click("panel-retry")
    page.wait("the rows", lambda: page.tab.locator(".rho-panel").count() and "second" in shown(page))


@pytest.mark.parametrize("when", ["first draw", "new data", "later", "in a promise"])
def test_a_crash_of_the_engine_is_the_panels_alone(page, machine, when):
    """The app goes on, and Retry draws the panel with a new engine."""
    folder = Folder(machine)
    call = "  eventJson(id, name, json) {\n"
    # It reads past the end of its memory.
    crash = "if (globalThis.crashes && json.includes('\"data\"')) { crashes = false; this.call((wasm) => wasm.nsh_event(0, -9, 9, -9, 9)); }"

    def let_in(route):
        script = route.fetch().text()
        assert call in script
        route.fulfill(body=script.replace(call, f"{call}globalThis.player = this; {crash}\n"), content_type="text/javascript")

    page.tab.route("**/nsh/nsh.js", let_in)
    hears = page._heard
    # Any other error fails the test.
    page._heard = lambda kind, text, source="": "nsh" in text or hears(kind, text, source)
    open_session(page)
    page.click("toggle-right-panel")
    if when != "first draw":
        open_rows(page)
    if when == "in a promise":  # Only nsh hears of it then.
        page.tab.evaluate("player.reportPanic('no memory')")
    else:
        page.tab.evaluate("globalThis.crashes = true")
    if when == "first draw":
        page.click("open-panel-rows")
    elif when == "new data":
        folder.show("first", "second", "third")
    elif when == "later":
        page.tab.evaluate("""setTimeout(() => player.eventJson(0, "none", '"data"'))""")
    page.click("panel-retry")
    page.wait("the rows", lambda: page.tab.locator(".rho-panel").count() and "second" in shown(page))
    folder.show("first", "last")
    page.wait("the new row", lambda: "last" in shown(page))


def test_tab_goes_into_the_panel_and_out(page, machine):
    Folder(machine, WITH_FIELD)
    open_session(page)
    page.click("toggle-right-panel")
    open_rows(page)

    def inside():
        return page.tab.evaluate("Boolean(document.activeElement.closest('.rho-panel'))")

    for key in ("Tab", "Shift+Tab"):
        page.click("composer")
        steps = 0
        while not inside():
            assert (steps := steps + 1) < 60, f"{key} never got to the panel"
            page.press(key)
            page.frame()
        page.type("x")
        page.wait("what is typed", lambda: "x" in page.tab.locator(".rho-panel input").input_value())
        page.press(key)
        page.wait("the keyboard to leave the panel", lambda: not inside())
        for _ in range(5):  # On through the app, not back into the panel.
            page.press(key)
            page.frame()
            assert not inside(), f"{key} goes on from the panel"


def test_the_apps_shortcuts_go_on_after_a_click_in_the_panel(page, machine):
    """Nothing in the page has the keyboard then, nor once a panel that had it goes."""
    folder = Folder(machine, WITH_FIELD)
    open_session(page)
    page.click("toggle-right-panel")
    open_rows(page)
    page.tab.locator(".rho-panel").get_by_text("second").click()
    page.press("Mod+b")
    page.wait("the sidebar to go", lambda: not page.find("sidebar-filter"))
    page.tab.locator(".rho-panel input").click()
    shutil.rmtree(folder.at)
    page.wait("the panel to go", lambda: not page.tab.locator(".rho-panel").count())
    page.press("Mod+b")
    page.wait("the sidebar", lambda: page.find("sidebar-filter"))


def test_a_closed_panels_engine_draws_the_next(page, machine):
    """nsh never gives an engine's memory back."""
    Folder(machine)
    engines = []
    page.tab.on("request", lambda request: request.url.endswith("/nsh/nsh.wasm") and engines.append(request))
    open_session(page)
    page.click("toggle-right-panel")
    for tab in ("panel-tab-custom", "panel-tab-custom-2", "panel-tab-custom-3"):
        open_rows(page)
        # × takes the icon's place under the mouse.
        page.tab.mouse.move(*middle(page.find(tab)["box"]))
        page.click(f"close-{tab}")
        page.wait("the panel to go", lambda: not page.tab.locator(".rho-panel").count())
    assert len(engines) == 1


@on_a_phone
def test_a_panel_opens_on_a_phone(page, machine):
    Folder(machine)
    open_session_on_a_phone(page)
    page.tap("toggle-right-panel")
    page.tap("open-panel-rows")
    page.wait("the rows", lambda: page.tab.locator(".rho-panel").count() and "second" in shown(page))

    def move(what):
        page.tab.evaluate("""what => {
            for (const [name, value] of Object.entries(what)) Object.defineProperty(visualViewport, name, { value, configurable: true });
            visualViewport.dispatchEvent(new Event("scroll"));
        }""", what)

    def top():
        return page.tab.evaluate("document.querySelector('.rho-panel').getBoundingClientRect().top")

    # An iPhone leaves the page scrolled once its keyboard is gone.
    move({"height": 600})
    page.wait("the shorter page", lambda: page.find("panel-view")["box"][3] <= 600)
    before = top()
    move({"pageTop": 30})
    page.wait("the panel to follow", lambda: top() == before + 30)
