"""The controls of a custom panel, in the example that uses each of them
(`examples/panels/gallery`) with its own program."""

import re
import shutil

from playwright.sync_api import expect

from page import LIMIT
from rho import ROOT
from test_page import on_a_phone, open_session, open_session_on_a_phone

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
