"""The controls of a custom panel, most of it in the example that uses each of
them (`examples/panels/gallery`) with its own program."""

import re
import shutil

import pytest
from playwright.sync_api import expect

from page import LIMIT
from rho import ROOT
from test_page import on_a_phone, open_session, open_session_on_a_phone
from test_panels import Folder

expect.set_options(timeout=LIMIT * 1000)


def install(machine):
    """Gives `machine`'s user the example."""
    shutil.copytree(ROOT / "examples/panels/gallery", machine.home / ".config/rho-ui/panels/gallery")


def test_a_panels_actions_say_how_they_went(page, machine):
    """A press runs once, and what fails says why where the user looks: over
    the panel, or in its dialog, which stays open until it went well. The
    keyboard goes back to what opened a menu or a dialog."""
    install(machine)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-gallery")
    panel = page.tab.locator(".rho-panel")
    more = panel.get_by_role("button", name="More").first
    more.focus()
    page.press("Enter")
    panel.get_by_role("menuitem", name="Publish").click()
    expect(panel.get_by_role("alert")).to_contain_text("wants a version number")
    panel.get_by_role("button", name="Close").click()

    more.focus()
    page.press("Enter")
    page.press("ArrowUp")
    page.press("Enter")
    dialog = panel.get_by_role("alertdialog")
    expect(dialog).to_be_visible()
    page.press("Escape")
    expect(dialog).to_have_count(0)
    expect(more).to_be_focused()

    builds = panel.get_by_role("button", name=re.compile("#[0-9]"))
    before = builds.count()
    panel.get_by_role("button", name="New…").click()
    title = dialog.get_by_role("textbox", name="Title")
    title.fill("Update the icons")
    page.press("Enter")
    expect(dialog.get_by_role("alert")).to_be_visible()
    title.fill("Something new")
    # Twice, of which only the first counts: the program would refuse a second.
    page.press("Enter")
    page.press("Enter")
    expect(dialog).to_have_count(0)
    expect(builds).to_have_count(before + 1)
    expect(panel.get_by_role("alert")).not_to_contain_text("already")


EVERYWHERE = """
import {
  Button, Checkbox, Dialog, Field, Menu, MenuItem, Panel, Row, Search, Segmented, Select, signal, Switch, Tabs, Toolbar,
} from "rho-ui";
const no = () => {};
const where = signal("Panel");
const All = () => (
  <>
    <Search value="" placeholder="Search" onChange={no} />
    <Select label="Select" choices={["a"]} value="a" onChange={no} />
    <Segmented label="Segmented" choices={["one", "two"]} value="one" onChange={no} />
    <Tabs label="Tabs" choices={["first", "second"]} value="first" onChange={no} />
    <Field label="Field" value="" onChange={no} />
    <Field label="Long" lines={3} value="" onChange={no} />
    <Checkbox label="Checkbox" checked onChange={no} />
    <Switch label="Switch" checked onChange={no} />
    <Menu label="Menu"><MenuItem label="Item" onPress={no} /></Menu>
    <Button label="Button" onPress={no} />
  </>
);
export default () => (
  <Panel>
    {where() === "Panel" && <All />}
    {where() === "Row" && <Row title="Open"><All /></Row>}
    <Button label="In a row" onPress={() => where.set("Row")} />
    <Button label="In a dialog" onPress={() => where.set("Dialog")} />
    <Toolbar><Dialog open={where() === "Dialog"} title="Dialog" onClose={() => where.set("")}><All /></Dialog></Toolbar>
  </Panel>
);
"""


def test_a_control_is_as_high_wherever_it_stands(page, machine):
    """Right in a panel, whose column has height to spare, in what a row opens
    to and in a dialog, also one that is written in a toolbar."""
    Folder(machine, EVERYWHERE)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    panel = page.tab.locator(".rho-panel")
    names = {"textbox": ["Search", "Field", "Long"], "combobox": ["Select"], "radiogroup": ["Segmented"], "tablist": ["Tabs"],
             "checkbox": ["Checkbox"], "switch": ["Switch"], "button": ["Menu", "Button"]}

    def heights():
        """Of each control, or of the frame around a text."""
        found = {}
        for role, those in names.items():
            for name in those:
                control = panel.get_by_role(role, name=name, exact=True)
                control = control.locator("../..") if role == "textbox" else control
                found[name] = control.bounding_box()["height"]
        return found

    expect(panel.get_by_role("textbox", name="Search")).to_be_visible()
    alone = heights()
    assert max(high for name, high in alone.items() if name != "Long") < 40, alone
    panel.get_by_role("button", name="In a row").click()
    panel.get_by_role("button", name="Open", exact=True).click()
    assert heights() == pytest.approx(alone, abs=1), "but for how a half pixel is rounded"
    panel.get_by_role("button", name="In a dialog").click()
    expect(panel.get_by_role("dialog")).to_be_visible()
    assert heights() == pytest.approx(alone, abs=1), "but for how a half pixel is rounded"


@on_a_phone
def test_a_panels_dialog_stays_above_a_phones_keyboard(page, machine):
    """With the keyboard up, all of a dialog is in what is left of the panel,
    and so is a menu that opens at its end."""
    install(machine)
    page.tab.set_viewport_size({"width": 320, "height": 568})
    open_session_on_a_phone(page)
    page.tap("toggle-right-panel")
    page.tap("open-panel-gallery")
    panel = page.tab.locator(".rho-panel")

    def inside(what):
        """Whether `what` is within the panel, on both axes."""
        box, room = what.bounding_box(), panel.bounding_box()
        return box and all(
            box[at] >= room[at] and box[at] + box[side] <= room[at] + room[side]
            for at, side in (("x", "width"), ("y", "height"))
        )

    panel.get_by_role("button", name="More").last.tap()
    menu = panel.get_by_role("menu")
    page.wait("the whole menu", lambda: inside(menu))
    page.press("Escape")
    panel.get_by_role("button", name="New…").tap()
    dialog = panel.get_by_role("alertdialog")
    dialog.get_by_role("textbox", name="Title").tap()
    whole = panel.bounding_box()["height"]
    page.cover(300)
    page.wait("room for the keyboard", lambda: panel.bounding_box()["height"] < whole)
    for part in (dialog.get_by_role("textbox"), dialog.get_by_role("button", name="Add")):
        page.wait("the dialog above the keyboard", lambda part=part: inside(part))
