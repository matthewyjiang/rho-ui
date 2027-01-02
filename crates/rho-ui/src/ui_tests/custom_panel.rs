//! A custom panel's tab: the author's `view.tsx` run in the right panel, with
//! the test as the panel's program.

use std::{cell::RefCell, rc::Rc};

use futures::FutureExt as _;
use rho_ui_core::panel::{PanelCall, PanelConfig, PanelFolder};
use serde_json::{json, Value};

use super::*;
use crate::{
    desktop::Handed,
    panels::{compile, Host, Panels},
};

/// What the panel's program answers, for the test to change.
#[derive(Clone)]
pub(super) struct Program {
    pub(super) view: Rc<RefCell<String>>,
    pub(super) shows: Rc<RefCell<Result<Value, String>>>,
    pub(super) asked: Rc<RefCell<Vec<PanelCall>>>,
}

impl Program {
    /// Gives `ui` a panel "Tickets" of `view`, whose program shows `data`.
    fn install(view: &str, shows: Result<Value, String>, ui: &mut Harness) -> Self {
        let this = Self {
            view: Rc::new(RefCell::new(view.to_owned())),
            shows: Rc::new(RefCell::new(shows)),
            asked: Rc::default(),
        };
        let program = this.clone();
        ui.cx.update(|cx| {
            cx.set_global(Host(Rc::new(move |_, call| {
                let answer = program.answer(&call);
                program.asked.borrow_mut().push(call);
                std::future::ready(answer).boxed_local()
            })));
            Panels::take(vec![folder("1")], cx);
        });
        this
    }

    fn answer(&self, call: &PanelCall) -> Result<Value, String> {
        match call {
            PanelCall::View => {
                let code = compile::compile(&self.view.borrow());
                Ok(serde_json::to_value(code).expect("plain JSON"))
            }
            PanelCall::Show => self.shows.borrow().clone(),
            PanelCall::Act { name, .. } if name == "refuse" => Err("It is closed.".to_owned()),
            PanelCall::Read { args, .. } | PanelCall::Act { args, .. } => Ok(args.clone()),
        }
    }
}

/// The panel's folder, as last written at `written`.
pub(super) fn folder(written: &str) -> PanelFolder {
    PanelFolder {
        name: "tickets".to_owned(),
        config: Ok(PanelConfig {
            title: "Tickets".to_owned(),
            command: vec!["true".to_owned()],
            windows: None,
            icon: Some("inbox".to_owned()),
            show_in_opened_session: true,
            components: 1,
        }),
        view_written: written.to_owned(),
        origin: None,
    }
}

const TICKETS: &str = include_str!("../../../../examples/panels/tickets/view.tsx");

/// The app with the old session open and the panel "Tickets" on screen, whose
/// view is `view` and whose program shows what `shows` says.
pub(super) fn open(
    name: &'static str,
    view: &str,
    shows: Result<Value, String>,
) -> (Harness, Program) {
    let script = Script {
        replay_turns: 4,
        ..Script::default()
    };
    let mut ui = Harness::start(name, script);
    ui.open_old_session();
    let program = show(&mut ui, view, shows);
    (ui, program)
}

/// Puts that panel on screen in `ui`, beside the session that is open.
pub(super) fn show(ui: &mut Harness, view: &str, shows: Result<Value, String>) -> Program {
    let program = Program::install(view, shows, ui);
    ui.toggle_panel_key();
    ui.click("open-panel-tickets");
    program
}

/// Runs `test` in a process of its own, as nextest does each: nsh draws for
/// the first app of a process alone.
pub(super) fn alone(test: impl FnOnce()) {
    if ["NEXTEST", "RHO_UI_ALONE"]
        .iter()
        .any(|own| std::env::var_os(own).is_some())
    {
        return test();
    }
    let thread = std::thread::current();
    let name = thread.name().filter(|name| *name != "main");
    let name = name.expect("cargo test names each test's thread");
    let own = std::process::Command::new(std::env::current_exe().expect("this program"))
        .args([name, "--exact"])
        .env("RHO_UI_ALONE", "1")
        .output()
        .expect("run the test again");
    let said = String::from_utf8_lossy(&own.stdout);
    assert!(own.status.success(), "{said}");
}

/// What the panel's view shows.
fn picture(ui: &mut Harness) -> image::RgbaImage {
    ui.frame();
    pictured(ui)
}

/// What it shows in this frame.
fn pictured(ui: &mut Harness) -> image::RgbaImage {
    let at = ui.bounds_of("panel-view");
    let shown = ui
        .cx
        .capture_screenshot(ui.window)
        .expect("the window renders offscreen");
    let scale = ui
        .cx
        .update_window(ui.window, |_, window, _| window.scale_factor())
        .expect("window is open");
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "lengths in the window are small positive numbers"
    )]
    let device = |side: Pixels| (f32::from(side) * scale) as u32;
    let (x, y) = (device(at.origin.x), device(at.origin.y));
    let (width, height) = (device(at.size.width), device(at.size.height));
    image::imageops::crop_imm(&shown, x, y, width, height).to_image()
}

/// Whether something is drawn in `picture`: it has more than one color and
/// another, as of a border.
fn has_text(picture: &image::RgbaImage) -> bool {
    let mut colors = Vec::new();
    picture.pixels().any(|pixel| {
        if !colors.contains(pixel) {
            colors.push(*pixel);
        }
        colors.len() > 2
    })
}

/// Waits until the view has drawn text and nothing in it moves any more. Its
/// code runs on a thread of its own, so one equal frame may be that thread
/// at work yet.
pub(super) fn drawn(ui: &mut Harness) -> image::RgbaImage {
    let mut last = image::RgbaImage::default();
    let mut since = Instant::now();
    ui.poll(
        WAIT,
        "the view to be drawn",
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(50));
            ui.frame();
            let is_there = |_, window: &mut Window, _: &mut App| is_visible(window, "panel-view");
            // An edit's isn't until it has drawn.
            if !ui
                .cx
                .update_window(ui.window, is_there)
                .expect("it is open")
            {
                return false;
            }
            let now = pictured(ui);
            if now != last {
                (last, since) = (now, Instant::now());
            }
            since.elapsed() > Duration::from_millis(300) && has_text(&last)
        },
        Harness::labels_seen,
    );
    last
}

/// Runs the panel's timers on: it asks its program again.
fn poll(ui: &mut Harness) {
    ui.cx.advance_clock(Duration::from_secs(6));
    ui.frame();
}

fn waits_for_label(ui: &mut Harness, id: &'static str, part: &str) {
    ui.poll(
        WAIT,
        &format!("{id} to say {part}"),
        |ui| {
            ui.frame();
            ui.label(id).is_some_and(|label| label.contains(part))
        },
        Harness::labels_seen,
    );
}

/// The user picks their panel in the empty right panel, and its view draws
/// what its program answers. The tab goes with the panel's folder.
#[test]
fn a_panel_folder_is_a_tab_that_draws_its_data() {
    alone(|| {
        let tickets = json!({ "tickets": [
            { "id": "T-1", "title": "The printer is on fire", "note": "" },
            { "id": "T-2", "title": "Coffee machine asks for a password", "note": "" },
        ] });
        let (mut ui, _) = open("custom-panel", TICKETS, Ok(tickets));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        drawn(&mut ui);
        ui.save_shot("open");
        ui.cx.update(|cx| Panels::take(Vec::new(), cx));
        ui.wait_until("the list of surfaces", |window, _, _| {
            is_visible(window, "panel-surface-list") && !is_visible(window, "panel-view")
        });
    });
}

/// A program that fails first says why in the view's place, and the view
/// comes with its first answer. Once it is there, a failure stands over it.
#[test]
fn a_program_that_fails_says_why() {
    alone(|| {
        let view = "import { Panel } from \"rho-ui\"; export default () => <Panel />;";
        let (mut ui, program) = open("panel-fails", view, Err("No login.".to_owned()));
        waits_for_label(&mut ui, "panel-trouble", "No login.");
        *program.shows.borrow_mut() = Ok(json!(1));
        poll(&mut ui);
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        *program.shows.borrow_mut() = Err("Signed out.".to_owned());
        poll(&mut ui);
        waits_for_label(&mut ui, "panel-old", "Signed out.");
        assert!(ui.label("panel-trouble").is_none());
    });
}

/// An error in the view says where the author made it if the code doesn't
/// compile, and what it says if nobody caught it, in a promise too. A saved
/// edit takes the place of what ran.
#[test]
fn an_error_in_the_view_shows_until_the_edit_that_mends_it() {
    alone(|| {
        let bad = "export default () => <Panel;\n";
        let (mut ui, program) = open("panel-errors", bad, Ok(json!(1)));
        waits_for_label(&mut ui, "panel-trouble", "1 | export default");
        ui.save_shot("syntax");
        let edits = [
            ("setTimeout(() => { throw new Error(\"late\"); });", "late"),
            ("Promise.reject(new Error(\"promised\"));", "promised"),
        ];
        for (code, said) in edits {
            program.view.replace(format!(
                "import {{ Panel, Text }} from \"rho-ui\";\n{code}\n\
                 export default () => <Panel><Text>It runs.</Text></Panel>;"
            ));
            ui.cx.update(|cx| Panels::take(vec![folder(code)], cx));
            waits_for_label(&mut ui, "panel-failed", said);
            assert!(ui.label("panel-trouble").is_none());
        }
        ui.save_shot("uncaught");
        program
            .view
            .replace("import { act } from \"rho-ui\"; act(\"runs\");\nthrow new Error(\"at once\"); export default 1;".to_owned());
        ui.cx.update(|cx| Panels::take(vec![folder("thrown")], cx));
        waits_for_label(&mut ui, "panel-trouble", "at once");
        let runs = Rc::clone(&program.asked);
        let runs = move || {
            let asked = runs.borrow();
            let run =
                |call: &&PanelCall| matches!(call, PanelCall::Act { name, .. } if name == "runs");
            asked.iter().filter(run).count()
        };
        assert_eq!(runs(), 1);
        ui.click("panel-retry");
        ui.wait_until("another run", move |_, _, _| runs() == 2);
        waits_for_label(&mut ui, "panel-trouble", "at once");

        program.view.replace(TICKETS.to_owned());
        *program.shows.borrow_mut() = Err("No login.".to_owned());
        ui.cx.update(|cx| Panels::take(vec![folder("mended")], cx));
        waits_for_label(&mut ui, "panel-trouble", "No login.");
    });
}

/// A view that never gets to draw is stopped, and says so in plain words.
/// Until an edit has drawn, its panel says that it loads.
#[test]
fn a_view_that_never_ends_loads_until_it_is_stopped() {
    alone(|| {
        let view = "import { Panel } from \"rho-ui\";\n\
            export default () => { while (true) {} return <Panel />; };";
        let (mut ui, program) = open("panel-loops", view, Ok(json!(1)));
        waits_for_label(&mut ui, "panel-failed", "ran too long");
        program.view.replace(view.replace("true", "1"));
        ui.cx.update(|cx| Panels::take(vec![folder("edited")], cx));
        ui.wait_until("the view to be gone", |window, _, _| {
            !is_visible(window, "panel-view")
        });
        ui.shot("loads");
        waits_for_label(&mut ui, "panel-failed", "ran too long");
        ui.shot("stopped");
    });
}

/// What the view asks its program for, and gets.
#[test]
fn the_view_acts_and_reads() {
    alone(|| {
        let view = "import { act, Panel, read } from \"rho-ui\";\n\
            read(\"one\", { id: 7 })\n\
              .then((got) => act(\"close\", got))\n\
              .then(() => act(\"refuse\"))\n\
              .catch((why) => act(\"said\", why.message));\n\
            export default () => <Panel />;";
        let (mut ui, program) = open("panel-acts", view, Ok(json!(1)));
        let act = |name: &str, args| PanelCall::Act {
            name: name.to_owned(),
            args,
        };
        let last = act("said", json!("It is closed."));
        let asked = Rc::clone(&program.asked);
        ui.wait_until("the last act", move |_, _, _| {
            asked.borrow().contains(&last)
        });
        let asked = program.asked.borrow();
        assert!(asked.contains(&act("close", json!({ "id": 7 }))));
    });
}

/// What the user chose is there when the tab opens again, and the panel's
/// links and copies go to their desktop.
#[test]
fn a_panel_keeps_choices_opens_links_and_copies() {
    alone(|| {
        let view = "import { act, copy, openLink, Panel, saved } from \"rho-ui\";\n\
            const filter = saved(\"filter\", \"all\");\n\
            const refused = () => {\n\
              try { openLink(\"file:///etc/passwd\"); } catch (why) { return why.message; }\n\
            };\n\
            export default () => {\n\
              act(\"drawn\", filter());\n\
              filter.update((now) => now + \", open\");\n\
              openLink(\"https://example.com/T-1\");\n\
              copy(\"T-1\").then(() => act(\"did\", refused()));\n\
              return <Panel />;\n\
            };";
        let (mut ui, program) = open("panel-keeps", view, Ok(json!(1)));
        let hears = |ui: &mut Harness, name: &str, args: &str| {
            let call = PanelCall::Act {
                name: name.to_owned(),
                args: json!(args),
            };
            let asked = Rc::clone(&program.asked);
            ui.wait_until("the view's act", move |_, _, _| {
                asked.borrow().contains(&call)
            });
        };
        hears(&mut ui, "drawn", "all");
        hears(
            &mut ui,
            "did",
            "A panel opens https:, http: and mailto: links, not \"file:\".",
        );
        let page = Handed::Page("https://example.com/T-1".to_owned());
        assert_eq!(*ui.handed.borrow(), [page]);
        let copied = (ui.cx).update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some("T-1"));

        ui.cx.update(|cx| Panels::take(Vec::new(), cx));
        ui.frame();
        ui.cx.update(|cx| Panels::take(vec![folder("2")], cx));
        ui.frame();
        ui.click("open-panel-tickets");
        hears(&mut ui, "drawn", "all, open");
    });
}

/// Sessions share a panel: its program is asked once for all of them, and
/// only while the panel is on screen.
#[test]
fn sessions_share_a_panel_that_rests_off_screen() {
    alone(|| {
        let view = "import { Panel } from \"rho-ui\"; export default () => <Panel />;";
        let (mut ui, program) = open("panel-shared", view, Ok(json!(1)));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        ui.click("session-local-s1");
        ui.settle();
        ui.click("open-panel-tickets");
        ui.wait_until("the view at once", |window, _, _| {
            is_visible(window, "panel-view")
        });
        let shows = |ui: &mut Harness| {
            program.asked.borrow_mut().clear();
            poll(ui);
            let asked = program.asked.borrow();
            asked
                .iter()
                .filter(|call| **call == PanelCall::Show)
                .count()
        };
        assert_eq!(shows(&mut ui), 1, "one feed for both");
        ui.toggle_panel_key();
        assert_eq!(shows(&mut ui), 0, "off screen, it rests");
    });
}

/// A view of 200 rows, which say their number and then a word. It asks for a
/// "beat" again and again, each a turn of its thread.
const ROWS: &str = "import { data, List, Panel, read, Text } from \"rho-ui\";
    const rows = data();
    setInterval(() => read(\"beat\"), 20);
    export default () => <Panel>
        <List items={rows()} empty=\"None\">
            {(row) => <Text>{row().title}</Text>}
        </List>
    </Panel>;";

fn rows(word: &str) -> Value {
    let row = |n| json!({ "id": n, "title": format!("Row {n}, which is now {word}") });
    (0..200).map(row).collect()
}

/// A picture of [`ROWS`] that `is` right, once its thread has nothing left to
/// change: its next turns change no row.
fn at_rest(
    ui: &mut Harness,
    program: &Program,
    is: impl Fn(&image::RgbaImage) -> bool,
) -> image::RgbaImage {
    let beat = |call: &PanelCall| matches!(call, PanelCall::Read { name, .. } if name == "beat");
    let mut last = image::RgbaImage::default();
    ui.poll(
        WAIT,
        "the rows",
        |ui| {
            ui.cx.advance_clock(Duration::from_millis(50));
            ui.frame();
            // One may have been under way.
            if program
                .asked
                .borrow()
                .iter()
                .filter(|call| beat(call))
                .count()
                < 2
            {
                return false;
            }
            program.asked.borrow_mut().clear();
            let before = std::mem::replace(&mut last, picture(ui));
            let same = |part: fn(&_) -> image::RgbaImage| part(&last) == part(&before);
            same(places) && same(words) && has_text(&last) && is(&last)
        },
        Harness::labels_seen,
    );
    last
}

/// New data leaves the rows the user scrolled to where they are.
#[test]
fn a_list_keeps_its_place_through_an_update() {
    alone(|| {
        let (mut ui, program) = open("panel-place", ROWS, Ok(rows("before")));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        let top = at_rest(&mut ui, &program, |_| true);
        ui.act(|window, cx| {
            let down = gpui_kit::point(Pixels::from(0.), Pixels::from(-1500.));
            window.scroll("panel-view", gpui_kit::ScrollDelta::Pixels(down), cx);
        });
        let before = at_rest(&mut ui, &program, |view| places(view) != places(&top));
        *program.shows.borrow_mut() = Ok(rows("after"));
        poll(&mut ui);
        let after = at_rest(&mut ui, &program, |view| words(view) != words(&before));
        assert!(places(&after) == places(&before), "the rows stay there");
    });
}

/// Of a picture of [`ROWS`], the column that says which row is where.
fn places(view: &image::RgbaImage) -> image::RgbaImage {
    let (width, height) = view.dimensions();
    image::imageops::crop_imm(view, 0, 0, width / 4, height).to_image()
}

/// Of a picture of [`ROWS`], what the rows say after that. The scroll bar
/// beside it comes and fades with a scroll.
fn words(view: &image::RgbaImage) -> image::RgbaImage {
    let (width, height) = view.dimensions();
    image::imageops::crop_imm(view, width / 4, 0, width / 2, height).to_image()
}

/// The view follows the app's theme.
#[test]
fn a_view_wears_the_theme() {
    use gpui_kit::component::{Theme, ThemeMode};
    alone(|| {
        let (mut ui, _) = open("panel-theme", ROWS, Ok(rows("Before")));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        drawn(&mut ui);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            ui.act(|window, cx| Theme::change(mode, Some(window), cx));
            let color = ui
                .cx
                .update(|cx| gpui_kit::Rgba::from(cx.theme().background));
            let wanted = [color.r, color.g, color.b].map(|part| part * 255.);
            ui.poll(
                WAIT,
                "the theme's background",
                |ui| {
                    let shown = picture(ui);
                    let [r, g, b, _] = shown.get_pixel(shown.width() - 20, 5).0;
                    let shown = [r, g, b].map(f32::from);
                    shown
                        .iter()
                        .zip(wanted)
                        .all(|(is, was)| (is - was).abs() < 1.5)
                },
                |ui| format!("{mode:?}, {:?}", picture(ui).get_pixel(5, 5)),
            );
            ui.shot(if mode.is_dark() { "dark" } else { "light" });
        }
    });
}

/// Tab goes from the message box into the panel and out again, both ways.
#[test]
fn tab_goes_into_the_panel_and_out() {
    let view = "import { act, Field, Panel } from \"rho-ui\";
        export default () => <Panel>
            <Field label=\"Yours\" value=\"\" onChange={() => act(\"in\")} />
        </Panel>;";
    alone(|| {
        let (mut ui, program) = open("panel-tab", view, Ok(json!(1)));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        for key in ["tab", "shift-tab"] {
            let app = ui.app.clone();
            ui.act(|window, cx| {
                let view = app.read(cx).active_session().expect("a session is open");
                let composer = view.read(cx).composer_focus_handle(cx);
                window.focus(&composer, cx);
            });
            program.asked.borrow_mut().clear();
            ui.poll(
                WAIT,
                &format!("{key} to reach the field"),
                |ui| {
                    ui.act(|window, cx| {
                        window.press(key, cx);
                        window.input("x", cx);
                    });
                    let asked = program.asked.borrow();
                    let typed =
                        |call: &PanelCall| matches!(call, PanelCall::Act { name, .. } if name == "in");
                    asked.iter().any(typed)
                },
                Harness::labels_seen,
            );
            ui.poll(
                WAIT,
                &format!("{key} to go on to the message box"),
                |ui| {
                    let app = ui.app.clone();
                    let mut is_back = false;
                    ui.act(|window, cx| {
                        window.press(key, cx);
                        let view = app.read(cx).active_session().expect("a session is open");
                        is_back = view.read(cx).composer_focus_handle(cx).is_focused(window);
                    });
                    is_back
                },
                Harness::labels_seen,
            );
        }
    });
}

/// What the user typed in a field that the view keeps is there after the tab
/// closes and after Rho UI quits, to the last letter. A plain signal is not.
#[test]
fn a_field_the_view_keeps_has_the_last_letter() {
    let view = "import { act, Field, Panel, saved, signal } from \"rho-ui\";
        const kept = saved(\"note\", \"\");
        const plain = signal(\"\");
        const typed = (value) => { kept.set(value); plain.set(value); act(\"typed\", value); };
        export default () => {
            act(\"starts\", [kept(), plain()]);
            return <Panel><Field label=\"Note\" value={kept()} onChange={typed} /></Panel>;
        };";
    alone(|| {
        let (mut ui, mut program) = open("panel-typed", view, Ok(json!(1)));
        let hears = |ui: &mut Harness, program: &Program, name: &str, args: Value| {
            let call = PanelCall::Act {
                name: name.to_owned(),
                args,
            };
            let asked = Rc::clone(&program.asked);
            ui.wait_until(&format!("{call:?}"), move |_, _, _| {
                asked.borrow().contains(&call)
            });
        };
        let types = |ui: &mut Harness| {
            drawn(ui);
            ui.act(|window, cx| {
                let field = ClickOptions::default().with_offset(gpui_kit::point(px(60.), px(50.)));
                window.click_with_options("panel-view", field, cx);
            });
            drawn(ui);
            ui.act(|window, cx| window.press("end", cx));
        };
        // Types the last letter, and leaves no time for more.
        let last = |ui: &mut Harness, letter: &str| {
            ui.cx
                .update_window(ui.window, |_, window, cx| window.input(letter, cx))
                .expect("window is open");
        };
        hears(&mut ui, &program, "starts", json!(["", ""]));
        types(&mut ui);
        ui.act(|window, cx| window.input("a", cx));
        hears(&mut ui, &program, "typed", json!("a"));
        last(&mut ui, "b");
        ui.cx.update(|cx| Panels::take(Vec::new(), cx));
        ui.frame();

        program.asked.borrow_mut().clear();
        ui.cx.update(|cx| Panels::take(vec![folder("2")], cx));
        ui.frame();
        ui.click("open-panel-tickets");
        hears(&mut ui, &program, "starts", json!(["ab", ""]));
        types(&mut ui);
        last(&mut ui, "c");
        ui = ui.reopen("panel-typed-again");

        program = Program::install(view, Ok(json!(1)), &mut ui);
        ui.open_old_session();
        hears(&mut ui, &program, "starts", json!(["abc", ""]));
    });
}

/// Code in Markdown that nsh's own colors never end at is drawn, and a link
/// beside it opens as Rho UI's do.
#[test]
fn markdown_draws_any_code_and_opens_its_links() {
    let view = "import { data, Markdown, Panel } from \"rho-ui\";
        const text = data();
        export default () => <Panel><Markdown text={text()} /></Panel>;";
    alone(|| {
        let text = "[The whole log](https://example.com/log)\n\n```js\ni++ /* next */\n```";
        let (mut ui, _) = open("panel-markdown", view, Ok(json!(text)));
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        drawn(&mut ui);
        ui.shot("drawn");
        ui.act(|window, cx| {
            let link = ClickOptions::default().with_offset(gpui_kit::point(px(40.), px(18.)));
            window.click_with_options("panel-view", link, cx);
        });
        let handed = Rc::clone(&ui.handed);
        ui.wait_until("the link", move |_, _, _| !handed.borrow().is_empty());
        let page = Handed::Page("https://example.com/log".to_owned());
        assert_eq!(*ui.handed.borrow(), [page]);
        assert_eq!(ui.label("panel-failed"), None);
    });
}

/// A name that no icon of Rho UI's has is said, in `panel.json` and in the
/// view, and the panel goes on.
#[test]
fn an_icon_there_is_none_of_is_named() {
    let view = "import { Button, Panel, Text } from \"rho-ui\";
        export default () => <Panel><Button icon=\"gadget\" name=\"Run\" onPress={() => {}} /><Text>It runs.</Text></Panel>;";
    alone(|| {
        let (mut ui, _) = open("panel-icon", view, Ok(json!(1)));
        waits_for_label(&mut ui, "panel-failed", "Rho UI has no icon \"gadget\".");
        assert!(ui.label("panel-icon").is_none(), "its own is there");
        let mut other = folder("1");
        other.config.as_mut().expect("a panel.json").icon = Some("tickets".to_owned());
        ui.cx.update(|cx| Panels::take(vec![other], cx));
        waits_for_label(&mut ui, "panel-icon", "Rho UI has no icon \"tickets\".");
        ui.wait_until("the view", |window, _, _| is_visible(window, "panel-view"));
        ui.shot("named");
    });
}

/// The tab that showed is there again in the next run, in its session, unless
/// it would start a shell or its panel is gone. The user's pick comes first,
/// and a subagent's tab doesn't count.
#[test]
fn the_tab_that_showed_comes_back() {
    let start = |state: &StateDb, daemon: &FakeDaemon| {
        let machines = Machines::default();
        Harness::open_on("last-tab", daemon.target(), None, machines, state.clone())
    };
    let run = |state: &StateDb, daemon: &FakeDaemon| {
        let mut ui = start(state, daemon);
        ui.open_old_session();
        ui
    };
    let open_tabs = |ui: &mut Harness| {
        ui.settle();
        let app = ui.app.clone();
        ui.cx.update(|cx| app.read(cx).panel_tabs(cx))
    };
    let open_surface = |ui: &mut Harness, surface| {
        ui.act(|window, cx| {
            window.dispatch_action(Box::new(crate::right_panel::OpenSurface(surface)), cx);
        });
    };
    alone(|| {
        let daemon = FakeDaemon::start(Script {
            replay_turns: 4,
            ..Script::default()
        });
        keep(&daemon, &["s1", "old"]);
        let state = StateDb::in_memory();
        let view = "import { Panel, Text } from \"rho-ui\"; export default () => <Panel><Text>Hi</Text></Panel>;";

        let mut ui = run(&state, &daemon);
        show(&mut ui, view, Ok(json!({})));
        assert_eq!(open_tabs(&mut ui), [Surface::Custom]);
        drop(ui);

        let mut ui = run(&state, &daemon);
        assert_eq!(open_tabs(&mut ui), [], "the panels aren't listed yet");
        Program::install(view, Ok(json!({})), &mut ui);
        assert_eq!(open_tabs(&mut ui), [Surface::Custom]);
        ui.click("session-local-s1");
        ui.wait_until("the other session", |_, _, app| {
            app.active_session().is_some()
        });
        assert_eq!(open_tabs(&mut ui), [], "it is the other session's");
        ui.click("session-local-old");
        drop(ui);

        let mut ui = run(&state, &daemon);
        ui.cx.update(|cx| Panels::take(Vec::new(), cx));
        assert_eq!(open_tabs(&mut ui), [], "its folder is gone");
        ui.click("open-surface-files");
        assert_eq!(open_tabs(&mut ui), [Surface::Files]);
        drop(ui);

        let mut ui = run(&state, &daemon);
        assert_eq!(open_tabs(&mut ui), [Surface::Files]);
        ui.toggle_panel_key();
        drop(ui);

        let mut ui = run(&state, &daemon);
        ui.click("composer-usage");
        assert_eq!(open_tabs(&mut ui), [Surface::Context], "the user's pick");
        open_surface(&mut ui, Surface::Terminal);
        drop(ui);

        let mut ui = run(&state, &daemon);
        assert_eq!(open_tabs(&mut ui), [], "a shell doesn't start by itself");
        ui.send("subagent");
        ui.wait_for_session("its subagent running", |session| {
            session.state() == &RunState::Idle && !session.background().is_empty()
        });
        open_surface(&mut ui, Surface::Files);
        ui.settle();
        agents::open_the_subagent(&mut ui);
        ui.click("open-surface-diff");
        assert_eq!(open_tabs(&mut ui), [Surface::Diff]);
        drop(ui);

        let mut ui = start(&state, &daemon);
        ui.open_working();
        ui.open_old_session();
        assert!(open_tabs(&mut ui).contains(&Surface::Files));
    });
}
