"""The controls of a custom panel, most of it in the example that uses each of
them (`examples/panels/gallery`) with its own program."""

import contextlib
import json
import re
import shutil
import sqlite3
import time

import pytest
from playwright.sync_api import expect

from page import LIMIT, middle
from rho import ROOT
from test_page import on_a_phone, open_session, open_session_on_a_phone
from test_panels import Folder, kept

expect.set_options(timeout=LIMIT * 1000)


def install(machine, example="gallery"):
    """Gives `machine`'s user the example."""
    return shutil.copytree(ROOT / "examples/panels" / example, machine.home / ".config/rho-ui/panels" / example)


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


def test_the_starter_adds_what_was_typed_once(page, machine):
    """Authors copy it. Enter and Add are two controls, so neither waits for
    the other's action, and typing goes on during Add's. What the program
    refuses is back in the field."""
    folder = install(machine, "starter")
    config = json.loads((folder / "panel.json").read_text())
    act = '[ "$1" = show ] || { echo >> asked; while [ -e hold ]; do sleep 0.05; done; [ ! -e refuse ] || exit 1; }'
    config["command"] = ["sh", "-c", f'{act}; exec python3 todo.py "$1"', "todo"]
    (folder / "panel.json").write_text(json.dumps(config))
    hold, asked = folder / "hold", folder / "asked"

    def adds():
        return len(asked.read_text().splitlines()) if asked.exists() else 0

    hold.touch()
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-starter")
    panel = page.tab.locator(".rho-panel")
    title, add = panel.get_by_role("textbox", name="New"), panel.get_by_role("button", name="Add")
    title.fill("Water the plants")
    page.press("Enter")
    page.wait("the first to-do to be asked for", adds)
    add.click(force=True)
    hold.unlink()
    expect(panel.get_by_text("Water the plants")).to_have_count(1)
    expect(title).to_have_value("")

    hold.touch()
    title.fill("Call José back")
    before = adds()
    add.click()
    page.wait("the second to be asked for", lambda: adds() > before)
    title.fill("Buy milk")
    hold.unlink()
    expect(panel.get_by_text("Call José back")).to_be_visible()
    expect(title).to_have_value("Buy milk")

    (folder / "refuse").touch()
    page.press("Enter")
    expect(panel.get_by_role("alert")).to_be_visible()
    expect(title).to_have_value("Buy milk")
    with contextlib.closing(sqlite3.connect(folder / "todos.db")) as db:
        assert db.execute("SELECT title FROM todos").fetchall() == [("Water the plants",), ("Call José back",)]


def test_the_gallerys_settings_stay_as_typed_on_another_tab(page, machine):
    """The tab's part is made anew each time it shows."""
    install(machine)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-gallery")
    panel = page.tab.locator(".rho-panel")
    panel.get_by_role("tab", name="Settings").click()
    panel.get_by_role("textbox", name="Notes").fill("Ask Ada first")
    panel.get_by_role("tab", name="Builds").click()
    panel.get_by_role("tab", name="Settings").click()
    expect(panel.get_by_role("textbox", name="Notes")).to_have_value("Ask Ada first")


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


COUNTING = """
import { act, Button, data, Dialog, Field, Panel, Segmented, signal, Text } from "rho-ui";
const program = data();
const note = signal("");
const asking = signal("");
const Ask = (props) => (
  <Dialog open={props.open} title={`${props.verb} it?`} onClose={() => asking.set("")}
    confirm={{ label: props.verb, onPress: () => act(props.verb) }}>
    <Text>It starts again.</Text>
  </Dialog>
);
const Step = (props) => (
  <Dialog open={props.open} title={props.name} onClose={() => asking.set("")} confirm={{ label: "Go on", onPress: () => { if (props.next) asking.set(props.next); } }} />
);
const Opens = (props) => <Button label={`${props.verb}…`} onPress={() => asking.set(props.verb)} />;
const kinds = ["All", "Bugs", "Ideas", "Questions", "Waiting", "Closed"].map((name) => ({ value: name, label: `${name} 334` }));
export default () => (
  <Panel>
    <Text>{`Count ${program().count}`}</Text>
    <Segmented label="Kind" choices={kinds} value="All" onChange={() => {}} />
    {program().ready && <Field label="Note" value={note()} onChange={note.set} />}
    <Opens verb="Reset" />
    <Ask verb="Reset" open={asking() === "Reset"} />
    <Opens verb="Clear" />
    {asking() === "Clear" && <Ask verb="Clear" open />}
    <Opens verb="Bare" />
    {asking() === "Bare 2" && <Step open name="Bare 2" next="" />}
    {asking() === "Bare" && <Step open name="Bare" next="Bare 2" />}
    <Opens verb="Same" />
    <Step open={asking() === "Same"} name="Same" next="Same 2" />
    <Step open={asking() === "Same 2"} name="Same 2" next="Same 3" />
    <Step open={asking() === "Same 3"} name="Same 3" next="Same 1" />
    <Step open={asking() === "Same 1"} name="Same 1" next="" />
    <Opens verb="Redraw" />
    {[program().count].map(() => <Ask verb="Redraw" open={asking() === "Redraw"} />)}
  </Panel>
);
"""
# Counts how often it is asked. An act goes on until the file "go" is there.
COUNTER = """
import json, sys, time
from pathlib import Path
here = Path(__file__).parent
count = here / "count"
if sys.argv[-1] == "act":
    while not (here / "go").exists():
        time.sleep(0.05)
else:
    count.write_text(str(int(count.read_text()) + 1 if count.exists() else 1))
print(json.dumps({"data": {"count": int(count.read_text()), "ready": True}}))
"""


def open_counting(page, machine):
    """The panel of `COUNTING`, its folder, and a wait for its next data."""
    folder = Folder(machine, COUNTING).at
    (folder / "rows.py").write_text(COUNTER)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    panel = page.tab.locator(".rho-panel")

    def next_data():
        seen = panel.get_by_text(re.compile("^Count")).inner_text()
        expect(panel.get_by_text(seen, exact=True)).to_have_count(0)

    expect(panel.get_by_role("textbox", name="Note")).to_be_visible()
    return panel, folder, next_data


def test_typing_goes_on_as_data_comes(page, machine):
    """In a field behind a condition that reads the data and stays true."""
    panel, _, next_data = open_counting(page, machine)
    note = panel.get_by_role("textbox", name="Note")
    note.click()
    for part in ("one ", "two ", "three"):
        page.tab.keyboard.type(part)
        next_data()
    expect(note).to_have_value("one two three")


PICKING = """
import { Button, data, Each, Field, If, Panel, signal, Text } from "rho-ui";
const answer = data();
const id = signal(0);
const saved = signal("nothing");
const picked = () => answer().rows.find((row) => row.id === id());
const Edit = (props) => {
  const draft = signal(props.item.title);
  return (
    <>
      <Field label="Title" value={draft()} onChange={draft.set} />
      <Button label="Save" onPress={() => saved.set(`${props.item.id}: ${draft()}`)} />
    </>
  );
};
export default () => (
  <Panel>
    {picked() ? <Text>{`Picked ${picked().title}`}</Text> : null}
    <If when={!picked() || id() > 5} else={<Text>Some</Text>}><Text>None</Text></If>
    <Text>{`Saved ${saved()}`}</Text>
    <Each of={picked() ? [picked()] : []} key={(item) => item.id}>{(item) => <Edit item={item()} />}</Each>
    <Button label="Clear" onPress={() => id.set(9)} />
    <Button label="Next" onPress={() => id.set((id() + 1) % 10)} />
  </Panel>
);
"""


def test_a_form_belongs_to_the_item_it_was_opened_for(page, machine):
    """In an `Each`, typing goes on as data comes in, and another item gets a
    form of its own, so that none is saved with another's words."""
    folder = Folder(machine, PICKING)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    panel = page.tab.locator(".rho-panel")
    field = panel.get_by_role("textbox", name="Title")
    expect(field).to_have_value("first")
    field.click()
    page.press("End")
    page.tab.keyboard.type(" one")
    folder.show("renamed", "second")
    expect(panel.get_by_text("Picked renamed")).to_be_visible()
    page.tab.keyboard.type(" more")
    expect(field).to_have_value("first one more")
    panel.get_by_role("button", name="Next").click()
    expect(panel.get_by_text("Picked second")).to_be_visible()
    expect(field).to_have_value("second")
    panel.get_by_role("button", name="Save").click()
    expect(panel.get_by_text("Saved 1: second")).to_be_visible()
    panel.get_by_role("button", name="Clear").click()
    expect(panel.get_by_text("None", exact=True)).to_be_visible()
    expect(field).to_have_count(0)
    panel.get_by_role("button", name="Next").click()
    expect(field).to_have_value("renamed")


def test_a_dialog_closes_after_its_own_action(page, machine):
    """Also when new data drew it anew meanwhile, but not one that was opened
    since the user closed it."""
    panel, folder, next_data = open_counting(page, machine)
    dialog = panel.get_by_role("alertdialog")

    def ask(verb):
        panel.get_by_role("button", name=f"{verb}…").click()
        dialog.get_by_role("button", name=verb, exact=True).click()

    ask("Redraw")
    next_data()
    (folder / "go").touch()
    expect(dialog).to_have_count(0)

    for verb in ("Reset", "Clear"):
        (folder / "go").unlink()
        ask(verb)
        page.press("Escape")
        expect(dialog).to_have_count(0)
        panel.get_by_role("button", name=f"{verb}…").click()
        again = dialog.get_by_role("button", name=verb, exact=True)
        expect(again).to_have_attribute("aria-busy", "true")
        (folder / "go").touch()
        expect(again).not_to_have_attribute("aria-busy", "true")
        # One that closes is there for a moment more, and the act itself brings data.
        next_data()
        next_data()
        expect(dialog).to_be_visible()
        page.press("Escape")
        expect(dialog).to_have_count(0)


def test_a_dialogs_action_can_open_the_next(page, machine):
    """Whichever of them comes first in the view."""
    panel, _, _ = open_counting(page, machine)
    dialog = panel.get_by_role("alertdialog")
    for steps in (["Bare", "Bare 2"], ["Same", "Same 2", "Same 3", "Same 1"]):
        panel.get_by_role("button", name=f"{steps[0]}…").click()
        for step in steps:
            expect(dialog).to_have_count(1)
            expect(dialog).to_have_accessible_name(step)
            dialog.get_by_role("button", name="Go on").click()
        expect(dialog).to_have_count(0)


def test_segments_show_all_their_words(page, machine):
    panel, _, _ = open_counting(page, machine)
    # nsh cuts a text that has no room, and ends it with "…".
    kinds = ("All", "Bugs", "Ideas", "Questions", "Waiting", "Closed")
    expect(panel.get_by_role("radio")).to_have_text([f"{kind} 334" for kind in kinds])


STEADY = """
import {
  Button, Checkbox, Dialog, Each, Field, Footer, If, List, Menu, MenuItem, Notice, Panel, Row, Search, Segmented, Select, signal, Switch, Tabs, Text, Toolbar,
} from "rho-ui";
const tick = signal(0);
const same = (value) => { tick(); return value; };
const Clock = () => { setInterval(() => tick.set(tick() + 1), 100); return <Text>{`Tick ${tick()}`}</Text>; };
const choices = () => same(["one", "two"].map((value) => ({ value, label: `The ${value}` })));
const rows = () => same([{ id: 1 }, { id: 2 }]);
const form = signal(null);
const write = (typed) => form.set({ ...form(), ...typed });
const no = () => {};
export default () => (
  <Panel>
    <Tabs label="Tabs" choices={choices()} value={same("one")} onChange={no} />
    <Toolbar end={same(true) && <Button label="End" onPress={no} />}>
      <Search value={same("a")} placeholder={same("Search")} onChange={no} />
      <Button icon={same("plus")} name={same("Add it")} look={same("ghost")} disabled={same(false)} onPress={same(no)} />
    </Toolbar>
    <Clock />
    <Button label="Form…" onPress={() => form.set({ first: "", second: "" })} />
    <Segmented label="Segmented" choices={choices()} value={same("one")} onChange={no} />
    <Select label="Select" choices={choices()} value={same("one")} onChange={no} />
    <Field label={same("Field")} value={same("a")} error={same("Wrong")} disabled={same(false)} onChange={no} />
    <Checkbox label={same("Checkbox")} checked={same(true)} disabled={same(false)} onChange={no} />
    <Switch label={same("Switch")} checked={same(true)} disabled={same(false)} onChange={no} />
    <Notice tone={same("warning")} onClose={same(no)}>{same("Notice")}</Notice>
    <Menu label={same("Menu")}>{same(true) && <MenuItem label={same("Item")} checked={same(true)} onPress={no} />}</Menu>
    <Row title={same("Row")} icon={same("file")} note={same("note")} end={same(true) && <Button label="At end" onPress={no} />}
      menu={<MenuItem label="In menu" onPress={no} />}><Text>Open</Text></Row>
    <List items={rows()} empty={same("None")}>{(item) => <Row title={same(`Item ${item().id}`)} end={<Button label="Do" onPress={no} />}><Text>In</Text></Row>}</List>
    <If when={same(true)}><Button label="In if" onPress={no} /></If>
    <Each of={rows()} key={(item) => item.id}>{(item) => <Button label={`Each ${item().id}`} onPress={no} />}</Each>
    <Footer><Button label={same("Foot")} onPress={no} /></Footer>
    <Dialog open={!!form()} title={same("Form")} onClose={() => form.set(null)} confirm={{ label: same("Save"), disabled: !form()?.second, onPress: no }}>
      <Field label="First" value={form()?.first ?? ""} onChange={(first) => write({ first })} />
      <Field label="Second" value={form()?.second ?? ""} onChange={(second) => write({ second })} />
    </Dialog>
  </Panel>
);
"""


def test_controls_stay_while_what_they_read_is_worked_out_anew(page, machine):
    """Of each kind, with values that come out the same, as when data comes in.
    One made anew loses the keyboard, its menu or its tooltip."""
    Folder(machine, STEADY)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    panel = page.tab.locator(".rho-panel")
    expect(panel.get_by_role("button", name="Foot")).to_be_visible()

    def stay():
        """Those there now, while the values are worked out a few times."""
        page.tab.evaluate("""() => { globalThis.controls = [...document.querySelectorAll(".rho-panel :is([role], input, button)")]; }""")
        for _ in range(3):
            seen = panel.get_by_text(re.compile("^Tick")).first.inner_text()
            expect(panel.get_by_text(seen, exact=True)).to_have_count(0)
        gone = """() => controls.filter((it) => !it.isConnected).map((it) => it.getAttribute("role") + " " + (it.ariaLabel ?? it.innerText))"""
        assert page.tab.evaluate(gone) == []

    stay()
    panel.get_by_role("button", name="Menu").click()
    expect(panel.get_by_role("menuitemcheckbox", name="Item")).to_be_visible()
    stay()
    page.press("Escape")
    panel.get_by_role("combobox", name="Select").click()
    expect(panel.get_by_role("option", name="The two")).to_be_visible()
    stay()
    page.press("Escape")
    panel.get_by_role("button", name="Add it").hover()
    expect(panel.get_by_text("Add it")).to_be_visible()

    panel.get_by_role("button", name="Form…").click()
    dialog = panel.get_by_role("alertdialog")
    second = dialog.get_by_role("textbox", name="Second")
    second.click()
    for typed in ("m", "my", "my ", "my w"):
        page.tab.keyboard.type(typed[-1])
        expect(second).to_have_value(typed)
    expect(dialog.get_by_role("textbox", name="First")).to_have_value("")
    stay()


WRITING = """
import { Button, Field, List, Panel, Row, signal, Text } from "rho-ui";
const code = signal("");
const long = signal("one\\r\\n");
export default () => (
  <Panel>
    <Field label="Code" value={code()} onChange={(typed) => code.set(typed.toUpperCase())} />
    <List items={[{ id: 1 }, { id: 2 }]}>{(row) => <Row title={`Row ${row().id}`} end={<Button label="Start" onPress={() => {}} />} />}</List>
    {Array.from({ length: 20 }, (_, line) => <Text>{`Line ${line}`}</Text>)}
    <Field label="Long" lines={3} value={long()} onChange={long.set} />
  </Panel>
);
"""


def test_a_panels_field_takes_an_input_method(page, machine):
    """One that rewrites what is typed keeps from it until the word is whole,
    or each step of the word would be added to the last."""
    Folder(machine, WRITING)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    code = page.tab.locator(".rho-panel").get_by_role("textbox", name="Code")
    code.click()
    page.tab.keyboard.type("ab ")
    for word in ("n", "ni", "ni ha"):
        page.browser_tab.send("Input.imeSetComposition", {"text": word, "selectionStart": len(word), "selectionEnd": len(word)})
        expect(code).to_have_value(f"AB {word}")
    page.browser_tab.send("Input.insertText", {"text": "你好"})
    expect(code).to_have_value("AB 你好")


def test_a_panels_long_field_copies_its_own_text(page, machine):
    """Not what is selected in the conversation, which the same keys copy. Its
    line breaks are plain ones, as in any field of a page."""
    Folder(machine, WRITING)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    long = page.tab.locator(".rho-panel").get_by_role("textbox", name="Long")
    expect(long).to_have_count(1)
    page.tab.mouse.dblclick(*middle(page.says("Done.")))
    page.press("Mod+c")
    page.wait("the conversation's word", lambda: page.clipboard() == "Done")
    long.click()
    page.press("Mod+End")
    page.tab.keyboard.type("my own")
    page.press("Mod+a")
    page.press("Mod+c")
    page.wait("the field's text", lambda: page.clipboard() == "one\nmy own")


@on_a_phone
def test_a_panel_on_a_phone_has_room_for_a_finger_and_a_keyboard(page, machine):
    """The buttons of neighbouring rows stand apart, and a field low in the
    panel comes above the keyboard as that opens, before a letter is typed."""
    Folder(machine, WRITING)
    open_session_on_a_phone(page)
    page.tap("toggle-right-panel")
    page.tap("open-panel-rows")
    buttons = page.tab.locator(".rho-panel").get_by_role("button", name="Start")
    expect(buttons).to_have_count(2)
    above, below = (button.bounding_box() for button in buttons.all())
    assert above["height"] >= 44
    assert below["y"] - above["y"] - above["height"] >= 4

    keyboard = 300
    top = page.tab.viewport_size["height"] - keyboard
    long = page.tab.locator(".rho-panel").get_by_role("textbox", name="Long")
    assert long.bounding_box()["y"] > top, "the keyboard wouldn't cover it"
    long.tap()
    page.cover(keyboard)

    def is_above():
        box = long.bounding_box()
        return box["y"] + box["height"] <= top

    page.wait("the field above the keyboard", is_above)


def test_a_view_keeps_which_row_is_open(page, machine):
    """The example has it in a `saved` value, so a reload finds it open, in the
    panel, which is back too."""
    install(machine)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-gallery")
    panel = page.tab.locator(".rho-panel")
    row = panel.get_by_role("button", name=re.compile("Update the icons, Passed"))
    row.click()
    expect(row).to_have_attribute("aria-expanded", "true")
    note = panel.get_by_role("textbox", name="Note")
    note.fill("Ask first")
    page.press("Enter")
    expect(row).to_contain_text("Ask first")
    page.wait("the server to keep it", lambda: '2' in kept(machine))
    page.reload()
    expect(row).to_have_attribute("aria-expanded", "true")
    expect(note).to_have_value("Ask first")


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


@on_a_phone
def test_a_rows_detail_is_below_its_title_where_there_is_no_room(page, machine):
    install(machine)
    page.tab.set_viewport_size({"width": 320, "height": 568})
    open_session_on_a_phone(page)
    page.tap("toggle-right-panel")
    page.tap("open-panel-gallery")
    panel = page.tab.locator(".rho-panel")
    row = panel.get_by_role("button", name=re.compile("Fix the login page")).bounding_box()
    title = panel.get_by_text("Fix the login page", exact=True).bounding_box()
    detail = panel.get_by_text("#4", exact=True).bounding_box()
    assert detail["y"] >= title["y"] + title["height"] - 1
    assert detail["y"] + detail["height"] <= row["y"] + row["height"], "it is cut off"


SESSIONS = """
import { Button, Field, Menu, MenuItem, openSession, Panel, signal } from "rho-ui";
const note = signal("");
export default () => (
  <Panel>
    <Button label="Now" onPress={() => openSession("tally")} />
    <Button label="Late" onPress={() => openSession("late")} />
    <Field label="Note" value={note()} onChange={note.set} onSubmit={() => openSession("late")} />
    <Menu label="Menu"><MenuItem label="Late too" onPress={() => openSession("late")} /></Menu>
  </Panel>
);
"""


@on_a_phone
def test_a_press_brings_the_session_into_view(page, machine):
    """The panel covers it until then."""
    Folder(machine, SESSIONS)
    open_session_on_a_phone(page)
    page.tap("toggle-right-panel")
    page.tap("open-panel-rows")
    panel = page.tab.locator(".rho-panel")
    assert page.find("right-panel")
    panel.get_by_role("button", name="Now").tap()
    page.wait("the panel to go", lambda: not page.find("right-panel"))


def test_a_double_click_opens_a_session_still_to_come(page, machine, daemon):
    """A press gives up what waits to open, but not the second of the same. A
    menu is gone by then, so that one asks for nothing."""
    Folder(machine, SESSIONS)
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    daemon.save_session("late")
    panel = page.tab.locator(".rho-panel")
    panel.get_by_role("button", name="Menu").click()
    item = page.wait_still("the menu", panel.get_by_role("menuitem", name="Late too").bounding_box)
    at = {"x": item["x"] + 9, "y": item["y"] + 9, "button": "left"}
    began = time.time()
    for n, late in enumerate((0, 0.2)):
        for kind in ("mousePressed", "mouseReleased"):
            page.browser_tab.send("Input.dispatchMouseEvent", at | {
                "type": kind, "clickCount": n + 1, "timestamp": began + late,
            })
        page.frame()  # From here on, what the first asked for waits.
    daemon.list_sessions()
    page.wait("the session", lambda: page.tab.evaluate("location.href").count("late"))


def test_a_session_that_opens_late_takes_no_typing(page, machine, daemon):
    """The panel is no part of the canvas, whose presses and keys Rho UI hears
    itself. It comes along to that session, with what was typed, unless its
    `panel.json` says no."""
    config = Folder(machine, SESSIONS).at / "panel.json"
    open_session(page)
    page.click("toggle-right-panel")
    page.click("open-panel-rows")
    panel = page.tab.locator(".rho-panel")
    note = panel.get_by_role("textbox", name="Note")
    daemon.save_session("late")
    panel.get_by_role("button", name="Late").click()
    note.click()
    page.tab.keyboard.type("Not ")
    daemon.list_sessions()
    page.wait("the session in the list", lambda: page.find("session-local-late"))
    page.tab.keyboard.type("yet")
    expect(note).to_have_value("Not yet")
    assert page.find("panel-view"), "the session on screen has the panel's tab"
    kept = json.loads(config.read_text())
    config.write_text(json.dumps(kept | {"title": "Stays", "showInOpenedSession": False}))
    page.wait("the edit", lambda: page.find("Stays"))
    panel.get_by_role("button", name="Late").click()
    page.wait("the session alone", lambda: not page.find("panel-view"))
    page.click("session-local-tally")
    config.write_text(json.dumps(kept))
    page.wait("the edit", lambda: page.find("Rows"))
    note.click()
    page.press("Enter")
    page.wait("the session", lambda: page.tab.evaluate("location.href").count("late"))
    page.wait("the panel beside it", lambda: page.find("panel-view"))
    page.wait("the keyboard to leave the panel", lambda: page.tab.evaluate("document.activeElement.matches('body > textarea')"))
    page.tab.keyboard.type("Hello")
    page.wait("the message", lambda: page.value("composer") == "Hello")
    expect(note).to_have_value("Not yet")
