"""The steps. Each opens the page anew, and fails too if the page panics,
stops, or puts an error in the console. How to add one: docs/testing.md."""

import contextlib
import gzip
import hashlib
import io
import json
import random
import re
import shutil
import subprocess
import time
from pathlib import Path
from urllib.parse import urljoin, urlsplit

import pytest
from PIL import Image

from page import PLAIN_HOST, Page, middle
from rho import ROOT

on_each_computer = pytest.mark.parametrize("computer", ["linux", "mac"], indirect=True)
on_a_phone = pytest.mark.parametrize("computer", ["phone"], indirect=True)


def open_session(page, panel=None):
    """Opens the session "tally", and `panel` beside it."""
    page.click("session-local-tally")
    page.wait("the session", lambda: page.says("Done."))
    if panel:
        page.click("toggle-right-panel")
        page.click(f"open-surface-{panel}")


def open_session_on_a_phone(page):
    """Opens the session "tally" from the sidebar, which then hides."""
    page.tap("toggle-sidebar")
    page.tap("session-local-tally")
    page.wait("the session", lambda: page.says("Done."))
    page.wait("the sidebar to go", lambda: not page.find("session-local-tally"))


def test_enter_sends_a_prompt_once(page, daemon):
    open_session(page)
    page.type("list the files, all of them")
    page.wait("the text", lambda: page.value("composer") == "list the files, all of them")
    page.press("Enter")
    page.click("approval-allow-once")
    page.wait("the reply", lambda: page.says("you chose"))
    assert daemon.prompts("tally") == 1


def test_a_chosen_file_goes_with_the_message(page, machine, daemon):
    report = machine.home / "report.pdf"
    # Two parts, as one holds 256 KiB, and no two stretches of it alike.
    content = random.Random(1).randbytes(300_000)
    report.write_bytes(content)
    open_session(page)
    page.type("read it")
    page.choose("composer-attach", report)
    page.wait("the file", lambda: page.find("composer-attachment-1"))
    page.click("composer-send")
    page.wait("the message", lambda: daemon.prompts("tally") == 1)
    assert daemon.upload_sessions() == ["tally"]
    assert daemon.uploaded() == [hashlib.sha256(content).hexdigest()]


def test_a_terminal_runs_what_is_typed(page, machine):
    open_session(page, "terminal")
    page.wait("the shell", lambda: machine.daemon.running_shells() == 1)
    page.wait_drawn("terminal")
    page.click("terminal")
    page.type("echo $((6 * 7)) > answer")
    page.press("Enter")
    answer = machine.folder / "answer"
    page.wait("the command", lambda: answer.exists() and answer.read_text() == "42\n")


def test_a_gif_cut_short_in_a_reply_shows(page, machine):
    frames = [Image.new("RGB", (40, 40), color) for color in ("red", "blue")]
    for frame in frames:
        frame.paste("white", (0, 0, 20, 20))
    gif = io.BytesIO()
    frames[0].save(gif, "GIF", save_all=True, append_images=frames[1:])
    # The reply to "pictures" shows this file.
    (machine.folder / "plot.png").write_bytes(gif.getvalue()[:-1])
    open_session(page)
    page.type("pictures")
    page.press("Enter")
    page.wait_drawn("picture")


@on_each_computer
@pytest.mark.parametrize("host", ["127.0.0.1", PLAIN_HOST])
def test_a_picture_is_copied_whole_and_pasted_once(page, machine, host):
    webp = io.BytesIO()
    Image.linear_gradient("L").resize((640, 320)).save(webp, "WEBP")
    (machine.folder / "plot.png").write_bytes(webp.getvalue())
    if host == PLAIN_HOST:
        page.open(machine.url.replace("127.0.0.1", host))
    assert page.tab.evaluate("isSecureContext") == (host != PLAIN_HOST)
    open_session(page)
    page.type("pictures")
    page.press("Enter")
    page.wait_drawn("picture")
    page.tab.evaluate("""() => {
        globalThis.pastes = [];
        addEventListener("paste", ({ clipboardData }) => pastes.push(
            Promise.all([...clipboardData.files].map(async file => {
                const { width, height } = await createImageBitmap(file);
                return [file.type, width, height];
            }))), true);
    }""")

    def copy_nothing():
        page.tab.evaluate("""() => {
            const put = event => {
                event.preventDefault();
                event.stopImmediatePropagation();
                event.clipboardData.setData("text/plain", " ");
            };
            addEventListener("copy", put, { capture: true, once: true });
            document.execCommand("copy");
        }""")

    def pasted():
        """What files one paste holds: none until the picture is copied."""
        before = page.tab.evaluate("pastes.length")
        page.press("Mod+v")
        page.wait("the paste", lambda: page.tab.evaluate("pastes.length") > before)
        return page.tab.evaluate("pastes.at(-1)")

    def paste(nth):
        """In the message box, which has the keyboard again."""
        assert page.wait("the picture", pasted) == [["image/png", 640, 320]]
        page.wait("the attachment", lambda: page.find(f"composer-attachment-{nth}"))
        page.frame()
        assert not page.find(f"composer-attachment-{nth + 1}")

    copy_nothing()
    page.click("picture")
    page.wait_drawn("lightbox-picture")
    page.press("Mod+c")
    page.press("Escape")
    page.wait("the lightbox to close", lambda: not page.find("lightbox"))
    paste(1)

    copy_nothing()
    page.click("picture", button="right")
    page.click("Copy image")
    page.wait("the menu to close", lambda: not page.find("popup-menu"))
    paste(2)


def test_a_webp_draws_and_a_damaged_one_can_still_be_sent(page, machine, daemon):
    image, webp = Image.new("RGB", (40, 40), "red"), io.BytesIO()
    image.paste("white", (0, 0, 20, 20))
    image.save(webp, "WEBP", exif=b"Exif\0\0orientation")
    (machine.folder / "plot.png").write_bytes(webp.getvalue())
    open_session(page)
    page.type("pictures")
    page.press("Enter")
    page.wait_drawn("picture")

    damaged = machine.home / "damaged.webp"
    header, exif, _ = webp.getvalue().rpartition(b"EXIF")
    damaged.write_bytes(header + exif + b"\xf0\xff\xff\xff")
    page.choose("composer-attach", damaged)
    page.wait("the browser to refuse it", lambda: any("doesn't draw" in said for said in page.console))
    page.click("composer-send")
    page.wait("the message", lambda: daemon.prompts("tally") == 2)


def test_a_video_in_a_reply_plays_seeks_and_pauses(page, machine, daemon):
    clips, clip = ROOT / "crates/rho-ui-media/tests", machine.folder / "clip.mp4"
    # A white bar goes from left to right in a second.
    shutil.copy(clips / "bars.mp4", clip)
    open_session(page)
    daemon.reply(json.dumps("```video\nclip.mp4\n```"))
    page.click("video-play")
    page.wait("its end", lambda: page.find("video-replay"))
    page.click("video-track")
    page.wait("the picture halfway", lambda: page.find("video-resume") and bar(page) in (3, 4))
    page.click("video-close")
    page.wait("Play again", lambda: page.find("video-play"))
    assert page.tab.locator("video").count() == 0, "the browser gets the clip back"

    # Lasts 20 seconds.
    shutil.copy(clips / "long.mp4", clip)
    page.click("video-play")
    page.click("video-pause")
    page.wait("it to pause", lambda: page.find("video-resume"))

    # The browser's keys reach the player too. Nothing says what has the
    # focus, but Home moves only the slider, which is after the button.
    def tab_and_home():
        page.press("Tab")
        page.press("Home")
        page.frame()
        return at(page) == 0

    page.click("video-track")
    page.wait("the middle", lambda: at(page) > 5)
    page.wait("the slider", tab_and_home)
    page.press("PageUp")
    page.wait("ten steps, of 200", lambda: at(page) == 1)
    page.press("Shift+Tab")
    for then in ("video-pause", "video-resume"):
        page.press("Space")
        page.wait(then, lambda: page.find(then))

    # Out of view it goes, though it would never end. Not while the last click
    # was in its row, which is kept for that.
    page.click("video-resume")
    page.tab.locator("video").evaluate("video => video.loop = true")
    page.click("composer")
    daemon.reply(json.dumps("A line.\n\n" * 100))
    page.wait("the browser to get it back", lambda: page.tab.locator("video").count() == 0)


def test_a_playlist_named_as_a_video_loads_nothing_and_a_cut_off_video_says_so(page, machine, daemon):
    segment, clip = urljoin(machine.url, "/segment.ts"), machine.folder / "clip.mp4"
    clip.write_text(f"#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n{segment}\n#EXT-X-ENDLIST\n")
    open_session(page)
    daemon.reply(json.dumps("```video\nclip.mp4\n```"))
    asked = []
    page.tab.on("request", lambda request: asked.append(request.url))
    page.click("video-play")
    page.wait("Download", lambda: page.find("video-open"))
    assert segment not in asked

    # Its header, which is first, and none of its pictures.
    whole = (ROOT / "crates/rho-ui-media/tests/long.mp4").read_bytes()
    clip.write_bytes(whole[:whole.index(b"mdat") - 4])
    page.click("video-close")
    page.click("video-play")
    page.wait("Download", lambda: page.find("video-open"))


def at(page):
    """Where the video stands, in seconds."""
    return page.tab.locator("video").evaluate("video => video.currentTime")


def bar(page):
    """Which eighth of the video's picture is white."""
    picture = page.picture("video-frame")
    eighths = [picture.getpixel((picture.width * (2 * n + 1) // 16, picture.height // 2)) for n in range(8)]
    return next((n for n, color in enumerate(eighths) if min(color) > 200), None)


@on_each_computer
def test_text_is_copied_and_pasted(page):
    open_session(page)
    page.type("copied")
    page.press("Mod+a")
    page.press("Mod+c")
    page.wait("the copy", lambda: page.clipboard() == "copied")
    page.press("End")
    page.press("Mod+v")
    page.wait("the paste", lambda: page.value("composer") == "copiedcopied")


@pytest.mark.parametrize("computer", ["linux", "phone"], indirect=True)
def test_a_link_opens_a_tab_once_the_click_is_done(page, computer):
    # As Firefox does, which has the page lose the focus before `open` returns.
    page.tab.add_init_script("""const open = window.open;
        window.open = (...asked) => {
            document.hasFocus = () => false;
            dispatchEvent(new Event("blur"));
            delete document.hasFocus;
            dispatchEvent(new Event("focus"));
            return open.apply(window, asked);
        };""")
    page.context.route("https://github.com/**", lambda asked: asked.fulfill(body="The repository"))
    page.reload()
    if computer == "phone":
        open_session_on_a_phone(page)
        page.tap("input-state")
        press, press_at = page.tap, page.tab.touchscreen.tap
    else:
        open_session(page)
        press, press_at = page.click, page.tab.mouse.click
    page.type("links")
    page.wait("the text", lambda: page.value("composer") == "links")
    press("composer-send")
    # No element or text is the link's own: "GitHub" follows this text.
    _, top, right, bottom = page.wait_still("the links", lambda: page.says("The dev server"))
    with page.context.expect_page() as opened:
        press_at(right + 30, (top + bottom) / 2)
    opened.value.get_by_text("The repository").wait_for()


def test_a_held_tab_takes_the_suggestion_and_stays(page, daemon):
    open_session(page)
    daemon.suggest(json.dumps("run the tests"))
    page.wait("the suggestion", lambda: page.find("composer-suggestion"))
    # Down again without an up is the browser's repeat.
    for _ in range(3):
        page.tab.keyboard.down("Tab")
    page.tab.keyboard.up("Tab")
    page.type(" twice")
    page.wait("the text", lambda: page.value("composer") == "run the tests twice")
    assert daemon.prompts("tally") == 0


@on_a_phone
def test_a_tap_takes_the_suggestion_with_a_phones_keyboard_down(page, daemon):
    open_session_on_a_phone(page)
    daemon.suggest(json.dumps("run the tests"))
    page.tap("composer-suggestion")
    page.wait("the text", lambda: page.value("composer") == "run the tests")
    assert not page.keyboard_is_up()


@on_each_computer
def test_a_shortcut_hides_the_sidebar(page):
    open_session(page)
    page.press("Mod+b")
    page.wait("the sidebar to go", lambda: not page.find("session-local-tally"))


def test_a_reload_keeps_the_session_and_what_is_typed(page, daemon):
    open_session(page)
    page.type("not sent yet")
    page.wait("the text", lambda: page.value("composer") == "not sent yet")
    page.reload()
    page.wait("the text again", lambda: page.value("composer") == "not sent yet")
    page.wait("the history again", lambda: page.says("Done."))
    assert daemon.prompts("tally") == 0


def test_an_address_opens_its_session(page, machine):
    """In the open page, on the way back and forward, and as a page loads."""
    def at(session, text):
        page.wait(f"{session} in the address", lambda: page.tab.evaluate("location.hash") == f"#session={session}")
        page.wait(session, lambda: page.says(text))

    open_session(page)
    at("tally", "Done.")
    page.tab.evaluate("location.hash = 'session=old'")
    at("old", "Answer 19")
    page.tab.go_back()
    at("tally", "Done.")
    page.tab.go_forward()
    at("old", "Answer 19")
    page.tab.evaluate("location.hash = 'session=gone'")
    page.wait("why it can't open", lambda: page.find("notice-words"))
    at("old", "Answer 19")
    page.tab.goto("about:blank")
    page.open(f"{machine.url}&session=tally")
    at("tally", "Done.")
    page.tab.goto("about:blank")
    page.open(f"{machine.url.split('#')[0]}#session=old")
    at("old", "Answer 19")


def test_the_fonts_and_the_settings_are_asked_for_at_once(page):
    """Each would cost a round trip of its own, before anything shows."""
    fonts, sockets = [], []
    page.context.route("**/fonts/*", fonts.append)
    page.tab.on("websocket", lambda socket: sockets.append(urlsplit(socket.url).path))
    page.tab.reload()
    page.wait("all nine and the settings, with no font answered", lambda: len(fonts) == 9 and "/state" in sockets)
    for font in fonts:
        font.continue_()
    page.wait("the page to open", lambda: page.find("toggle-sidebar"))


def test_only_a_diagram_has_the_page_load_what_draws_it(page, daemon):
    """It loads on the page's one thread, so it would put off what the page
    first shows."""
    page.tab.add_init_script("""globalThis.loads = 0;
        globalThis.Function = new Proxy(Function, { construct(made, code) {
            if (code.at(-1).includes("return pele;")) loads++;
            return new made(...code);
        } })""")
    page.reload()
    open_session(page)
    assert page.tab.evaluate("loads") == 0
    daemon.reply(json.dumps("```mermaid\nflowchart LR\n  A --> B\n```"))
    page.wait_drawn("diagram-0")
    assert page.tab.evaluate("loads") == 1


def reload_without_fonts(page):
    """Loads the page again, and holds back its fonts, which the app waits for
    to open, once its settings are in. Gives the sockets to Rho that
    answered, and what lets the fonts through."""
    held, answered, settings = [], [], []

    def heard(socket):
        if "/socket?" in socket.url:
            socket.once("framereceived", lambda _: answered.append(socket))
        if "/state?" in socket.url:
            socket.on("framereceived", settings.append)

    page.tab.on("websocket", heard)
    page.context.route("**/fonts/*", held.append)
    page.tab.reload()
    page.wait("the fonts to be asked for", lambda: len(held) == 9)
    page.wait("the settings and the database", lambda: len(settings) >= 2)
    return answered, lambda: [font.continue_() for font in held]


def test_the_page_connects_once_while_it_starts(page, machine):
    """Else a slow start holds the connection up, or the app leaves the one
    begun early unused and makes another."""
    page.wait("the sessions", lambda: page.find("session-local-tally"))
    before = machine.starts()
    answered, let_through = reload_without_fonts(page)
    page.wait("Rho's answer, with no fonts yet", lambda: answered)
    let_through()
    page.wait("the sessions again", lambda: page.find("session-local-tally"))
    assert len(answered) == 1
    assert machine.starts() == before + 1


def test_a_page_starts_rho_only_where_none_runs(page, machine):
    """The browser doesn't say why a socket failed, so one that nobody listens
    on looks like a server that is away."""
    page.wait("the sessions", lambda: page.find("session-local-tally"))
    answered = []
    page.tab.on("websocket", lambda socket: "/socket?" in socket.url and socket.once(
        "framereceived", lambda _: answered.append(socket.url)))
    own = machine.home / ".rho/run/daemon.sock"
    own.parent.mkdir(parents=True)
    before = machine.starts()
    with page.tab.expect_console_message(lambda said: "502" in said.text):
        page.tab.reload()
    page.problems.clear()
    page.wait("Rho's answer", lambda: answered)
    assert machine.starts() == before + 1

    own.symlink_to(machine.daemon.socket)
    answered.clear()
    page.reload()
    page.wait("Rho's answer again", lambda: answered)
    assert str(own) in answered[0]
    assert machine.starts() == before + 1


def test_a_connection_lost_before_the_app_opens_is_made_again(network, page, machine):
    # Where the server finds Rho by itself. Else the page asks the server once
    # more after Rho's answer, and to cut that off is an error in the console.
    own = machine.home / ".rho/run/daemon.sock"
    own.parent.mkdir(parents=True)
    own.symlink_to(machine.daemon.socket)
    page.open(network.url)
    page.wait("the sessions", lambda: page.find("session-local-tally"))
    answered, let_through = reload_without_fonts(page)
    page.wait("Rho's answer", lambda: answered)
    with network.lost():
        pass
    let_through()
    page.wait("the sessions again", lambda: page.find("session-local-tally"))
    assert len(answered) == 2


def test_a_connect_that_failed_before_the_app_opens_is_tried_again(page, machine):
    page.wait("the sessions", lambda: page.find("session-local-tally"))
    with machine.daemon_lost() as times_asked:
        _, let_through = reload_without_fonts(page)
        page.wait("the connect to fail", times_asked)
        let_through()
        page.wait("a try of the app's own", lambda: times_asked() > 1)
    page.wait("the sessions again", lambda: page.find("session-local-tally"))


@pytest.mark.parametrize("cases", [slice(0, 2), slice(2, 4), slice(4, 6)], ids=["whole", "short", "missing"])
def test_webkit_starts_from_the_pieces_or_else_from_the_whole_wasm(page, cases):
    """Its cache refuses the whole one, so each visit would download it. Pieces
    that don't fit together, as while the server updates, must not leave the
    page blank."""
    wasm = (ROOT / "target/web-test/rho-ui_bg.wasm").read_bytes()
    # Another build: a section more, at the start, as what comes before it packs alike.
    now, other = (gzip.compress(build, 1, mtime=0) for build in (wasm, wasm[:8] + b"\0\2\1x" + wasm[8:]))
    size = -(-len(now) // 3)
    a, b, c = (now[at:at + size] for at in range(0, len(now), size))
    served, asked, whole = {}, [], "rho-ui_bg.wasm"

    def list_pieces(route):
        listed = f"const pieces = {json.dumps(list(served))};"
        route.fulfill(body=route.fetch().text().replace("const pieces = [];", listed), content_type="text/html")

    def send(route):
        piece = served[route.request.url.rpartition(".")[-1]]
        route.fulfill(body=piece) if piece else route.abort() if piece is None else route.fulfill(status=404)

    @contextlib.contextmanager
    def refused(name):
        """The browser says that it couldn't get `name`, which is no problem here."""
        with page.tab.expect_console_message(lambda said: name in said.location["url"]):
            yield
        page.problems.clear()

    # A page that a test answers counts as from elsewhere, and asks to reach this machine.
    page.context.grant_permissions(["local-network-access"])
    page.context.route(re.compile(r"^[^?#]*//[^/]+/([?#].*)?$"), list_pieces)
    page.context.route("**/rho-ui_bg.wasm.gz.*", send)
    page.context.on("request", lambda request: asked.append(request.url.rpartition("/")[-1]))

    served = {"0": now}
    page.reload()
    assert [name for name in asked if whole in name] == [whole], "Chromium takes the whole one"

    page.context.add_init_script("Object.defineProperty(navigator, 'vendor', { value: 'Apple Computer, Inc.' })")
    for case, pieces, falls_back in [
        ("one build", [a, b, c], False),
        ("two builds", [a, other[size:2 * size], c], True),
        ("a list too short", [a, b], True),
        ("one cut short", [a, b[:-9], c], True),
        ("one missing", [a, b"", c], True),
        ("one lost", [a, None, c], True),
    ][cases]:
        served = {str(n): piece for n, piece in enumerate(pieces)}
        asked.clear()
        with refused(".gz.") if not all(pieces) else contextlib.nullcontext():
            page.tab.reload()
        page.tab.locator("#loading").wait_for(state="detached")
        page.wait(f"the page to open: {case}", lambda: page.find("toggle-sidebar"))
        assert (whole in asked) == falls_back, case
        assert len([name for name in asked if ".gz." in name]) == len(pieces), case

    page.context.route(f"**/{whole}", lambda route: route.abort())
    with page.tab.expect_event("pageerror"), refused(whole):
        page.tab.reload()
    page.tab.get_by_text("didn't load").wait_for()
    page.problems.clear()


@on_each_computer
def test_a_file_is_edited_and_saved(page, machine):
    file = machine.folder / "notes.txt"
    # A byte order mark, line ends, scripts and a last line the page must keep.
    before = "\ufeffone\r\n\u4e2d\u6587 \u0639\u0631\u0628\u064a\r\nlast".encode()
    file.write_bytes(before)
    asked = []
    page.tab.on("dialog", lambda dialog: (asked.append(dialog.type), dialog.accept()))

    def show():
        page.click("files-entry-notes.txt")
        left, top, *_ = page.wait_still("its text", lambda: page.find("files-text"))["box"]
        page.tab.mouse.click(left + 150, top + 12)
        page.press("End")

    open_session(page, "files")
    show()
    # Nothing to save: the browser doesn't offer to save the page either.
    page.press("Mod+s")
    page.press("Tab")
    page.wait("the tab typed", lambda: page.find("files-unsaved"))
    page.press("Mod+z")
    page.wait("the undo", lambda: not page.find("files-unsaved"))
    assert file.read_bytes() == before
    page.type("+")
    page.wait("the edit", lambda: page.find("files-unsaved"))
    kept = "atob(sessionStorage.getItem('rho-ui-tab') ?? '').includes('notes.txt')"
    page.wait("the tab to keep it", lambda: page.tab.evaluate(kept))
    # A page that stops, or that a phone drops, keeps nothing more.
    page.tab.evaluate("Storage.prototype.setItem = () => {}")
    page.reload()
    assert asked == ["beforeunload"]
    page.wait("the session again", lambda: page.says("Done."))
    if not page.find("open-surface-files"):
        page.click("toggle-right-panel")
    page.click("open-surface-files")
    show()
    page.wait("the edit again", lambda: page.find("files-unsaved"))
    page.press("Mod+s")
    page.wait("the save", lambda: not page.find("files-unsaved"))
    assert file.read_bytes() == before.replace(b"one", b"one+")


def test_a_page_that_stopped_as_it_opened_reopens_nothing(page):
    open_session(page)
    page.type("not sent yet")
    page.wait("the text", lambda: page.value("composer") == "not sent yet")
    # As a panic within the first seconds leaves it.
    page.tab.evaluate("rhoUiStopped = true; sessionStorage.setItem('rho-ui-tab-starting', '')")
    page.reload()
    page.wait("the sessions", lambda: page.find("session-local-tally"))
    page.wait_still("the sidebar", lambda: page.find("session-local-tally"))
    assert not page.find("composer")
    assert page.tab.evaluate("location.hash") == ""


def test_a_tab_that_stopped_the_page_stays_away(page):
    open_session(page, "files")
    page.wait("the tab", lambda: page.find("panel-tab-files"))
    # As after its first seconds, which reopen nothing by themselves.
    page.tab.evaluate("sessionStorage.removeItem('rho-ui-tab-starting')")
    page.tab.evaluate("dispatchEvent(new Event('webglcontextlost'))")
    assert page.tab.evaluate("document.getElementById('stopped').open")
    page.tab.reload()
    page.problems.clear()  # It said that it stopped.
    page.wait("the session again", lambda: page.says("Done."))
    page.wait("the panel, empty", lambda: page.find("open-surface-files"))
    assert not page.find("panel-tab-files")


# Keeps in `tops` where the text it is given was on each frame.
WATCH = """text => {
    globalThis.tops = [];
    const look = () => {
        rhoUiRepaint();
        const shown = JSON.parse(rhoUiSeen()).texts.find(shown => shown.visible && shown.text.includes(text));
        if (shown) tops.push(shown.box[1]);
        requestAnimationFrame(look);
    };
    look();
}"""


# Scrolls up by 37 pixels as a touchpad does on Linux: Playwright's own wheel is
# a mouse's, one notch whatever its distance (`wheelDelta`).
SWIPE = """([x, y]) => document.elementFromPoint(x, y).dispatchEvent(new WheelEvent("wheel", {
    deltaY: -37, wheelDeltaY: 37, clientX: x, clientY: y, bubbles: true, cancelable: true,
}))"""


def test_a_wheel_glides_and_a_touchpad_scrolls_as_sent(page):
    page.click("toggle-settled")
    page.click("session-local-old")
    end = page.wait_still("the last reply", lambda: page.says("Answer 19"))
    page.tab.evaluate(WATCH, "Answer 19")

    def steps(distance, scroll):
        """How far each frame moves once `scroll` is done, which has to come
        to `distance`."""
        page.tab.evaluate("tops.splice(0, tops.length - 1)")
        scroll()
        whole = pytest.approx(distance, abs=1)
        moved = lambda: page.tab.evaluate("tops.at(-1) - tops[0]")
        page.wait("the whole distance", lambda: moved() == whole)
        # Longer than a fling waits to start: a headless browser draws 60
        # frames a second at most.
        for _ in range(10):
            page.frame()
        assert moved() == whole, "it stops there"
        return page.tab.evaluate("tops.slice(1).map((top, n) => top - tops[n])")

    assert max(steps(120, lambda: page.scroll(end, -120))) < 60, "a notch glides"

    def swipe():
        for _ in range(3):
            page.tab.evaluate(SWIPE, middle(end))

    for step in steps(111, swipe):
        assert step / 37 == pytest.approx(round(step / 37), abs=0.05), "a touchpad's event moves at once"


def test_a_page_behind_another_tab_sends_a_notification(page, daemon):
    page.allow_notifications()
    page.wait("the sessions", lambda: page.find("session-local-tally"))
    assert not page.find("session-local-old")
    daemon.start_turn("old")
    page.wait("its turn", lambda: page.find("session-local-old"))
    daemon.finish_turn("old")
    page.wait("the count in the title", lambda: page.tab.title() == "(1) Rho")
    page.leave()
    daemon.start_turn("tally")
    daemon.finish_turn("tally")
    page.wait("a notification", page.notifications)
    # None of "old", which ended with the page in front.
    assert page.notifications() == [["Count the words", "Done"]]
    page.click_notification()
    page.wait("the session", lambda: page.says("Done."))


@on_a_phone
def test_a_page_that_is_back_in_front_says_its_session_is_seen(page, daemon):
    open_session_on_a_phone(page)
    page.wait("the open told", lambda: daemon.sights("tally") == 1)
    daemon.start_turn("tally")
    daemon.finish_turn("tally")
    page.wait("the turn's end told", lambda: daemon.sights("tally") == 2)
    page.leave()
    page.tab.bring_to_front()
    page.wait("the return told, with nothing Done", lambda: daemon.sights("tally") == 3)


def test_two_tabs_keep_each_others_settings(page, second_page, machine):
    settings = machine.home / ".config/rho-ui/settings"
    # A page takes no news while Settings is open, so each has an old copy.
    page.click("open-settings")
    second_page.click("open-settings")
    page.click("Appearance")
    page.click("appearance-light")
    page.wait("the first change", lambda: settings.exists() and "appearance = light" in settings.read_text())
    second_page.click("stream-Off")
    page.wait("the second change", lambda: "output_streaming = off" in settings.read_text())
    assert "appearance = light" in settings.read_text()


@on_a_phone
def test_only_a_tap_on_a_field_raises_a_phones_keyboard(page):
    open_session_on_a_phone(page)
    assert not page.keyboard_is_up()
    page.tap("input-state")  # The composer's text: its middle has buttons.
    page.wait("the keyboard", page.keyboard_is_up)


@on_a_phone
def test_a_tap_leaves_no_tooltip_behind(page):
    """After a tap on Queue, the model button expands under the finger.
    Its tooltip would show the full name of the model."""
    # The comparison area includes the placeholder, which fades in after Send.
    page.tab.emulate_media(reduced_motion="reduce")
    page.resize(320, 700)
    open_session_on_a_phone(page)
    for prompt, button in (("sleep", "composer-send"), ("more", "composer-queue")):
        left, top, *_ = page.find("composer")["box"]
        page.tab.touchscreen.tap(left + 60, top + 20)
        page.wait("the keyboard", page.keyboard_is_up)
        page.tab.keyboard.type(prompt)
        page.wait("the text", lambda: page.value("composer") == prompt)
        tapped = middle(page.wait_still("the send action", lambda: page.find(button))["box"])
        page.tap(button)
        page.wait("it to go", lambda: not page.find(button))
    left, under, right, _ = page.find("config-panel")["box"]
    assert left < tapped[0] < right
    above = {"x": left, "y": top, "width": right - left, "height": under - top}
    before = page.tab.screenshot(clip=above)
    time.sleep(1)  # Twice what a tooltip waits.
    assert page.tab.screenshot(clip=above) == before


@on_a_phone
def test_a_tap_on_a_panels_tab_brings_its_close_button_to_stay(page):
    open_session_on_a_phone(page)
    page.tap("toggle-right-panel")
    page.tap("open-surface-files")
    page.tap("panel-tab-files")
    page.tap("close-panel-tab-files")
    page.wait("the tab to close", lambda: not page.find("panel-tab-files"))


@on_a_phone
def test_a_swipe_over_a_session_brings_its_buttons_to_stay(page):
    page.tap("toggle-sidebar")
    x, y = middle(page.wait_still("the session", lambda: page.find("session-local-tally"))["box"])
    page.swipe(*((x + 20 * n, y) for n in range(4)), rests=True)
    page.tap("snooze")
    page.tap("snooze-1h")
    page.wait("the session to go", lambda: not page.find("session-local-tally"))


@on_a_phone
def test_a_flick_glides_on_once_the_finger_lifts(page, daemon):
    open_session_on_a_phone(page)
    daemon.reply(json.dumps("\n\n".join(f"line {n}." for n in range(60))))
    page.wait("the reply", lambda: page.says("line 59."))
    page.swipe(*((195, 300 + 60 * n) for n in range(4)), rests=False)
    # Far above what the finger alone brings up, and where the glide ends.
    page.wait("the first line", lambda: page.says("line 0."))


@on_a_phone
def test_the_app_stays_in_view_in_a_page_left_scrolled(page):
    # As iOS can leave one once its keyboard is gone, whatever its styles say.
    page.tab.evaluate("""() => {
        const below = document.createElement("div");
        below.style.height = "50px";
        document.documentElement.append(below);
        scrollTo(0, 50);
    }""")
    assert page.tab.evaluate("scrollY") == 50
    # The body cuts off what is under it.
    ends = """() => {
        const [app, body] = ["canvas", "body"].map((of) => document.querySelector(of).getBoundingClientRect());
        return [app.top, body.bottom - app.bottom];
    }"""
    page.wait("the app to fit in what shows", lambda: page.tab.evaluate(ends) == [0, 0])


@on_a_phone
def test_a_phone_on_its_side_keeps_the_phones_layout(page):
    page.tab.set_viewport_size({"width": 844, "height": 390})
    page.wait("the page on its side", lambda: page.find("toggle-sidebar") and page.tab.evaluate("innerWidth") == 844)
    # The desktop's sidebar would stay.
    open_session_on_a_phone(page)


@on_a_phone
def test_text_typed_over_a_selection_that_begins_alike_is_kept(page):
    open_session_on_a_phone(page)
    page.tap("input-state")
    page.wait("the keyboard", page.keyboard_is_up)
    page.type("typed before")
    page.press("Mod+a")
    page.wait("the selection", lambda: page.selected() == "typed before")
    page.type("typed after")
    page.wait("the text", lambda: (typed := page.value("composer")) and typed.endswith("after"))
    assert page.value("composer") == "typed after"


@on_a_phone
def test_a_word_composed_again_is_replaced(page):
    open_session_on_a_phone(page)
    page.tap("input-state")
    page.wait("the keyboard", page.keyboard_is_up)
    page.type("say teh")
    page.wait("the text", lambda: page.value("composer") == "say teh")
    # Android's keyboards name the word that the caret is put in, and may then
    # leave it. Chromium does that on Android alone, so this sends its events.
    page.tab.evaluate("""for (const [type, data] of [["start", ""], ["update", "teh"], ["end", "teh"]])
        document.activeElement.dispatchEvent(new CompositionEvent("composition" + type, { data }))""")
    page.browser_tab.send("Input.imeSetComposition", {
        "text": "the", "selectionStart": 3, "selectionEnd": 3, "replacementStart": 4, "replacementEnd": 7,
    })
    page.browser_tab.send("Input.insertText", {"text": "the"})
    page.type(" word")
    page.wait("the text", lambda: page.value("composer").endswith("word"))
    assert page.value("composer") == "say the word"

    # And one corrected and composed again before the browser's next frame,
    # with which it says where the caret is.
    page.tab.evaluate("""async () => {
        const box = document.activeElement;
        const send = (event, type, data) =>
            box.dispatchEvent(new event(type, { data, inputType: "insertCompositionText", isComposing: true }));
        box.setSelectionRange(4, 7);
        await new Promise((heard) => document.addEventListener("selectionchange", () => setTimeout(heard), { once: true }));
        document.execCommand("insertText", false, "hat");
        box.setSelectionRange(4, 7);
        send(CompositionEvent, "compositionstart", "hat");
        send(CompositionEvent, "compositionupdate", "that");
        send(InputEvent, "beforeinput", "that");
        box.setRangeText("that", 4, 7, "end");
        send(InputEvent, "input", "that");
        send(CompositionEvent, "compositionend", "that");
    }""")
    page.wait("the word", lambda: "that" in page.value("composer"))
    assert page.value("composer") == "say that word"


def test_text_without_a_key_follows_pasted_windows_lines(page):
    open_session(page)
    page.type("end")
    page.press("Home")
    page.tab.evaluate("navigator.clipboard.writeText('one\\r\\ntwo\\r\\n')")
    page.press("Mod+v")
    page.wait("the paste", lambda: page.value("composer") == "one\r\ntwo\r\nend")
    page.wait("GPUI's text box to follow", lambda: page.tab.evaluate("document.activeElement.value.includes('two')"))
    # As an on-screen keyboard or an emoji picker types.
    page.browser_tab.send("Input.insertText", {"text": "three "})
    page.wait("the text", lambda: "three " in page.value("composer"))
    whole = "one\r\ntwo\r\nthree end"
    assert page.value("composer") == whole
    # A menu's Copy, which takes it from the text box.
    page.press("Mod+a")
    page.wait("the selection", lambda: page.selected() == whole)
    page.tab.evaluate("document.execCommand('copy')")
    page.wait("the copy", lambda: page.clipboard() == whole)


@on_a_phone
def test_a_phones_keyboard_types_and_corrects_in_the_agents_browser(page, daemon):
    page.tap("toggle-sidebar")
    page.tap("session-local-tally")
    page.wait("the sidebar to go", lambda: not page.find("session-local-tally"))
    page.tap("toggle-right-panel")
    page.tap("open-surface-browser")
    tab = {"tab": "tab-1", "title": "Sign in", "url": "https://acme.test/login", "loading": False}
    daemon.set_browser(json.dumps({"state": "running", "tabs": [tab], "current": "tab-1", "driver": "agent"}))
    page.wait("the page", lambda: page.find("browser-frame"))
    page.tap("browser-frame")
    page.tap("browser-take-over")
    page.wait("the button", lambda: page.find("browser-keyboard"))
    page.tap("browser-frame")
    page.wait_still("the page", lambda: page.find("browser-frame"))
    assert not page.keyboard_is_up(), "a tap may be on a link"

    page.tap("browser-keyboard")
    page.wait("the keyboard", page.keyboard_is_up)
    page.cover(336)

    def field(text):
        """What the page's field holds, that had "me" in it."""
        for typed in daemon.typed_in_browser():
            text = text[:-1] if typed == "Backspace" else text + typed
        return text

    holds = lambda text: page.wait(f"{text!r}", lambda: field("me") == text)
    # The keyboard knows of no text in it.
    page.wait("something to delete", page.boxed)
    page.press("Backspace")
    holds("m")
    # Android's keyboards compose on from a word they find at the caret.
    found = re.search(r"\w*$", page.boxed())[0]
    page.compose_over_last(found, found + "teh")
    holds("mteh")
    page.replace_last("teh", "the")
    holds("mthe")
    # As some keyboards correct a word: by composing it again.
    page.compose_over_last("the", "then")
    holds("mthen")
    page.press("Backspace")
    holds("mthe")
    # A tap that moves the page's caret ends a word half composed, in its field.
    page.compose("matt")
    page.tap("browser-frame")
    holds("mthematt")
    assert page.keyboard_is_up()
    page.insert("x")
    holds("mthemattx")
    # The caret may be elsewhere once the page moves, as after that tap: the
    # keyboard finds no word of before to correct.
    tab["url"] = "https://acme.test/login?next"
    daemon.set_browser(json.dumps({"state": "running", "tabs": [tab], "current": "tab-1", "driver": "user"}))
    page.wait("the word forgotten", lambda: "x" not in page.boxed())
    assert "matt" not in page.boxed()
    page.compose("yz")

    page.tap("browser-keyboard")
    page.wait("the keyboard to go", lambda: not page.keyboard_is_up())
    page.cover(0)
    holds("mthemattxyz")
    page.tap("browser-url-field")
    page.wait("the address's keyboard", page.keyboard_is_up)

    # So does hiding the page.
    page.tap("browser-keyboard")
    page.wait("something to compose in", page.boxed)
    page.compose("!")
    page.tap("toggle-right-panel")
    holds("mthemattxyz!")


def advanced_number(page, name):
    """Scroll the number into view and return a way to check it still is."""
    page.tap("toggle-sidebar")
    page.tap("open-settings")
    page.tap("Advanced")
    page.wait("the page", lambda: page.find("settings-back"))
    page.tab.mouse.move(200, 500)
    is_a_field = lambda element: element["path"][-1].startswith("number-input")
    field = lambda: page.find(name, is_a_field)

    def shown():
        """The field, once none of it is past the page's end."""
        found, settings = field(), page.find("settings-view")
        return found if found and found["box"][3] <= settings["box"][3] else None

    page.wait("the setting", lambda: shown() or page.tab.mouse.wheel(0, 60))
    page.wait_still("the setting", shown)
    return shown


@on_a_phone
def test_a_keyboard_leaves_the_setting_it_came_for_in_view(page):
    field = advanced_number(page, "Shell timeout")
    box = field()["box"]
    above = box[1] - 20
    page.tab.touchscreen.tap(*middle(box))
    page.wait("the keyboard", page.keyboard_is_up)
    page.cover(page.tab.viewport_size["height"] - above)
    page.wait("the setting above the keyboard", lambda: (shown := field()) and shown["box"][3] <= above)


@on_a_phone
def test_a_word_an_iphone_goes_on_composing_stays_in_its_field(page, daemon):
    open_session_on_a_phone(page)
    page.tap("input-state")
    page.wait("the keyboard", page.keyboard_is_up)
    # Another app in front and back again leaves a word of ours whole.
    page.compose("mat")
    page.leave()
    page.tab.bring_to_front()
    page.insert("t")
    page.wait("the word", lambda: page.value("composer") == "matt")

    page.tap("toggle-right-panel")
    page.tap("open-surface-browser")
    tab = {"tab": "tab-1", "title": "Sign in", "url": "https://acme.test/login", "loading": False}
    daemon.set_browser(json.dumps({"state": "running", "tabs": [tab], "current": "tab-1", "driver": "user"}))
    page.wait("the button", lambda: page.find("browser-keyboard"))
    page.tap("browser-frame")
    page.tap("browser-keyboard")
    page.wait("the keyboard", page.keyboard_is_up)
    page.cover(336)
    typed = lambda *what: page.wait(f"{what}", lambda: daemon.typed_in_browser() == list(what))

    # A user name and then a password, each with a tap on the next field.
    page.composes_on("start", "mat")
    page.tap("browser-frame")
    typed("mat")
    page.composes_on("matt", "end", "start", "s3")
    typed("mat")
    page.tap("browser-frame")
    typed("mat", "s3")
    page.composes_on("s3cret", "end", "start", "next", "end")
    typed("mat", "s3", "next")

    page.composes_on("start", "la")
    page.tap("browser-url-field")
    typed("mat", "s3", "next", "la")
    page.composes_on("last", "end")
    page.type("a")
    page.wait("the address", lambda: (page.value("browser-url-field") or "").endswith("a"))
    assert page.value("browser-url-field") == "a"

    page.composes_on("start", "b")
    page.tap("browser-keyboard")
    page.frame()
    page.composes_on("bc", "end", "start", "go", "end")
    typed("mat", "s3", "next", "la", "go")


def test_a_shortcut_amid_a_word_is_pressed_once(page):
    open_session(page)
    page.compose("sec")
    page.wait("the word", lambda: page.value("composer") == "sec")
    page.press("Mod+b")
    page.wait("the sidebar to go", lambda: not page.find("session-local-tally"))
    page.press("Mod+b")
    page.wait("the sidebar", lambda: page.find("session-local-tally"))
    assert page.value("composer") == "sec"


@pytest.mark.parametrize("browser", ["Safari", "Chromium"])
def test_a_word_half_composed_stays_out_of_the_next_field(page, browser):
    open_session(page)
    if browser == "Safari":
        page.composes_on("start", "sec")
    else:
        page.compose("sec")
    page.wait("the word", lambda: page.value("composer") == "sec")
    page.press("Mod+Shift+f")
    page.wait("the search", lambda: page.value("dialog") == "")
    if browser == "Safari":
        page.composes_on("secret", "end")
    else:
        # The composition is over once the text box holds the search's text.
        page.wait("the word to end", lambda: page.boxed() == "")
    page.insert("y")
    page.wait("the letter", lambda: "y" in page.value("dialog"))
    assert page.value("dialog") == "y"
    assert page.value("composer") == "sec"


def test_a_word_half_composed_stays_out_of_the_next_file(page, machine):
    for name in ("one", "two"):
        (machine.folder / f"{name}.txt").write_text(name)

    def show(name, text):
        page.click(f"files-entry-{name}.txt")
        page.wait(name, lambda: page.value("files-text") == text)
        left, top, *_ = page.wait_still("its text", lambda: page.find("files-text"))["box"]
        page.tab.mouse.click(left + 150, top + 12)
        page.frame()

    open_session(page, "files")
    show("one", "one")
    page.wait("the caret", lambda: page.boxed() == "one" and page.caret() == 3)
    page.composes_on("start", "mat")
    page.wait("the word", lambda: page.value("files-text") == "onemat")
    show("two", "two")
    page.composes_on("matt", "end")
    page.insert("x")
    page.wait("the letter", lambda: "x" in page.value("files-text"))
    assert page.value("files-text") == "twox"
    show("one", "onemat")


@pytest.mark.parametrize("computer", ["ipad"], indirect=True)
def test_a_word_begun_with_no_field_in_use_goes_on_in_the_message(page):
    page.tap("session-local-tally")
    page.wait("the session", lambda: page.says("Done."))
    # From a keyboard of its own: the message box takes the focus as it begins.
    page.composes_on("start", "k")
    page.wait("the message box", page.keyboard_is_up)
    page.frame()
    page.composes_on("ka", "end")
    page.wait("the word", lambda: page.value("composer") == "ka")


@on_a_phone
def test_a_tap_amid_a_word_keeps_it(page):
    open_session_on_a_phone(page)
    page.tap("input-state")
    page.wait("the keyboard", page.keyboard_is_up)
    page.type("one ")
    page.compose("two")
    page.wait("the word", lambda: page.value("composer") == "one two")
    # No keyboard covers the page, as with a floating one.
    left, top, *_ = page.find("composer")["box"]
    page.tab.touchscreen.tap(left + 18, top + 24)
    page.wait("the caret at the start", lambda: page.caret() == 0)
    page.compose("new")
    page.browser_tab.send("Input.insertText", {"text": "new"})
    page.wait("the next word", lambda: "new" in page.value("composer"))
    assert page.value("composer") == "newone two"


def test_a_word_ends_as_the_text_it_was_converted_to(page, daemon):
    open_session(page)
    # Safari may tell of the text chosen only as the word ends.
    page.tab.evaluate("""addEventListener("compositionupdate", (event) => {
        if (event.data === "仮名") event.stopImmediatePropagation();
    }, true)""")
    page.compose("kana")
    page.wait("the letters", lambda: page.value("composer") == "kana")
    # The Enter that picks the word doesn't send the message. Safari ends the
    # word before it tells of that key.
    page.taken_key("Enter")
    page.browser_tab.send("Input.insertText", {"text": "仮名"})
    page.taken_key("Enter")
    page.type("!")
    page.wait("the end", lambda: page.value("composer").endswith("!"))
    assert page.value("composer") == "仮名!"
    assert daemon.prompts("tally") == 0


def test_a_page_connects_again_after_its_server_was_lost(network, page, daemon):
    page.open(network.url)
    open_session(page)
    with network.lost():
        page.wait("the notice", lambda: page.find("link-notice"))
    page.wait("the notice to go", lambda: not page.find("link-notice"))
    page.type("are you there")
    page.press("Enter")
    page.click("approval-allow-once")
    page.wait("the reply", lambda: page.says("you chose"))
    assert daemon.prompts("tally") == 1


def test_rho_updates_through_its_daemon_and_the_page_connects_again(page, machine, daemon):
    machine.answer_as_rho(latest="99.0.0")
    daemon.update_to("99.0.0")
    page.reload()
    page.click("updates-entry")
    page.click("updates-update")
    # By its label: the row's spinner draws frames of its own, which leave out
    # the rest of the text.
    page.wait("the updater's line", lambda: page.find("Downloading rho"))
    daemon.finish_update()
    # First, as the dialog still changes until then, and a click on Close
    # could miss it.
    page.wait("nothing more to update", lambda: not page.find("updates-entry"))
    page.click("updates-close")
    page.click("session-local-tally")
    page.wait("the session", lambda: page.says("Done."))
    assert daemon.updates() == 1
    assert "update" not in (machine.home / "rho-runs").read_text().splitlines(), "rho update never ran"


def test_coming_back_to_the_tab_reaches_a_daemon_that_was_gone(network, page, machine):
    page.open(network.url)
    open_session(page)
    page.type("half a thought")
    with machine.daemon_lost() as times_asked:
        with network.lost():
            page.wait("the notice", lambda: page.find("link-notice"))
            page.hold_waits()
        # The page waits no more after the try this begins.
        page.wait("a try", lambda: page.come_back() or times_asked())
    # More than once, as one return leaves a try that just began to finish.
    page.wait("the notice to go", lambda: page.come_back() or not page.find("link-notice"))
    assert page.value("composer") == "half a thought"


def test_a_file_is_downloaded_whole(page, machine):
    page_of_it = bytes(range(256)) * 1200  # Over 256 KiB, so in parts.
    (machine.folder / "report.html").write_bytes(page_of_it)
    open_session(page, "files")
    page.click("files-entry-report.html")
    assert page.saved("files-download") == ("report.html", page_of_it)


def test_a_conversation_is_exported(page, machine, daemon):
    export = b"<p>Count the words</p>" * 10_000
    (machine.folder / "export").write_bytes(export)
    open_session(page)
    page.click("session-menu")
    page.click("Export conversation…")

    # A browser out of room takes a blob all the same, and only fails to read
    # it: the dialog says so, and nothing is saved.
    page.tab.evaluate("""() => {
        globalThis.read = Blob.prototype.arrayBuffer;
        Blob.prototype.arrayBuffer = () => Promise.reject(new DOMException("full", "NotReadableError"));
    }""")
    page.click("export-save")
    page.wait("the export", daemon.export_requested)
    daemon.send_export("export")
    page.wait("the error", lambda: page.find("export-error"))
    page.tab.evaluate("() => { Blob.prototype.arrayBuffer = read; }")

    with page.tab.expect_download() as saved:
        page.click("export-save")
        page.wait("the export", daemon.export_requested)
        daemon.send_export("export")
    assert saved.value.suggested_filename == "Conversation.html"
    assert Path(saved.value.path()).read_bytes() == export
    page.wait("the dialog to close", lambda: not page.find("export-save"))


def start_mcp_sign_in(page, daemon):
    """Starts signing in to the MCP server "github", and returns the address
    its provider sends the browser back to."""
    page.click("open-settings")
    page.click("Tools")
    page.click("mcp-sign-in-github")
    page.wait("the sign-in", lambda: page.find("mcp-login-prompt"))
    return daemon.mcp_return()


def test_a_sign_in_comes_back_to_the_tab_that_started_it(page, second_page, daemon):
    address = start_mcp_sign_in(page, daemon)
    back = page.context.new_page()
    # No tab waits for this one, so it is offered to copy.
    back.goto(address.replace("state=", "state=not-"))
    back.get_by_role("button", name="Copy address").wait_for()
    assert not daemon.mcp_signed_in()
    back.goto(address)
    back.get_by_text("You can close this tab").wait_for()
    assert "?" not in back.url, "the code left the address"
    page.wait("the dialog to go", lambda: not page.find("mcp-login-prompt"))
    assert daemon.mcp_signed_in()
    assert not second_page.find("dialog") and not second_page.find("notification")


def test_a_sign_in_elsewhere_is_pasted(page, daemon, machine):
    # Another origin than the one the browser comes back to.
    page.open(machine.url.replace("127.0.0.1", "localhost"))
    address = start_mcp_sign_in(page, daemon)
    back = page.context.new_page()
    back.goto(address)
    back.get_by_role("button", name="Copy address").click()
    back.get_by_role("button", name="Copied").wait_for()
    page.tab.bring_to_front()
    page.click("mcp-login-return")
    page.press("Mod+v")
    page.wait("the dialog to go", lambda: not page.find("mcp-login-prompt"))
    assert daemon.mcp_signed_in()


def test_a_guest_neither_starts_nor_finishes_a_sign_in(page, daemon, machine):
    # The owner's tab doesn't hear the return here, so only the guest could.
    page.open(machine.url.replace("127.0.0.1", "localhost"))
    address = start_mcp_sign_in(page, daemon)
    server = machine.url.split("#")[0]
    guest = Page(page.context, "linux")
    connections = []
    guest.tab.on("websocket", lambda made: connections.append(made.url))
    # Rho serves a guest's page, and feeds it the session.
    guest.tab.route("**/guest", lambda asked: asked.fulfill(response=asked.fetch(url=server)))
    feed = {"messages": [{"role": "Assistant", "text": "Hello"}], "writable": True, "truncated": False}
    guest.tab.route("**/guest/feed", lambda asked: asked.fulfill(json=feed))
    guest.tab.goto(f"{server}guest#key")
    guest.wait("the session", lambda: guest.find("guest-send"))
    back = page.context.new_page()
    back.goto(address)
    back.get_by_role("button", name="Copy address").wait_for()
    assert not daemon.mcp_signed_in()
    assert connections == [], "a guest's page has no way to Rho"


@on_a_phone
def test_a_phone_adds_and_removes_a_panel(page, machine, tmp_path):
    repository = tmp_path / "build"
    repository.mkdir()
    (repository / "panel.json").write_text(json.dumps({"title": "Build", "command": ["true"]}))
    git = ["git", "-C", repository, "-c", "user.name=T", "-c", "user.email=t@t"]
    for args in (["init", "-q"], ["add", "."], ["commit", "-qm", "panel"]):
        subprocess.run([*git, *args], env=machine.env, check=True)
    panel = machine.home / ".config/rho-ui/panels/build"
    page.tap("toggle-sidebar")
    page.tap("open-settings")
    page.search_settings("Panels")
    page.tap("General")
    page.tap("panels-add")
    page.tap("panel-url")
    page.wait("the keyboard", page.keyboard_is_up)
    page.insert(f"file://{repository}")
    page.tap("panel-add-submit")
    page.wait("the panel", lambda: page.find("Build: Loaded"))
    assert panel.joinpath("panel.json").exists()
    page.tap("panel-menu-build")
    page.tap("Remove…")
    page.tap("confirm-ok")
    page.wait("it to go", lambda: not page.find("panel-build"))
    assert not panel.exists()


@on_a_phone
def test_a_tap_on_a_hooks_timeout_brings_the_keyboard(page):
    page.tap("toggle-sidebar")
    page.tap("open-settings")
    page.tap("Tools")
    page.tap("settings-tabs")
    page.tap("Hooks")
    page.wait("the page", lambda: page.find("settings-back"))
    page.tab.mouse.move(200, 500)

    def the_button():
        found = page.find("hooks-add")
        if found and found["box"][3] < page.tab.viewport_size["height"]:
            return found
        page.tab.mouse.wheel(0, 60)

    page.wait("the button that adds one", the_button)
    page.tap("hooks-add")
    page.tap("hooks-timeout")
    page.wait("the keyboard", page.keyboard_is_up)


@on_a_phone
def test_a_late_extension_list_keeps_advanced_under_the_finger(page, daemon):
    daemon.hold_extensions()
    page.tap("toggle-sidebar")
    page.tap("open-settings")
    advanced = page.wait_still("Advanced", lambda: page.find("Advanced"))["box"]
    daemon.send_extensions()
    page.tap("Extensions")
    page.wait("the extension list", lambda: page.find("extension-open-user/rtk"))
    page.tap("settings-back")
    assert page.wait_still("Advanced", lambda: page.find("Advanced"))["box"] == advanced


@on_a_phone
def test_a_setting_stays_above_a_phones_keyboard(page):
    """The page's canvas gets its new size after the app has drawn for it."""
    shown = advanced_number(page, "Questionnaire timeout")
    page.tab.touchscreen.tap(*middle(shown()["box"]))
    page.wait("the keyboard", page.keyboard_is_up)
    page.cover(450)
    page.wait("the page to get lower", lambda: page.find("settings-view")["box"][3] < 844 - 450)
    page.wait("the setting above the keyboard", shown)
    assert page.keyboard_is_up()
