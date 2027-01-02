"""The page, driven as its user would, with real clicks and keys."""

import io
import json
import time
from pathlib import Path

from PIL import Image
from playwright.sync_api import Error

# How long a step waits for what it wants to see: a tripwire for a page that
# will never show it, not a time anything should take.
LIMIT = 60

# Another name for this machine, on which plain http is as insecure to the
# browser as another machine's: it trusts 127.0.0.1.
PLAIN_HOST = "rho.test"

DESK = {"viewport": {"width": 1280, "height": 800}}
PHONE = {"viewport": {"width": 390, "height": 844}, "is_mobile": True, "has_touch": True}
TABLET = {"viewport": {"width": 1180, "height": 820}, "is_mobile": True, "has_touch": True}

# What each computer's browser says it runs on, which picks the page's keys,
# and its screen.
COMPUTERS = {
    "linux": ("X11; Linux x86_64", "Linux x86_64", DESK),
    "mac": ("Macintosh; Intel Mac OS X 10_15_7", "MacIntel", DESK),
    "phone": ("Linux; Android 10; K", "Linux armv81", PHONE),
    "ipad": ("iPad; CPU OS 18_5 like Mac OS X", "iPad", TABLET),
}

# Waits for the browser's next frame, or about as long: it may draw none of a
# page behind another tab.
NEXT_FRAME = """new Promise(drawn => document.hasFocus()
    ? requestAnimationFrame(() => drawn()) : setTimeout(drawn, 16))"""

# Asks the page what its last frame drew (`web/seen.rs`): nothing, before
# the app starts.
SEEN = """globalThis.rhoUiSeen?.() ?? '{"elements": [], "texts": []}'"""

# The same, of a frame that paints everything. The page's own work for the
# frame was asked for first, so it is done by the time this reads it.
REPAINTED = f"""(globalThis.rhoUiRepaint?.(), {NEXT_FRAME}).then(() => {SEEN})"""


class Page:
    """`find`, `click` and `wait_drawn` take the `ElementId` the headless UI
    tests use, such as "open-settings", so a new layout breaks no step."""

    def __init__(self, context, computer):
        self.context = context
        self.tab = context.new_page()
        # Everything the console got, and what of it no page should say.
        self.console, self.problems = [], []
        self.tab.on("console", lambda said: self._heard(said.type, said.text, said.location["url"]))
        self.tab.on("pageerror", lambda error: self._heard("uncaught", error.stack or error.message))
        # Listened for from the start: a click just after a listener is added
        # can open a picker that never says so.
        self.pickers = []
        self.tab.on("filechooser", self.pickers.append)
        self.tab.on("crash", lambda _: self._heard("crash", "the browser's tab crashed"))
        self.mac = computer == "mac"
        system, platform, _ = COMPUTERS[computer]
        version = context.browser.version
        self.browser_tab = self.context.new_cdp_session(self.tab)
        self.browser_tab.send("Emulation.setUserAgentOverride", {
            "userAgent": f"Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) "
                         f"Chrome/{version} Safari/537.36",
            "platform": platform,
        })

    def open(self, url):
        self.tab.goto(url)
        self.wait("the page to open", lambda: self.find("toggle-sidebar"))

    def reload(self):
        self.tab.reload()
        self.wait("the page to open again", lambda: self.find("toggle-sidebar"))

    def _heard(self, kind, text, source=""):
        self.console.append(f"[{kind}] {text} {source}".rstrip())
        if kind in ("error", "uncaught", "crash"):
            self.problems.append(self.console[-1])

    def check(self):
        """Fails if the page panicked, stopped, or put an error in the
        console."""
        # Asking the page also brings in what its console got until now.
        if not self.problems and self.tab.evaluate("document.getElementById('stopped')?.open"):
            self.problems.append("it says it stopped working")
        if self.problems:
            raise AssertionError("the page broke:\n" + "\n".join(self.problems))

    def seen(self, ask=SEEN):
        """The elements and texts of the last frame."""
        self.check()
        try:
            return json.loads(self.tab.evaluate(ask))
        except Error:
            self.check()  # Says why, where the page had already broken.
            raise

    def find(self, id, among=lambda element: True):
        """The visible element `id`, or with that label, as a menu's rows have
        no id of their own. None if there is none. Of several, the topmost."""
        found = [e for e in self.seen()["elements"] if id in (e["path"][-1], e["label"]) and e["visible"] and among(e)]
        return min(found, key=lambda e: (e["box"][1], e["box"][0]), default=None)

    def usable(self, id):
        """As `find`, of those that aren't disabled."""
        return self.find(id, lambda element: not element["disabled"])

    def on_top(self, element):
        """`element`, unless a dialog lies over it. One that closes still does
        for a moment, and takes the click."""
        def dialog(element):
            return max((int(part.rpartition("-")[2]) for part in element["path"] if part.startswith("dialog-instance-")), default=-1)

        return element if element and dialog(element) == max(map(dialog, self.seen()["elements"])) else None

    def says(self, text):
        """Where the page shows `text`: its left, top, right and bottom. None
        if it doesn't. Paints the page again first, so it can't tell that the
        app forgot to: `find` and `wait_drawn` can."""
        found = (shown["box"] for shown in self.seen(REPAINTED)["texts"] if shown["visible"] and text in shown["text"])
        return next(found, None)

    def value(self, id):
        """What is typed in the field `id`."""
        return next((e["value"] for e in self.seen()["elements"] if id in e["path"] and e["value"] is not None), None)

    def wait(self, what, ready):
        """Tries `ready` once a frame until it holds, and returns what it
        gave."""
        end = time.monotonic() + LIMIT
        while not (value := ready()):
            if time.monotonic() > end:
                shown = sorted({e["path"][-1] for e in self.seen()["elements"] if e["visible"]})
                texts = [text["text"] for text in self.seen(REPAINTED)["texts"] if text["visible"]]
                raise AssertionError(f"waited {LIMIT} s for {what}\nelements: {shown}\ntexts: {texts}")
            self.frame()
        return value

    def frame(self):
        self.tab.evaluate(NEXT_FRAME)

    def wait_still(self, what, where):
        """Waits until `where`, tried on two frames, gives the same twice:
        what it finds shows and has stopped moving."""
        def still():
            before = where()
            self.frame()
            return before and before == where() and before

        return self.wait(what, still)

    def click(self, id, button="left"):
        found = self.wait_still(f"{id} to click", lambda: self.on_top(self.usable(id)))
        self.tab.mouse.click(*middle(found["box"]), button=button)

    def search_settings(self, query):
        self.wait("settings", lambda: self.find("settings-view"))
        self.press("Mod+f")
        self.press("Mod+a")
        self.type(query)
        self.wait("the settings query", lambda: self.value("settings-search") == query)

    def choose(self, id, *files):
        """Clicks `id`, and chooses `files` in the browser's file picker."""
        self.click(id)
        self.wait("the file picker", lambda: self.pickers)
        self.pickers.pop().set_files(list(files))

    def tap(self, id):
        """Taps `id` with a finger, which only a phone's page has."""
        found = self.wait_still(f"{id} to tap", lambda: self.on_top(self.find(id)))
        self.tab.touchscreen.tap(*middle(found["box"]))

    def swipe(self, *points, rests):
        """Moves a finger over `points`, 10 ms apart, however long a slow
        machine takes to send them. One that `rests` before it lifts leaves
        nothing gliding on."""
        lifts = len(points) + (10 if rests else 0)
        began = time.time() - lifts / 100
        for n, (x, y) in enumerate(points):
            self._touch("touchMove" if n else "touchStart", [{"x": x, "y": y}], began + n / 100)
        self._touch("touchEnd", [], began + lifts / 100)

    def _touch(self, kind, fingers, at):
        self.browser_tab.send("Input.dispatchTouchEvent", {"type": kind, "touchPoints": fingers, "timestamp": at})

    def keyboard_is_up(self):
        """Whether a phone would show its keyboard for what has the focus."""
        return self.tab.evaluate("document.activeElement.inputMode") == "text"

    def cover(self, height):
        """Has an on-screen keyboard cover the page's last `height` pixels,
        as Chromium shows none."""
        self.tab.evaluate("""height => {
            const shown = visualViewport;
            Object.defineProperty(shown, "height", { value: innerHeight - height, configurable: true });
            shown.dispatchEvent(new Event("resize"));
        }""", height)

    def boxed(self):
        """The text of that hidden text box."""
        return self.tab.evaluate("document.activeElement.value")

    def insert(self, text):
        """Types `text` as a phone's keyboard does, whose keys have no name."""
        self.unnamed_key()
        self.tab.keyboard.insert_text(text)

    def unnamed_key(self):
        """The key Android sends ahead of each edit."""
        self.taken_key("Unidentified")

    def taken_key(self, key):
        """A `key` that an input method takes, as its code says."""
        self.browser_tab.send("Input.dispatchKeyEvent", {
            "type": "rawKeyDown", "key": key, "windowsVirtualKeyCode": 229,
        })

    def replace_last(self, word, by):
        """Corrects `word`, just typed, as a phone's keyboard does."""
        self.tab.evaluate("n => { const box = document.activeElement;"
                          " box.setSelectionRange(box.value.length - n, box.value.length); }", len(word))
        self.insert(by)

    def compose_over_last(self, word, by):
        """The same, as an input method's composition over `word`."""
        self.compose(by, over=word)
        self.browser_tab.send("Input.insertText", {"text": by})

    def compose(self, text, over=""):
        """Has an input method compose `text`, and not commit it yet."""
        end = len(self.boxed())
        self.unnamed_key()
        self.browser_tab.send("Input.imeSetComposition", {
            "text": text, "selectionStart": len(text), "selectionEnd": len(text),
            "replacementStart": end - len(over), "replacementEnd": end,
        })

    def composes_on(self, *steps):
        """Composes as an iPhone does, by its events: "start", each text the
        word grows to, and "end". Chromium ends a composition once its field
        loses the focus, and WebKit goes on with it."""
        self.tab.evaluate("""steps => {
            const box = document.activeElement;
            const compose = (type, data) => box.dispatchEvent(new CompositionEvent("composition" + type, { data, bubbles: true }));
            const edit = (type, data) =>
                box.dispatchEvent(new InputEvent(type, { data, inputType: "insertCompositionText", isComposing: true }));
            for (const step of steps) {
                if (step === "start") { compose("start", ""); globalThis.word = ""; continue; }
                if (step === "end") { compose("end", word); continue; }
                compose("update", step);
                edit("beforeinput", step);
                box.setRangeText(step, box.selectionEnd - word.length, box.selectionEnd, "end");
                globalThis.word = step;
                edit("input", step);
            }
        }""", steps)

    def selected(self):
        """The text selected in the hidden text box that GPUI gives the
        browser's keyboard, which follows the field in use."""
        return self.tab.evaluate("(({ value, selectionStart, selectionEnd }) =>"
                                 " value?.slice(selectionStart, selectionEnd))(document.activeElement)")

    def caret(self):
        """Where the caret is in that text box."""
        return self.tab.evaluate("document.activeElement.selectionEnd")

    def leave(self):
        """Puts another tab in front of the page, which loses the focus."""
        # Playwright has every tab think it has the focus. Off alone doesn't
        # end that; on and off again, from this session of ours, does.
        for on in (True, False):
            self.browser_tab.send("Emulation.setFocusEmulationEnabled", {"enabled": on})
        self.context.new_page().bring_to_front()
        # Not `wait`: a frame it asked for just before may never be drawn.
        self.tab.wait_for_function("!document.hasFocus()", polling=16, timeout=LIMIT * 1000)

    def hold_waits(self):
        """No wait that the page begins from now on ends, but the shortest, as
        in a page the browser froze."""
        self.tab.evaluate("""() => {
            const wait = setTimeout;
            globalThis.setTimeout = (then, time, ...given) => time > 100 ? 0 : wait(then, time, ...given);
        }""")

    def come_back(self):
        """Tells the page that it shows again, as the browser does when its
        user comes back from another tab. Playwright has every tab show."""
        self.tab.evaluate("document.dispatchEvent(new Event('visibilitychange'))")

    def allow_notifications(self):
        """Allows them, as in the browser's own settings, and keeps those the
        page sends for `notifications` and `click_notification`."""
        self.context.grant_permissions(["notifications"])
        self.tab.evaluate("""() => {
            globalThis.sent = [];
            globalThis.Notification = class extends Notification {
                constructor(title, options) {
                    super(title, options);
                    this.addEventListener("show", () => sent.push(this));
                }
            };
        }""")

    def notifications(self):
        """The title and body of each the browser showed."""
        return self.tab.evaluate("sent.map(shown => [shown.title, shown.body])")

    def click_notification(self):
        """Clicks the last, as far as the page can tell, whose tab the
        browser then puts in front."""
        self.tab.evaluate("sent.at(-1).dispatchEvent(new Event('click'))")
        self.tab.bring_to_front()
        self.wait("the page to have the focus", lambda: self.tab.evaluate("document.hasFocus()"))

    def saved(self, id):
        """Clicks `id`, and returns the name and bytes of the file the
        browser saves."""
        with self.tab.expect_download(timeout=LIMIT * 1000) as saved:
            self.click(id)
        return saved.value.suggested_filename, Path(saved.value.path()).read_bytes()

    def type(self, text):
        self.tab.keyboard.type(text)

    def press(self, keys):
        """Such as "Enter" or "Mod+c", whose Mod is Cmd on a Mac and Ctrl
        elsewhere."""
        if self.mac and keys == "Mod+v":
            # The system pastes on a Mac, not Chromium, so it has to be told.
            self.browser_tab.send("Input.dispatchKeyEvent", {
                "type": "rawKeyDown", "modifiers": 4, "key": "v", "code": "KeyV",
                "windowsVirtualKeyCode": 86, "commands": ["paste"],
            })
            return
        self.tab.keyboard.press(keys.replace("Mod", "Meta" if self.mac else "Control"))

    def scroll(self, box, down=0, right=0):
        """Turns the wheel over the middle of `box`, `down` and to the
        `right` by so many pixels."""
        self.tab.mouse.move(*middle(box))
        self.tab.mouse.wheel(right, down)

    def resize(self, width, height):
        self.tab.set_viewport_size({"width": width, "height": height})
        self.wait(f"the page at {width} x {height}", lambda: self.find("page-and-sides", lambda e: e["box"][2:] == [width, height]))

    def picture(self, id):
        """The pixels of element `id`."""
        left, top, right, bottom = self.wait(id, lambda: self.find(id))["box"]
        clip = {"x": left, "y": top, "width": right - left, "height": bottom - top}
        return Image.open(io.BytesIO(self.tab.screenshot(clip=clip))).convert("RGB")

    def wait_drawn(self, id):
        """Waits until element `id` is more than one flat color."""
        self.wait(f"{id} to be drawn", lambda: any(low != high for low, high in self.picture(id).getextrema()))

    def clipboard(self):
        return self.tab.evaluate("navigator.clipboard.readText()")


def middle(box):
    left, top, right, bottom = box
    return (left + right) / 2, (top + bottom) / 2
